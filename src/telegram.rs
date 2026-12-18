use crate::{
    bot::{self, Update},
    config::{Config, Mode, now},
    db::{self, Db, Job, Outcome},
};
use anyhow::{Result, ensure};
use reqwest::{Client, redirect::Policy};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::time::{Instant, sleep};

#[derive(Clone)]
pub struct Telegram {
    client: Client,
    base: String,
}
#[derive(Deserialize)]
struct Envelope {
    ok: bool,
    result: Option<Value>,
    error_code: Option<u16>,
    parameters: Option<Value>,
}
#[derive(Deserialize)]
struct Me {
    id: i64,
    username: String,
}
#[derive(Deserialize)]
struct Hook {
    url: String,
}
#[derive(Deserialize)]
struct Receipt {
    message_id: i64,
}

#[derive(Debug)]
struct ControlFailure(&'static str, Outcome);
impl std::fmt::Display for ControlFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Telegram {}: {:?}", self.0, self.1)
    }
}
impl std::error::Error for ControlFailure {}

fn wait_after(error: &anyhow::Error, default: u64) -> Duration {
    if let Some(ControlFailure(_, Outcome::Limited(n))) = error.downcast_ref::<ControlFailure>() {
        return Duration::from_secs((*n).max(1) as u64);
    }
    Duration::from_secs(default)
}

impl Telegram {
    pub fn new(c: &Config) -> Result<Self> {
        Ok(Self {
            client: Client::builder()
                .redirect(Policy::none())
                .retry(reqwest::retry::never())
                .connect_timeout(Duration::from_secs(8))
                .no_proxy()
                .build()?,
            base: format!("https://api.telegram.org/bot{}", c.bot_token),
        })
    }
    #[cfg(test)]
    pub fn mock(c: &Config, addr: std::net::SocketAddr) -> Self {
        assert!(addr.ip().is_loopback());
        Self {
            base: format!("http://{addr}/bot{}", c.bot_token),
            ..Self::new(c).unwrap()
        }
    }
    // reqwest error messages may contain the full URL, including the bot token.
    // Never propagate the response text or the underlying transport error.
    async fn request<T: DeserializeOwned>(&self, method: &str, body: Value) -> Result<T, Outcome> {
        let timeout = if method == "getUpdates" { 45 } else { 15 };
        let resp = self
            .client
            .post(format!("{}/{method}", self.base))
            .json(&body)
            .timeout(Duration::from_secs(timeout))
            .send()
            .await
            .map_err(|e| {
                if e.is_connect() {
                    Outcome::Temporary
                } else {
                    Outcome::Unknown
                }
            })?;
        let code = resp.status().as_u16();
        let envelope = resp.json::<Envelope>().await.ok();
        if (200..300).contains(&code) && envelope.as_ref().is_some_and(|v| v.ok) {
            return serde_json::from_value(
                envelope.and_then(|v| v.result).ok_or(Outcome::Unknown)?,
            )
            .map_err(|_| Outcome::Unknown);
        }
        let status = envelope.as_ref().and_then(|v| v.error_code).unwrap_or(code);
        Err(match status {
            429 => Outcome::Limited(
                envelope
                    .and_then(|e| e.parameters)
                    .and_then(|p| p.get("retry_after").and_then(Value::as_i64))
                    .unwrap_or(5),
            ),
            401 | 404 => Outcome::Unauthorized,
            408 | 500..=599 => Outcome::Unknown,
            400..=499 => Outcome::Permanent,
            _ => Outcome::Unknown,
        })
    }

