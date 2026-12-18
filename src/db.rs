//! A single owner for the synchronous SQLite connection. Network calls never
//! run on this thread and no transaction is held while waiting for Telegram.
use crate::config::{Config, digest, nonce};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use tokio::sync::{mpsc, oneshot};

type Work = Box<dyn FnOnce(&mut Connection) + Send>;
#[derive(Clone)]
pub struct Db(mpsc::Sender<Work>);

impl Db {
    pub fn start(mut conn: Connection) -> Self {
        let (tx, mut rx) = mpsc::channel::<Work>(128);
        std::thread::spawn(move || {
            while let Some(job) = rx.blocking_recv() {
                job(&mut conn)
            }
        });
        Self(tx)
    }
    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (tx, rx) = oneshot::channel();
        self.0
            .send(Box::new(move |db| {
                let _ = tx.send(f(db));
            }))
            .await
            .map_err(|_| anyhow::anyhow!("DB closed"))?;
        rx.await?
    }
}

pub fn open(path: &Path) -> Result<Connection> {
    let mut db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(3))?;
    db.execute_batch("PRAGMA synchronous=FULL; PRAGMA secure_delete=ON;")?;
    let tx = db.transaction()?;
    match tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? {
        0 => {
            let occupied: bool =
                tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |r| {
                    r.get(0)
                })?;
            ensure!(!occupied, "refusing to initialize a nonempty database");
            tx.execute_batch(include_str!("schema.sql"))?;
        }
        1 => {}
        _ => anyhow::bail!("unsupported database version"),
    }
    tx.commit()?;
    Ok(db)
}

pub fn value(db: &Connection, key: &str) -> Result<Option<String>> {
    Ok(db
        .query_row("SELECT v FROM state WHERE k=?", [key], |r| r.get(0))
        .optional()?)
}
pub fn set(db: &Connection, key: &str, v: impl ToString) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO state(k,v) VALUES(?,?)",
        params![key, v.to_string()],
    )?;
    Ok(())
}
pub fn number(db: &Connection, key: &str) -> Result<i64> {
    Ok(value(db, key)?.as_deref().unwrap_or("0").parse()?)
}
pub fn verify_identity(db: &Connection, c: &Config) -> Result<()> {
    let stored_bot = number(db, "bot")?;
    ensure!(
        stored_bot == 0 || stored_bot == c.bot_id()?,
        "bot differs from data directory; use a separate directory"
    );
    let owner = number(db, "owner")?;
    ensure!(
        owner == 0 || c.owner_id.is_none_or(|id| id == owner),
        "configured owner conflicts with stored binding"
    );
    Ok(())
}

pub fn setup(db: &mut Connection, c: &Config, now: i64) -> Result<()> {
    let tx = db.transaction()?;
    verify_identity(&tx, c)?;
    set(&tx, "bot", c.bot_id()?)?;
    set(&tx, "allow", c.owner_id.unwrap_or_default())?;
    if c.owner_id.is_some() {
        clear_invite(&tx)?;
    }
    // A previous process may have disappeared between dispatch and commit.
    tx.execute(
        "UPDATE jobs SET state='queued', uncertain=1 WHERE state='sending'",
        [],
    )?;
    sweep(&tx, now)?;
    tx.commit()?;
    Ok(())
}

pub fn invite(db: &mut Connection, now: i64) -> Result<String> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    ensure!(
        number(&tx, "owner")? == 0 && number(&tx, "allow")? == 0,
        "binding already established or restricted"
    );
    let username = value(&tx, "username")?.context("start service and verify bot first")?;
    let token = nonce()?;
    set(&tx, "invite", digest(&token))?;
    set(&tx, "invite_end", now + 300)?;
    tx.commit()?;
    Ok(format!("https://t.me/{username}?start={token}"))
}
pub fn clear_invite(tx: &Connection) -> Result<()> {
    tx.execute("DELETE FROM state WHERE k IN ('invite','invite_end')", [])?;
    Ok(())
}

pub struct Event {
    pub source: String,
    pub key: Option<String>,
    pub text: String,
}
#[derive(Debug, PartialEq)]
pub enum Accepted {
    Id(i64),
    Conflict,
    Unbound,
    Full,
}

