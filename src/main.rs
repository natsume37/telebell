mod bot;
mod cli;
mod config;
mod db;
mod http;
mod telegram;

#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use config::{Config, now};
use std::{
    fs::{self, File, OpenOptions},
    io::IsTerminal,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{net::TcpListener, time::Instant};

const HELP: &str = "TeleBell · private Telegram notifications
Usage: telebell init [--env] [--config PATH]
       telebell [run|check|link|status] [--config PATH] [--id NUMBER]
       telebell send [--title TITLE] [--idempotency-key KEY] [--] [TEXT]
  init     Create a private config interactively, or use --env for env references
  send     Submit TEXT or piped UTF-8 to TELEBELL_URL using TELEBELL_PUSH_KEY
           Prints the accepted ID. No server configuration required
  run      Start relay (default)
  check    Validate configuration and environment offline
  link     Rotate a one-time owner link (interactive terminal only)
  status   Read local queue status offline, optionally by notification ID
Default config: telebell.toml. Start with telebell init.
Default send URL: http://127.0.0.1:8787/notify
Example: telebell send --title Backup --idempotency-key run-42 \"Task complete\"";

#[tokio::main]
async fn main() {
    if let Err(e) = cli().await {
        eprintln!("telebell: {e}");
        std::process::exit(1);
    }
}

async fn cli() -> Result<()> {
    let mut cmd = None;
    let mut notification = None;
    let mut path = PathBuf::from("telebell.toml");
    let mut env_only = false;
    let mut args = std::env::args_os().skip(1).peekable();
    if args.next_if(|a| a == "send").is_some() {
        return cli::send(args).await;
    }
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-V" | "--version") => {
                println!("telebell {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("-h" | "--help") => {
                println!("{HELP}");
                return Ok(());
            }
            Some("-c" | "--config") => path = args.next().context("missing config path")?.into(),
            Some("--id") if notification.is_none() => {
                let id = args
                    .next()
                    .and_then(|arg| arg.to_str()?.parse::<i64>().ok())
                    .filter(|id| *id > 0)
                    .context("expected a positive notification ID")?;
                notification = Some(id);
            }
            Some("--env") if !env_only => env_only = true,
            Some("init" | "run" | "check" | "link" | "status") if cmd.is_none() => cmd = Some(arg),
            _ => bail!("{HELP}"),
        }
    }
    let action = cmd.as_ref().and_then(|a| a.to_str()).unwrap_or("run");
    ensure!(
        notification.is_none() || action == "status",
        "--id requires status"
    );
    if action == "init" {
        return cli::init(&path, env_only);
    }
    ensure!(!env_only, "--env requires init");
    let c = Arc::new(Config::load(&path)?);
    let file = c.data_dir.join("telebell.sqlite");
    match action {
        "run" => run(c, &file).await,
        "check" => {
            println!("configuration OK ({})", c.mode.name());
            Ok(())
        }
        _ => {
            ensure!(file.is_file(), "no database; start telebell first");
            let mut sql = db::open(&file)?;
            db::verify_identity(&sql, &c)?;
            if action == "link" {
                ensure!(
                    std::io::stdout().is_terminal(),
                    "link requires a private interactive terminal"
                );
                ensure!(c.owner_id.is_none(), "owner_id configured");
                println!(
                    "Private owner link (5 min): {}",
                    db::invite(&mut sql, now())?
                );
            } else if let Some(id) = notification {
                println!("{}", db::notification(&sql, id)?);
            } else {
                println!(
                    "Bound: {}\n{}",
                    db::number(&sql, "owner")? > 0,
                    db::status(&sql)?
                );
            }
            Ok(())
        }
    }
}

fn lock(dir: &Path) -> Result<File> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .recursive(true)
        .create(dir)
        .context("cannot create data directory")?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("instance.lock"))
        .context("cannot write data directory")?;
    file.try_lock()
        .context("data directory already in use or cannot be locked")?;
    Ok(file)
}

async fn shutdown() -> Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate())?;
        tokio::select! {result=tokio::signal::ctrl_c()=>result?,_=term.recv()=>{}}
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    Ok(())
}

async fn run(c: Arc<Config>, file: &Path) -> Result<()> {
    let tg = telegram::Telegram::new(&c)?;
    let listener = TcpListener::bind(c.listen)
        .await
        .context("cannot bind HTTP listener")?;
    serve(c, file, tg, listener).await
}

async fn serve(
    c: Arc<Config>,
    file: &Path,
    tg: telegram::Telegram,
    listener: TcpListener,
) -> Result<()> {
    let _lock = lock(&c.data_dir)?;
    let start = Instant::now();
    let mut sql = db::open(file).context("database open or migration failed")?;
    db::setup(&mut sql, &c, now())?;
    let db = db::Db::start(sql);
    let router = http::routes(c.clone(), db.clone(), start);
    eprintln!(
        "TeleBell listening on {} (requested {})",
        c.listen,
        c.mode.name()
    );
    let tty = std::io::stdout().is_terminal();
    tokio::select! {
        ret = axum::serve(listener, router).into_future() => ret.context("HTTP server failed"),
        ret = telegram::connections(tg.clone(), db.clone(), c, start, tty) => ret,
        ret = telegram::dispatch(tg, db) => ret,
        ret = shutdown() => ret,
    }
}
