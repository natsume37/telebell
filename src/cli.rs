use crate::{HELP, config, http};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{StatusCode, Url, redirect::Policy};
use serde_json::{Value, json};
use std::{
    env,
    ffi::OsString,
    io::{self, IsTerminal, Read, Write},
    path::Path,
    time::Duration,
};

pub fn init(path: &Path, env_only: bool) -> Result<()> {
    ensure!(!path.try_exists()?, "configuration already exists");
    let interactive = !env_only
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && io::stderr().is_terminal();
    let mut contents = include_str!("../telebell.example.toml").to_owned();
    let mut generated = None;
    if interactive {
        eprintln!(
            "This saves both secrets in plaintext. Use a private directory, or cancel and use init --env."
        );
        let bot = config::Config {
            bot_token: rpassword::prompt_password("Telegram Bot Token (hidden): ")
                .context("cannot read Bot Token from terminal")?,
            ..Default::default()
        };
        // Only the numeric bot ID and Telegram's restricted token alphabet may enter TOML.
        bot.bot_id()?;
        let key = config::nonce()?;
        contents = contents
            .replace("env:TELEBELL_BOT_TOKEN", &bot.bot_token)
            .replace("env:TELEBELL_PUSH_KEY", &key);
        generated = Some(key);
    }

    let dir = path.parent().unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(dir).context("cannot create configuration")?;
    file.write_all(contents.as_bytes())?;
    file.persist_noclobber(path)
        .context("cannot save configuration without overwriting an existing file")?;
    if let Some(key) = generated {
        println!("Private push key (TELEBELL_PUSH_KEY): {key}");
    } else {
        println!("Created env-based configuration. Set TELEBELL_BOT_TOKEN and TELEBELL_PUSH_KEY.");
    }
    println!("Next: start the relay with 'telebell run' and open the binding link in Telegram.");
    Ok(())
}

fn text(arg: OsString) -> Result<String> {
    arg.into_string()
        .map_err(|_| anyhow::anyhow!("expected UTF-8"))
}

pub async fn send(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let (mut title, mut event_id, mut message) = (None, None, None);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return Ok(());
            }
            Some("--title") if title.is_none() => {
                title = Some(text(args.next().context("missing title")?)?);
            }
            Some("--idempotency-key") if event_id.is_none() => {
                let key = text(args.next().context("missing event ID")?)?;
                ensure!(http::valid_event_id(&key), "invalid event ID");
                event_id = Some(key);
            }
            Some("--") if message.is_none() => {
                message = Some(text(args.next().context("missing message")?)?);
                ensure!(args.next().is_none(), "expected a single message");
            }
            Some(s) if !s.starts_with('-') && message.is_none() => message = Some(text(arg)?),
            _ => bail!("invalid send arguments, see telebell send --help"),
        }
    }

    let key = env::var("TELEBELL_PUSH_KEY").context("set TELEBELL_PUSH_KEY")?;
    ensure!(config::valid_push_key(&key), "invalid TELEBELL_PUSH_KEY");
    let raw = env::var_os("TELEBELL_URL").unwrap_or_else(|| "http://127.0.0.1:8787/notify".into());
    let url = Url::parse(raw.to_str().context("invalid TELEBELL_URL")?)
        .context("invalid TELEBELL_URL")?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path().ends_with("/notify")
            && url.query().is_none()
            && url.fragment().is_none(),
        "expected an HTTP(S) TELEBELL_URL ending in /notify without credentials or query"
    );

    let content = match message {
        Some(s) => s,
        None => {
            ensure!(
                !io::stdin().is_terminal(),
                "supply a message or pipe UTF-8 to stdin"
            );
            let mut buf = String::new();
            io::stdin()
                .take(http::MAX_BODY as u64 + 1)
                .read_to_string(&mut buf)
                .context("cannot read UTF-8 message")?;
            buf
        }
    };
    ensure!(!content.trim().is_empty(), "empty message");
    ensure!(content.len() <= http::MAX_BODY, "message too long");

    let id = submit(url, &key, title, event_id, content).await?;
    println!("{id}");
    Ok(())
}

pub(crate) async fn submit(
    url: Url,
    key: &str,
    title: Option<String>,
    event_id: Option<String>,
    content: String,
) -> Result<i64> {
    let client = reqwest::Client::builder()
        .redirect(Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()?;
    let mut request = client.post(url).bearer_auth(key);
    if let Some(id) = event_id {
        request = request.header("Idempotency-Key", id);
    }
    request = match title {
        Some(title) => request.json(&json!({"title": title, "content": content})),
        None => request
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(content),
    };
    let response = request
        .send()
        .await
        .context("request failed or timed out")?;
    let status = response.status();
    if status == StatusCode::SERVICE_UNAVAILABLE {
        // Do not print arbitrary response bodies from a proxy or an unexpected server.
        let body = response.json::<Value>().await.unwrap_or_default();
        let hint = match body["error"].as_str() {
            Some("unbound") => "bind the owner in Telegram first",
            Some("queue_full") => "queue full",
            Some("storage_unavailable") => "check server storage",
            _ => "service unavailable",
        };
        bail!("TeleBell HTTP 503 ({hint})");
    }
    if status != StatusCode::ACCEPTED {
        bail!("TeleBell HTTP {}", status.as_u16());
    }
    let receipt = response
        .json::<Value>()
        .await
        .context("invalid acceptance response")?;
    receipt["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .context("invalid notification ID")
}