pub fn submit(db: &mut Connection, e: &Event, c: &Config, now: i64) -> Result<Accepted> {
    let tx = db.transaction()?;
    let owner = number(&tx, "owner")?;
    if owner == 0 {
        return Ok(Accepted::Unbound);
    }
    let fingerprint = digest(&e.text);
    if let Some(key) = &e.key {
        let existing: Option<(i64, String)> = tx
            .query_row(
                "SELECT id,fingerprint FROM jobs WHERE source=? AND event_key=?",
                params![e.source, key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((id, prior)) = existing {
            return Ok(if prior == fingerprint {
                Accepted::Id(id)
            } else {
                Accepted::Conflict
            });
        }
    }
    if !has_capacity(&tx, c.queue_capacity, now)? {
        tx.commit()?;
        return Ok(Accepted::Full);
    }
    let id = insert(&tx, e, owner, c, now)?;
    tx.commit()?;
    Ok(Accepted::Id(id))
}
pub fn pending(tx: &Connection) -> Result<i64> {
    Ok(tx.query_row(
        "SELECT count(*) FROM jobs WHERE state IN ('queued','sending')",
        [],
        |r| r.get(0),
    )?)
}

pub fn has_capacity(tx: &Connection, limit: i64, now: i64) -> Result<bool> {
    let count = pending(tx)?;
    if count < limit {
        return Ok(true);
    }
    // Reclaim queued jobs without waiting for the periodic sweep. In-flight jobs still count.
    let released = finish_expired_or_exhausted(tx, now)?;
    Ok(count - released < limit)
}

pub fn insert(tx: &Connection, e: &Event, owner: i64, c: &Config, now: i64) -> Result<i64> {
    tx.execute(
        "INSERT INTO jobs(source,event_key,fingerprint,body,owner,created,expires,due,attempt_limit)
         VALUES(?,?,?,?,?,?,?,?,?)",
        params![e.source, e.key, digest(&e.text), e.text, owner, now, now+c.ttl_seconds, now, c.max_attempts],
    )?;
    Ok(tx.last_insert_rowid())
}

pub fn notification(db: &Connection, id: i64) -> Result<String> {
    db.query_row(
        "SELECT state,attempts,attempt_limit,uncertain FROM jobs WHERE id=? AND source!='@bot'",
        [id],
        |r| {
            let state: String = r.get(0)?;
            let attempts: i64 = r.get(1)?;
            let limit: i64 = r.get(2)?;
            let uncertain: bool = r.get(3)?;
            let note = if uncertain {
                " · 曾有投递结果未确认"
            } else {
                ""
            };
            Ok(format!("#{id} {state} · 尝试 {attempts}/{limit}{note}"))
        },
    )
    .optional()?
    .context("notification not found or no longer retained")
}

pub fn status(db: &Connection) -> Result<String> {
    let (queued, failed, unknown, expired): (i64, i64, i64, i64) = db.query_row(
        "SELECT count(*) FILTER(WHERE state IN ('queued','sending')),
         count(*) FILTER(WHERE state='failed'),count(*) FILTER(WHERE state='unknown'),
         count(*) FILTER(WHERE state='expired') FROM jobs",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let last: Option<(i64, String)> = db.query_row(
        "SELECT id,state FROM jobs WHERE finished IS NOT NULL AND source!='@bot' ORDER BY finished DESC,id DESC LIMIT 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()?;
    Ok(format!(
        "待发 {queued} · 失败 {failed} · 未确认 {unknown} · 过期 {expired}\n最近通知 {}",
        last.map(|(id, s)| format!("#{id} {s}"))
            .unwrap_or_else(|| "暂无记录".into())
    ))
}

pub struct Job {
    pub id: i64,
    pub owner: i64,
    pub body: String,
    pub attempt: i64,
    pub expires: i64,
}
#[derive(Clone, Copy, Debug)]
pub enum Outcome {
    Sent,
    Limited(i64),
    Temporary,
    Expired,
    Unknown,
    Permanent,
    Unauthorized,
}
fn delay(attempt: i64) -> i64 {
    (2i64.pow(attempt.clamp(1, 12) as u32)).min(3600)
}
fn finish_expired_or_exhausted(tx: &Connection, now: i64) -> Result<i64> {
    let changed = tx.execute(
        "UPDATE jobs SET state=CASE WHEN uncertain THEN 'unknown'
        WHEN expires<=?1 THEN 'expired' ELSE 'failed' END,body=NULL,finished=?1
        WHERE state='queued' AND (expires<=?1 OR attempts>=attempt_limit)",
        [now],
    )?;
    Ok(changed as i64)
}

pub fn sweep(tx: &Connection, now: i64) -> Result<()> {
    finish_expired_or_exhausted(tx, now)?;
    tx.execute("DELETE FROM jobs WHERE finished<=?", [now - 7 * 86400])?;
    tx.execute("DELETE FROM updates WHERE handled<=?", [now - 7 * 86400])?;
    if number(tx, "invite_end")? > 0 && number(tx, "invite_end")? <= now {
        clear_invite(tx)?;
    }
    Ok(())
}
pub fn claim(db: &mut Connection, now: i64) -> Result<Option<Job>> {
    let tx = db.transaction()?;
    let owner = number(&tx, "owner")?;
    if owner == 0 || number(&tx, "cooldown")? > now {
        return Ok(None);
    }
    let job = tx
        .query_row(
            "SELECT id,body,attempts,expires FROM jobs WHERE state='queued' AND owner=?1
        AND due<=?2 AND expires>?2 AND attempts<attempt_limit ORDER BY due,id LIMIT 1",
            params![owner, now],
            |r| {
                Ok(Job {
                    id: r.get(0)?,
                    owner,
                    body: r.get(1)?,
                    attempt: r.get::<_, i64>(2)? + 1,
                    expires: r.get(3)?,
                })
            },
        )
        .optional()?;
    if let Some(j) = &job {
        tx.execute(
            "UPDATE jobs SET state='sending',attempts=?,due=? WHERE id=?",
            params![j.attempt, now + delay(j.attempt), j.id],
        )?;
    }
    tx.commit()?;
    Ok(job)
}
pub fn finish(db: &mut Connection, j: &Job, out: Outcome, now: i64) -> Result<()> {
    let tx = db.transaction()?;
    let mut next = now + delay(j.attempt);
    // A scheduler pause may have crossed the TTL after the claim committed.
    if matches!(out, Outcome::Expired) {
        let changed = tx.execute(
            "UPDATE jobs SET attempts=attempts-1, body=NULL, finished=?,
             state=CASE WHEN uncertain THEN 'unknown' ELSE 'expired' END
             WHERE id=? AND state='sending'",
            params![now, j.id],
        )?;
        ensure!(changed == 1, "missing pending job");
        tx.commit()?;
        return Ok(());
    }
    let terminal = match out {
        Outcome::Sent => Some("sent"),
        Outcome::Permanent => Some("failed"),
        Outcome::Limited(wait) => {
            // now is truncated to seconds. Round up so retry_after is never cut short.
            next = now.saturating_add(wait.max(1)).saturating_add(1);
            set(&tx, "cooldown", next)?;
            None
        }
        _ => None,
    };
    let uncertain = matches!(out, Outcome::Unknown);
    // A later refusal cannot prove that an earlier ambiguous send failed.
    let changed = tx.execute(
        "UPDATE jobs SET due=?1,uncertain=(uncertain OR ?2),
        state=CASE WHEN ?3='sent' THEN 'sent'
              WHEN (uncertain OR ?2) AND (?3 IS NOT NULL OR attempts>=attempt_limit OR expires<=?4) THEN 'unknown'
              WHEN ?3 IS NOT NULL THEN ?3 WHEN expires<=?4 THEN 'expired'
              WHEN attempts>=attempt_limit THEN 'failed' ELSE 'queued' END
        WHERE id=?5 AND state='sending'",
        params![next, uncertain, terminal, now, j.id],
    )?;
    ensure!(changed == 1, "missing pending job");
    tx.execute(
        "UPDATE jobs SET body=NULL,finished=? WHERE id=? AND state!='queued'",
        params![now, j.id],
    )?;
    tx.commit()?;
    Ok(())
}
