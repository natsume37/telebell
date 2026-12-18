use crate::{
    config::{Config, digest},
    db::{self, Event, number, set, value},
};
use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Deserialize;
use subtle::ConstantTimeEq;

#[derive(Deserialize)]
pub struct Update {
    pub update_id: i64,
    pub message: Option<Message>,
}
#[derive(Deserialize)]
pub struct Message {
    from: Option<User>,
    chat: Chat,
    text: Option<String>,
}
#[derive(Deserialize)]
struct User {
    id: i64,
    is_bot: bool,
}
#[derive(Deserialize)]
struct Chat {
    id: i64,
    #[serde(rename = "type")]
    kind: String,
}

pub fn offset(db: &Connection, now: i64) -> Result<i64> {
    // Telegram may choose a new random update_id after a week of inactivity.
    if now - number(db, "last_update")? >= 7 * 86400 {
        return Ok(0);
    }
    number(db, "offset")
}

/// The deduplication record, any command effect, and the polling cursor commit
/// together. Webhook callbacks can be out of order and never advance offset.
pub fn handle(
    db: &mut Connection,
    c: &Config,
    update: Update,
    now: i64,
    uptime: u64,
) -> Result<()> {
    let tx = db.transaction()?;
    if tx.execute(
        "INSERT OR IGNORE INTO updates VALUES(?,?)",
        params![update.update_id, now],
    )? == 1
        && let Some(msg) = update.message
    {
        command(&tx, c, msg, now, uptime)?;
    }
    if c.mode == crate::config::Mode::Polling {
        set(&tx, "offset", update.update_id.saturating_add(1))?;
        set(&tx, "last_update", now)?;
    }
    tx.commit()?;
    Ok(())
}

fn command(tx: &Connection, c: &Config, msg: Message, now: i64, uptime: u64) -> Result<()> {
    let (Some(user), Some(text)) = (msg.from, msg.text) else {
        return Ok(());
    };
    if user.id <= 0 || user.is_bot || msg.chat.kind != "private" || user.id != msg.chat.id {
        return Ok(());
    }
    let mut parts = text.split_whitespace();
    let mut cmd = parts.next().unwrap_or_default();
    if let Some((name, target)) = cmd.split_once('@') {
        if !target.eq_ignore_ascii_case(&value(tx, "username")?.unwrap_or_default()) {
            return Ok(());
        }
        cmd = name;
    }
    let mut owner = number(tx, "owner")?;
    let reply = if owner == 0 {
        if cmd != "/start" {
            return Ok(());
        }
        if let Some(allowed) = c.owner_id {
            if user.id != allowed {
                return Ok(());
            }
        } else {
            let Some(token) = parts.next() else {
                return Ok(());
            };
            let Some(saved) = value(tx, "invite")? else {
                return Ok(());
            };
            if now >= number(tx, "invite_end")?
                || !bool::from(saved.as_bytes().ct_eq(digest(token).as_bytes()))
            {
                return Ok(());
            }
        }
        owner = user.id;
        db::clear_invite(tx)?;
        set(tx, "owner", owner)?;
        "TeleBell 已绑定。发送 /help 查看指令。".to_owned()
    } else {
        if user.id != owner {
            return Ok(());
        }
        match cmd {
            "/start" => "TeleBell 已绑定此私聊。".into(),
            "/test" => "🔔 TeleBell 测试通知".into(),
            "/help" => "/start 绑定主人\n/status 运行状态\n/test 测试通知\n/help 查看帮助".into(),
            "/status" => format!(
                "TeleBell · {} · 已运行 {} 秒\n{}",
                c.mode.name(),
                uptime,
                db::status(tx)?
            ),
            _ => return Ok(()),
        }
    };
    // Keep a few places for owner commands even when the public queue is full.
    anyhow::ensure!(
        db::has_capacity(tx, c.queue_capacity + 16, now)?,
        "queue full"
    );
    db::insert(
        tx,
        &Event {
            source: "@bot".into(),
            key: None,
            text: reply,
        },
        owner,
        c,
        now,
    )?;
    Ok(())
}
