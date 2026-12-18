use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    path::{Path, PathBuf},
};

pub fn digest(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

pub fn nonce() -> Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("secure randomness unavailable"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[derive(Clone, Copy, PartialEq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Polling,
    Webhook,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Polling => "polling",
            Self::Webhook => "webhook",
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub listen: SocketAddr,
    pub data_dir: PathBuf,
    pub bot_token: String,
    pub owner_id: Option<i64>,
    pub mode: Mode,
    pub webhook_url: Option<String>,
    pub webhook_secret: Option<String>,
    pub ttl_seconds: i64,
    pub max_attempts: i64,
    pub queue_capacity: i64,
    pub requests_per_minute: u32,
    pub sources: BTreeMap<String, String>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            listen: ([127, 0, 0, 1], 8787).into(),
            data_dir: "data".into(),
            bot_token: String::new(),
            owner_id: None,
            mode: Mode::Polling,
            webhook_url: None,
            webhook_secret: None,
            ttl_seconds: 86400,
            max_attempts: 32,
            queue_capacity: 1000,
            requests_per_minute: 60,
            sources: BTreeMap::new(),
        }
    }
}

pub fn valid_push_key(key: &str) -> bool {
    (24..=256).contains(&key.len()) && key.bytes().all(|v| v.is_ascii_graphic())
}

fn token_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')
}
fn resolve(val: &mut String) -> Result<()> {
    if let Some(key) = val.strip_prefix("env:") {
        ensure!(
            !key.is_empty() && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
            "invalid environment variable reference"
        );
        *val = std::env::var(key).context("required secret environment variable is unset")?;
    }
    Ok(())
}

impl Config {
    pub fn load(file: &Path) -> Result<Self> {
        let input = std::fs::read_to_string(file).context("cannot read configuration")?;
        // TOML diagnostics may echo the line containing a token.
        let mut c: Self = toml::from_str(&input).map_err(|e| {
            anyhow::anyhow!(
                "invalid TOML, unknown field or invalid type near byte {}",
                e.span().map(|s| s.start).unwrap_or(0)
            )
        })?;
        ensure!(!c.data_dir.as_os_str().is_empty(), "empty data_dir");
        c.data_dir = file.parent().unwrap_or(Path::new(".")).join(&c.data_dir);
        c.validate()?;
        Ok(c)
    }
    pub fn bot_id(&self) -> Result<i64> {
        let (id, token) = self
            .bot_token
            .split_once(':')
            .context("invalid bot_token")?;
        ensure!(
            token.len() >= 16 && token.bytes().all(token_char),
            "invalid bot_token"
        );
        let id = id.parse::<i64>().context("invalid bot ID")?;
        ensure!(id > 0, "invalid bot ID");
        Ok(id)
    }
    pub fn validate(&mut self) -> Result<()> {
        resolve(&mut self.bot_token)?;
        self.bot_id()?;
        ensure!(
            self.owner_id.is_none_or(|v| v > 0),
            "owner_id must be a positive Telegram user ID"
        );
        ensure!(self.listen.port() != 0, "invalid listen port");
        ensure!(
            (1..=31_536_000).contains(&self.ttl_seconds)
                && (1..=1000).contains(&self.max_attempts)
                && (1..=1_000_000).contains(&self.queue_capacity)
                && self.requests_per_minute > 0,
            "invalid TTL, attempts, queue capacity or rate"
        );
        ensure!(!self.sources.is_empty(), "configure at least one source");
        let mut keys = std::collections::HashSet::new();
        for (name, key) in &mut self.sources {
            ensure!(
                (1..=48).contains(&name.len()) && name.bytes().all(token_char),
                "invalid source name"
            );
            resolve(key)?;
            ensure!(
                valid_push_key(key) && *key != self.bot_token && keys.insert(digest(key)),
                "use a unique 24-256 character secret per source"
            );
        }
        if let Some(secret) = &mut self.webhook_secret {
            resolve(secret)?;
            ensure!(
                (24..=256).contains(&secret.len())
                    && secret.bytes().all(token_char)
                    && !keys.contains(&digest(secret)),
                "invalid or reused webhook secret"
            );
        }
        if let Some(raw) = &self.webhook_url {
            let u = reqwest::Url::parse(raw).context("invalid webhook URL")?;
            ensure!(
                u.scheme() == "https"
                    && u.host().is_some()
                    && u.path() == "/telegram"
                    && u.username().is_empty()
                    && u.password().is_none()
                    && u.query().is_none()
                    && u.fragment().is_none()
                    && matches!(u.port(), None | Some(80 | 88 | 8443)),
                "webhook URL must be HTTPS with path /telegram and no credentials or query"
            );
        }
        if self.mode == Mode::Webhook
            && (self.webhook_url.is_none() || self.webhook_secret.is_none())
        {
            bail!("webhook mode requires webhook_url and webhook_secret");
        }
        Ok(())
    }
}