    pub async fn send(&self, j: &Job) -> Outcome {
        if now() >= j.expires {
            return Outcome::Expired;
        }
        match self
            .request::<Receipt>(
                "sendMessage",
                json!({
                    "chat_id": j.owner,
                    "text": j.body,
                    "link_preview_options": {"is_disabled": true}
                }),
            )
            .await
        {
            Ok(receipt) if receipt.message_id >= 0 => Outcome::Sent,
            Ok(_) => Outcome::Unknown,
            Err(out) => out,
        }
    }
    async fn control<T: DeserializeOwned>(
        &self,
        method: &'static str,
        body: Value,
    ) -> Result<T, ControlFailure> {
        self.request(method, body)
            .await
            .map_err(|e| ControlFailure(method, e))
    }
    async fn hook_url(&self) -> Result<String> {
        Ok(self.control::<Hook>("getWebhookInfo", json!({})).await?.url)
    }
    pub async fn connect(&self, c: &Config, db: &Db) -> Result<()> {
        let me: Me = self.control("getMe", json!({})).await?;
        ensure!(
            me.id == c.bot_id()?
                && !me.username.is_empty()
                && me
                    .username
                    .bytes()
                    .all(|x| x.is_ascii_alphanumeric() || x == b'_'),
            "unexpected bot identity"
        );
        let active = self.hook_url().await?;
        let recorded = db
            .call(|sql| db::value(sql, "webhook"))
            .await?
            .unwrap_or_default();
        let pending = db
            .call(|sql| db::value(sql, "pending_hook"))
            .await?
            .unwrap_or_default();
        ensure!(
            active.is_empty() || active == recorded || active == pending,
            "foreign webhook detected; leaving it untouched"
        );
        let desired = match c.mode {
            Mode::Webhook => c.webhook_url.clone().expect("validated webhook_url"),
            Mode::Polling => String::new(),
        };
        if c.mode == Mode::Webhook {
            // Write intent first so a crash after Telegram accepts the request can be recovered.
            let intent = desired.clone();
            db.call(move |sql| db::set(sql, "pending_hook", intent))
                .await?;
            let registration = self
                .control::<bool>(
                    "setWebhook",
                    json!({
                        "url": desired,
                        "secret_token": c.webhook_secret,
                        "allowed_updates": ["message"],
                        "drop_pending_updates": false
                    }),
                )
                .await;
            // Only a success or a lost receipt can leave the new URL active.
            if !matches!(
                registration,
                Ok(true) | Err(ControlFailure(_, Outcome::Unknown))
            ) {
                // Preserve a previous unconfirmed registration observed on Telegram.
                let prior = if active == pending {
                    pending
                } else {
                    String::new()
                };
                db.call(move |sql| db::set(sql, "pending_hook", prior))
                    .await?;
            }
            ensure!(registration?, "webhook registration rejected");
        } else if !active.is_empty() {
            let ok: bool = self
                .control("deleteWebhook", json!({"drop_pending_updates":false}))
                .await?;
            ensure!(ok, "webhook removal rejected");
        }
        ensure!(self.hook_url().await? == desired, "Telegram mode mismatch");
        db.call(move |sql| {
            let tx = sql.transaction()?;
            db::set(&tx, "username", me.username)?;
            db::set(&tx, "webhook", &desired)?;
            db::set(&tx, "pending_hook", "")?;
            if !desired.is_empty() {
                db::set(&tx, "offset", 0)?;
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn poll_once(&self, db: &Db, c: Arc<Config>, start: Instant) -> Result<()> {
        let offset = db.call(|sql| bot::offset(sql, now())).await?;
        let updates: Vec<Update> = self
            .control(
                "getUpdates",
                json!({"offset": offset, "timeout": 30, "allowed_updates": ["message"]}),
            )
            .await?;
        for u in updates {
            let config = c.clone();
            db.call(move |sql| bot::handle(sql, &config, u, now(), start.elapsed().as_secs()))
                .await?;
        }
        Ok(())
    }
}

pub async fn connections(
    tg: Telegram,
    db: Db,
    c: Arc<Config>,
    start: Instant,
    tty: bool,
) -> Result<()> {
    let mut backoff = 2;
    loop {
        match tg.connect(&c, &db).await {
            Ok(()) => break,
            Err(e) => {
                let wait = wait_after(&e, backoff);
                eprintln!(
                    "Telegram setup failed ({e}); retrying in {}s",
                    wait.as_secs()
                );
                sleep(wait).await;
                backoff = (backoff * 2).min(60);
            }
        }
    }
    eprintln!("Telegram ready ({})", c.mode.name());
    if c.owner_id.is_none() && db.call(|sql| db::number(sql, "owner")).await? == 0 {
        if tty {
            let url = db.call(|sql| db::invite(sql, now())).await?;
            println!("Private owner link (5 min): {url}");
        } else {
            eprintln!("Unbound. Run telebell link in a private interactive terminal.");
        }
    }
    if c.mode == Mode::Polling {
        loop {
            if let Err(e) = tg.poll_once(&db, c.clone(), start).await {
                eprintln!("Polling failed ({e}); retrying");
                sleep(wait_after(&e, 5)).await;
            }
        }
    }
    std::future::pending().await
}

pub async fn dispatch(tg: Telegram, db: Db) -> Result<()> {
    let mut last_cleanup = 0;
    let mut paused = false;
    loop {
        let time = now();
        if time - last_cleanup >= 30 {
            db.call(move |sql| db::sweep(sql, time)).await?;
            last_cleanup = time;
        }
        if !paused && let Some(job) = db.call(|sql| db::claim(sql, now())).await? {
            let id = job.id;
            let outcome = tg.send(&job).await;
            db.call(move |sql| db::finish(sql, &job, outcome, now()))
                .await?;
            eprintln!("{} notification #{id}: {outcome:?}", now());
            if matches!(outcome, Outcome::Unauthorized) {
                eprintln!("Dispatch paused. Verify bot token and restart.");
                paused = true;
            }
            sleep(Duration::from_secs(1)).await;
        } else {
            sleep(Duration::from_millis(350)).await;
        }
    }
}
