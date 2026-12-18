use super::*;
use axum::{Json, Router, extract::Path as HttpPath, routing::post};
use config::{Mode, digest};
use db::{Accepted, Event, Outcome};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{sync::Mutex, time::Duration};
use telegram::Telegram;

const KEY: &str = "secret-test-source-token-0001";
const HOOK: &str = "secret-test-hook-token-unique";
const URL: &str = "https://example.org/telegram";

fn cfg(mode: Mode) -> Config {
    Config {
        bot_token: "42:fake-test-token-only-123456".into(),
        owner_id: Some(123),
        mode,
        webhook_secret: Some(HOOK.into()),
        webhook_url: Some(URL.into()),
        sources: [("backup".into(), KEY.into())].into(),
        ..Default::default()
    }
}
fn memory(c: &Config) -> Connection {
    let mut conn = db::open(Path::new(":memory:")).unwrap();
    db::setup(&mut conn, c, 0).unwrap();
    conn
}
fn data(id: i64, user: i64, text: &str) -> Value {
    json!({"update_id":id,"message":{"from":{"id":user,"is_bot":false},
    "chat":{"type":"private","id":user},"text":text}})
}
fn handle(conn: &mut Connection, c: &Config, msg: Value, time: i64) {
    bot::handle(conn, c, serde_json::from_value(msg).unwrap(), time, 0).unwrap()
}
fn event() -> Event {
    Event {
        source: "backup".into(),
        text: "private backup".into(),
        key: Some(digest("run-01")),
    }
}
fn bound(db: &Connection) {
    db::set(db, "owner", 123).unwrap()
}
fn state(db: &Connection, id: i64) -> (String, Option<String>) {
    db.query_row("SELECT state,body FROM jobs WHERE id=?", [id], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .unwrap()
}

#[test]
fn config_and_directory_guards() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("conf 文件.toml");
    let sample = include_str!("../telebell.example.toml")
        .replace("env:TELEBELL_BOT_TOKEN", "42:fake-token-1234567")
        .replace("env:TELEBELL_PUSH_KEY", KEY);
    fs::write(&path, &sample).unwrap();
    let c = Config::load(&path).unwrap();
    assert!(c.listen.ip().is_loopback());
    assert_eq!(c.ttl_seconds, 86400);
    assert_eq!(c.data_dir, dir.path().join("data"));
    let _held = lock(&c.data_dir).unwrap();
    assert!(lock(&c.data_dir).is_err());
    fs::write(&path, format!("{sample}\n??")).unwrap();
    assert!(!Config::load(&path).err().unwrap().to_string().contains(KEY));
    let mut c = cfg(Mode::Webhook);
    c.validate().unwrap();
    c.webhook_secret = Some(KEY.into());
    assert!(c.validate().is_err());
    c.webhook_secret = Some(HOOK.into());
    c.webhook_url = Some("http://example.org/telegram".into());
    assert!(c.validate().is_err());
    c.owner_id = Some(-3);
    c.webhook_url = Some(URL.into());
    assert!(c.validate().is_err());
}

#[test]
fn configured_owner_private_only_and_commands_once() {
    for mode in [Mode::Polling, Mode::Webhook] {
        let mut c = cfg(mode);
        let mut sql = memory(&c);
        assert!(db::invite(&mut sql, 10).is_err());
        let mut group = data(1, 123, "/start");
        group["message"]["chat"]["type"] = json!("group");
        handle(&mut sql, &c, group, 1);
        handle(&mut sql, &c, data(2, 999, "/start"), 2);
        assert_eq!(db::number(&sql, "owner").unwrap(), 0);
        for (n, cmd) in ["/start", "/test", "/help", "/status"].iter().enumerate() {
            for _ in 0..2 {
                handle(&mut sql, &c, data(10 + n as i64, 123, cmd), 10);
            }
            handle(&mut sql, &c, data(20 + n as i64, 999, cmd), 10);
        }
        assert_eq!(db::pending(&sql).unwrap(), 4);
        assert_eq!(
            bot::offset(&sql, 11).unwrap(),
            if mode == Mode::Polling { 24 } else { 0 }
        );
        assert_eq!(db::number(&sql, "owner").unwrap(), 123);
        c.owner_id = Some(456);
        assert!(db::setup(&mut sql, &c, 11).is_err());
        c.owner_id = None;
        c.bot_token = "17:another-fake-token-000".into();
        assert!(db::setup(&mut sql, &c, 11).is_err());
    }
}

#[test]
fn link_rotation_expiry_and_single_use() {
    let mut c = cfg(Mode::Polling);
    c.owner_id = None;
    let mut sql = memory(&c);
    db::set(&sql, "username", "testbot").unwrap();
    let cmd = |s: String| format!("/start {}", s.split_once('=').unwrap().1);
    let old = cmd(db::invite(&mut sql, 0).unwrap());
    let expiring = cmd(db::invite(&mut sql, 1).unwrap());
    handle(&mut sql, &c, data(1, 1, &old), 2);
    handle(&mut sql, &c, data(2, 1, &expiring), 301);
    handle(&mut sql, &c, data(3, 1, "/start"), 302);
    assert_eq!(db::number(&sql, "owner").unwrap(), 0);
    let valid = cmd(db::invite(&mut sql, 303).unwrap());
    handle(&mut sql, &c, data(4, 123, &valid), 304);
    handle(&mut sql, &c, data(5, 234, &valid), 304);
    assert_eq!(db::number(&sql, "owner").unwrap(), 123);
    assert!(db::value(&sql, "invite").unwrap().is_none());
    assert!(db::invite(&mut sql, 305).is_err());
}

#[test]
fn durable_unknown_retry_and_cleanup() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("队列 test.sqlite");
    let mut c = cfg(Mode::Polling);
    c.max_attempts = 2;
    let mut conn = db::open(&path).unwrap();
    db::setup(&mut conn, &c, 100).unwrap();
    assert_eq!(
        db::submit(&mut conn, &event(), &c, 100).unwrap(),
        Accepted::Unbound
    );
    bound(&conn);
    let id = db::submit(&mut conn, &event(), &c, 100).unwrap();
    assert_eq!(id, Accepted::Id(1));
    drop(conn);
    let mut conn = db::open(&path).unwrap();
    db::setup(&mut conn, &c, 101).unwrap();
    let job = db::claim(&mut conn, 101).unwrap().unwrap();
    assert_eq!(job.attempt, 1);
    drop(conn); // process dies while sending
    let mut conn = db::open(&path).unwrap();
    db::setup(&mut conn, &c, 102).unwrap();
    assert!(db::claim(&mut conn, 102).unwrap().is_none());
    let retry = db::claim(&mut conn, 103).unwrap().unwrap();
    assert_eq!(retry.attempt, 2);
    db::finish(&mut conn, &retry, Outcome::Unknown, 104).unwrap();
    db::setup(&mut conn, &c, 105).unwrap();
    assert!(db::claim(&mut conn, 999).unwrap().is_none());
    assert_eq!(state(&conn, 1), ("unknown".into(), None));
    assert_eq!(db::submit(&mut conn, &event(), &c, 999).unwrap(), id);
}

#[test]
fn ttl_is_fixed_at_insert_and_rate_limit_survives_restart() {
    let mut c = cfg(Mode::Webhook);
    let mut conn = memory(&c);
    bound(&conn);
    db::submit(&mut conn, &event(), &c, 0).unwrap();
    let job = db::claim(&mut conn, 1).unwrap().unwrap();
    db::finish(&mut conn, &job, Outcome::Limited(45), 1).unwrap();
    c.ttl_seconds = 72 * 3600;
    db::setup(&mut conn, &c, 10).unwrap();
    assert!(db::claim(&mut conn, 45).unwrap().is_none());
    assert_eq!(
        db::submit(&mut conn, &event(), &c, 45).unwrap(),
        Accepted::Id(1)
    );
    let another = Event {
        source: "other".into(),
        ..event()
    };
    db::submit(&mut conn, &another, &c, 45).unwrap();
    db::setup(&mut conn, &c, 86400).unwrap();
    assert_eq!(state(&conn, 1), ("expired".into(), None));
    let job = db::claim(&mut conn, 108000).unwrap().unwrap();
    assert_eq!(job.id, 2);
    db::finish(&mut conn, &job, Outcome::Sent, 108001).unwrap();
    assert_eq!(state(&conn, 2), ("sent".into(), None));
    db::setup(&mut conn, &c, 108002).unwrap();
    assert!(db::claim(&mut conn, 108002).unwrap().is_none());
}

#[test]
fn cooldown_covers_the_full_retry_interval_after_restart() {
    let c = cfg(Mode::Polling);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cooldown.sqlite");
    let mut sql = db::open(&file).unwrap();
    db::setup(&mut sql, &c, 10).unwrap();
    bound(&sql);
    let msg = Event {
        key: None,
        ..event()
    };
    for _ in 0..2 {
        db::submit(&mut sql, &msg, &c, 10).unwrap();
    }
    let first = db::claim(&mut sql, 10).unwrap().unwrap();
    // A reply at 10.82s is stored as 10. The first safe whole second is 13.
    db::finish(&mut sql, &first, Outcome::Limited(2), 10).unwrap();
    drop(sql);
    let mut sql = db::open(&file).unwrap();
    db::setup(&mut sql, &c, 11).unwrap();
    assert!(db::claim(&mut sql, 12).unwrap().is_none());
    let next = db::claim(&mut sql, 13).unwrap().unwrap();
    assert_ne!(next.id, first.id);
    db::finish(&mut sql, &next, Outcome::Sent, 13).unwrap();
    assert_eq!(db::claim(&mut sql, 13).unwrap().unwrap().id, first.id);
}

#[test]
fn full_queue_reclaims_expired_jobs_but_keeps_inflight_and_dedup() {
    let mut c = cfg(Mode::Polling);
    c.queue_capacity = 1;
    c.ttl_seconds = 2;
    let mut sql = memory(&c);
    bound(&sql);
    let other = Event {
        key: None,
        ..event()
    };
    assert_eq!(
        db::submit(&mut sql, &event(), &c, 0).unwrap(),
        Accepted::Id(1)
    );
    assert_eq!(db::submit(&mut sql, &other, &c, 1).unwrap(), Accepted::Full);
    assert_eq!(
        db::submit(&mut sql, &other, &c, 2).unwrap(),
        Accepted::Id(2)
    );
    assert_eq!(state(&sql, 1), ("expired".into(), None));
    assert_eq!(
        db::submit(&mut sql, &event(), &c, 2).unwrap(),
        Accepted::Id(1)
    );
    let sending = db::claim(&mut sql, 3).unwrap().unwrap();
    assert_eq!(db::submit(&mut sql, &other, &c, 4).unwrap(), Accepted::Full);
    db::finish(&mut sql, &sending, Outcome::Sent, 4).unwrap();
    assert_eq!(state(&sql, 2), ("sent".into(), None));
}

#[test]
fn write_failure_cannot_commit_update_or_ack_notification() {
    let c = cfg(Mode::Polling);
    let mut conn = memory(&c);
    conn.execute_batch("CREATE TRIGGER simulate_full BEFORE INSERT ON jobs BEGIN SELECT RAISE(ABORT,'storage failed'); END;").unwrap();
    assert!(
        bot::handle(
            &mut conn,
            &c,
            serde_json::from_value(data(1, 123, "/start")).unwrap(),
            1,
            0
        )
        .is_err()
    );
    assert_eq!(db::number(&conn, "owner").unwrap(), 0);
    assert_eq!(db::number(&conn, "offset").unwrap(), 0);
    bound(&conn);
    assert!(db::submit(&mut conn, &event(), &c, 1).is_err());
    assert_eq!(db::pending(&conn).unwrap(), 0);
}

async fn serve(router: Router) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    addr
}
#[test]
fn init_writes_only_references_and_refuses_existing_configs() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("本地 测试.toml");
    cli::init(&file, true).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        include_str!("../telebell.example.toml")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o077, 0);
    }
    fs::write(&file, "keep").unwrap();
    assert!(cli::init(&file, true).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), "keep");
}

#[tokio::test]
async fn send_uses_existing_notify_contract_and_deduplication() {
    let c = Arc::new(cfg(Mode::Polling));
    let conn = memory(&c);
    bound(&conn);
    let db = db::Db::start(conn);
    let addr = serve(http::routes(c, db.clone(), Instant::now())).await;
    let url = reqwest::Url::parse(&format!("http://{addr}/notify")).unwrap();
    let send = |key, content: &str| {
        cli::submit(
            url.clone(),
            key,
            Some("标题".into()),
            Some("run-1".into()),
            content.into(),
        )
    };
    assert_eq!(send(KEY, "完成").await.unwrap(), 1);
    assert_eq!(send(KEY, "完成").await.unwrap(), 1);
    assert_eq!(
        send(KEY, "变更").await.unwrap_err().to_string(),
        "TeleBell HTTP 409"
    );
    assert_eq!(
        send(HOOK, "完成").await.unwrap_err().to_string(),
        "TeleBell HTTP 401"
    );
    assert_eq!(
        cli::submit(url, KEY, None, None, "正文".into())
            .await
            .unwrap(),
        2
    );
    db.call(|sql| {
        assert_eq!(state(sql, 1).1.as_deref(), Some("标题\n完成"));
        assert_eq!(state(sql, 2).1.as_deref(), Some("正文"));
        Ok(())
    })
    .await
    .unwrap();
}

#[derive(Default)]
struct Mock {
    hook: String,
    hook_reply: Option<Value>,
    messages: Vec<Value>,
    updates: Vec<Value>,
    next_error: Option<i64>,
}
async fn fake(c: &Config, m: Arc<Mutex<Mock>>) -> Telegram {
    let respond = move |HttpPath((token, method)): HttpPath<(String, String)>,
                        Json(input): Json<Value>| async move {
        assert!(token.starts_with("bot42:"));
        let mut state = m.lock().unwrap();
        let result = match method.as_str() {
            "getMe" => json!({"id":42,"username":"FakeBot"}),
            "getWebhookInfo" => json!({"url":state.hook}),
            "setWebhook" | "deleteWebhook" => {
                assert_eq!(input["drop_pending_updates"], false);
                if method == "setWebhook" {
                    assert_eq!(input["secret_token"], HOOK);
                    if let Some(response) = state.hook_reply.take() {
                        return Json(response);
                    }
                }
                state.hook = input["url"].as_str().unwrap_or_default().to_string();
                json!(true)
            }
            "getUpdates" => json!(std::mem::take(&mut state.updates)),
            "sendMessage" => {
                if let Some(code) = state.next_error.take() {
                    return Json(
                        json!({"ok":false, "error_code":code, "parameters":{"retry_after":17}}),
                    );
                }
                state.messages.push(input);
                json!({"message_id":12})
            }
            _ => panic!("unexpected call"),
        };
        Json(json!({"ok":true, "result":result}))
    };
    let router = Router::new().route("/{bot}/{method}", post(respond));
    Telegram::mock(c, serve(router).await)
}
fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap()
}
#[tokio::test]
async fn both_modes_through_real_http_and_sqlite() {
    for mode in [Mode::Webhook, Mode::Polling] {
        let c = Arc::new(cfg(mode));
        let db = db::Db::start(memory(&c));
        let mock = Arc::new(Mutex::new(Mock::default()));
        let tg = fake(&c, mock.clone()).await;
        tg.connect(&c, &db).await.unwrap();
        let start = Instant::now();
        let addr = serve(http::routes(c.clone(), db.clone(), start)).await;
        let url = format!("http://{addr}/notify");
        let cl = client();
        let post = || {
            cl.post(&url)
                .bearer_auth(KEY)
                .header("content-type", "text/plain")
                .body("磁盘已满")
        };
        assert_eq!(post().send().await.unwrap().status(), 503);
        let update = data(88, 123, "/start");
        let hook = || cl.post(format!("http://{addr}/telegram")).json(&update);
        if mode == Mode::Webhook {
            assert_eq!(
                hook()
                    .header("X-Telegram-Bot-Api-Secret-Token", KEY)
                    .send()
                    .await
                    .unwrap()
                    .status(),
                401
            );
            for _ in 0..2 {
                assert_eq!(
                    hook()
                        .header("X-Telegram-Bot-Api-Secret-Token", HOOK)
                        .send()
                        .await
                        .unwrap()
                        .status(),
                    200
                );
            }
        } else {
            assert_eq!(hook().send().await.unwrap().status(), 404);
            mock.lock().unwrap().updates.push(update);
            tg.poll_once(&db, c.clone(), start).await.unwrap();
        }
        let (one, two) = tokio::join!(
            post().header("idempotency-key", "test").send(),
            post().header("idempotency-key", "test").send()
        );
        let one = one.unwrap();
        assert_eq!(one.status(), 202);
        assert_eq!(
            one.json::<Value>().await.unwrap(),
            two.unwrap().json::<Value>().await.unwrap()
        );
        assert_eq!(
            cl.post(&url)
                .bearer_auth(KEY)
                .header("idempotency-key", "test")
                .json(&json!({"content":"changed"}))
                .send()
                .await
                .unwrap()
                .status(),
            409
        );
        assert_eq!(
            cl.post(&url)
                .bearer_auth(KEY)
                .json(&json!({"title":"备份","content":"成功"}))
                .send()
                .await
                .unwrap()
                .status(),
            202
        );
        assert_eq!(
            cl.post(&url)
                .bearer_auth(KEY)
                .json(&json!({"content":"oops","chat_id":456}))
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
        assert_eq!(
            cl.post(&url)
                .bearer_auth(HOOK)
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        assert_eq!(
            cl.post(&url)
                .bearer_auth(KEY)
                .send()
                .await
                .unwrap()
                .status(),
            415
        );
        assert_eq!(
            cl.post(&url)
                .bearer_auth(KEY)
                .header("content-type", "text/plain")
                .body("x".repeat(4097))
                .send()
                .await
                .unwrap()
                .status(),
            413
        );
        assert_eq!(db.call(|sql| db::pending(sql)).await.unwrap(), 3);
        let worker = tokio::spawn(telegram::dispatch(tg, db.clone()));
        tokio::time::timeout(Duration::from_secs(6), async {
            while db.call(|sql| db::pending(sql)).await.unwrap() != 0 {
                tokio::time::sleep(Duration::from_millis(30)).await
            }
        })
        .await
        .unwrap();
        worker.abort();
        let m = mock.lock().unwrap();
        assert_eq!(m.messages.len(), 3);
        assert_eq!(m.messages[1]["text"], "磁盘已满");
        assert_eq!(m.messages[2]["text"], "备份\n成功");
        assert!(m.messages.iter().all(|v| v["chat_id"] == 123));
    }
}

#[tokio::test]
async fn safe_switch_and_error_classification() {
    let c = cfg(Mode::Webhook);
    let mock = Arc::new(Mutex::new(Mock::default()));
    let db = db::Db::start(memory(&c));
    let tg = fake(&c, mock.clone()).await;
    mock.lock().unwrap().hook = "https://unrelated.example/".into();
    assert!(tg.connect(&c, &db).await.is_err());
    assert_eq!(mock.lock().unwrap().hook, "https://unrelated.example/");
    mock.lock().unwrap().hook.clear();
    tg.connect(&c, &db).await.unwrap();
    assert_eq!(mock.lock().unwrap().hook, URL);
    tg.connect(&cfg(Mode::Polling), &db).await.unwrap();
    assert_eq!(mock.lock().unwrap().hook, "");
    let job = db::Job {
        id: 1,
        body: "test".into(),
        owner: 123,
        attempt: 1,
        expires: now() + 60,
    };
    for code in [429, 401, 400, 500] {
        mock.lock().unwrap().next_error = Some(code);
        assert!(matches!(
            (code, tg.send(&job).await),
            (429, Outcome::Limited(17))
                | (401, Outcome::Unauthorized)
                | (400, Outcome::Permanent)
                | (500, Outcome::Unknown)
        ));
    }
}

#[tokio::test]
async fn rejected_webhook_registration_does_not_authorize_removal() {
    let mut c = cfg(Mode::Webhook);
    let polling = cfg(Mode::Polling);
    let mock = Arc::new(Mutex::new(Mock::default()));
    let db = db::Db::start(memory(&c));
    let tg = fake(&c, mock.clone()).await;
    tg.connect(&c, &db).await.unwrap();
    let new_url = "https://other.example.org/telegram";
    c.webhook_url = Some(new_url.into());

    for reply in [
        json!({"ok":false,"error_code":400}),
        json!({"ok":false,"error_code":429,"parameters":{"retry_after":3}}),
        json!({"ok":true,"result":false}),
    ] {
        mock.lock().unwrap().hook = URL.into();
        mock.lock().unwrap().hook_reply = Some(reply);
        assert!(tg.connect(&c, &db).await.is_err());
        // Another client registered the rejected URL independently.
        mock.lock().unwrap().hook = new_url.into();
        assert!(tg.connect(&polling, &db).await.is_err());
        assert_eq!(mock.lock().unwrap().hook, new_url);
    }
    mock.lock().unwrap().hook = URL.into();
    tg.connect(&polling, &db).await.unwrap();
    assert!(mock.lock().unwrap().hook.is_empty());
}

#[tokio::test]
async fn ambiguous_webhook_registration_can_still_be_recovered() {
    let c = cfg(Mode::Webhook);
    let mock = Arc::new(Mutex::new(Mock::default()));
    let db = db::Db::start(memory(&c));
    let tg = fake(&c, mock.clone()).await;
    mock.lock().unwrap().hook_reply = Some(json!({"ok":false,"error_code":500}));
    assert!(tg.connect(&c, &db).await.is_err());
    // Telegram applied the change, but the successful response was lost.
    mock.lock().unwrap().hook = URL.into();
    // A subsequent rejected change must preserve that observed registration.
    let mut replacement = cfg(Mode::Webhook);
    replacement.webhook_url = Some("https://other.example.org/telegram".into());
    mock.lock().unwrap().hook_reply = Some(json!({"ok":false,"error_code":400}));
    assert!(tg.connect(&replacement, &db).await.is_err());
    tg.connect(&cfg(Mode::Polling), &db).await.unwrap();
    assert!(mock.lock().unwrap().hook.is_empty());
}

#[tokio::test]
async fn limits_and_credentials_are_scoped_to_source() {
    let mut config = cfg(Mode::Polling);
    config
        .sources
        .insert("second".into(), "a-second-service-with-a-key".into());
    config.requests_per_minute = 1;
    config.queue_capacity = 1;
    let sql = memory(&config);
    bound(&sql);
    let db = db::Db::start(sql);
    let addr = serve(http::routes(Arc::new(config), db.clone(), Instant::now())).await;
    let cl = client();
    let send = |auth: &str| {
        cl.post(format!("http://{addr}/notify"))
            .bearer_auth(auth)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body("demo")
            .send()
    };
    assert_eq!(send(KEY).await.unwrap().status(), 202);
    assert_eq!(send(KEY).await.unwrap().status(), 429);
    assert_eq!(
        send("a-second-service-with-a-key").await.unwrap().status(),
        503
    );
    assert_eq!(db.call(|sql| db::pending(sql)).await.unwrap(), 1);
}

#[tokio::test]
async fn concurrent_link_redemption_has_one_winner() {
    let mut c = cfg(Mode::Webhook);
    c.owner_id = None;
    let mut sql = memory(&c);
    db::set(&sql, "username", "TestBot").unwrap();
    let url = db::invite(&mut sql, now()).unwrap();
    let cmd = format!("/start {}", url.split_once('=').unwrap().1);
    let db = db::Db::start(sql);
    let addr = serve(http::routes(Arc::new(c), db.clone(), Instant::now())).await;
    let cl = client();
    let start = |uid| {
        cl.post(format!("http://{addr}/telegram"))
            .header("X-Telegram-Bot-Api-Secret-Token", HOOK)
            .json(&data(uid, uid, &cmd))
            .send()
    };
    let (a, b) = tokio::join!(start(123), start(234));
    assert_eq!(a.unwrap().status(), 200);
    assert_eq!(b.unwrap().status(), 200);
    assert!(matches!(
        db.call(|s| db::number(s, "owner")).await.unwrap(),
        123 | 234
    ));
    assert_eq!(db.call(|sql| db::pending(sql)).await.unwrap(), 1);
}

#[test]
fn irreversible_errors_and_late_receipts() {
    let mut c = cfg(Mode::Polling);
    c.ttl_seconds = 4;
    let mut sql = memory(&c);
    bound(&sql);
    let msg = Event {
        key: None,
        ..event()
    };
    for (out, expected, at) in [
        (Outcome::Sent, "sent", 9),
        (Outcome::Permanent, "failed", 3),
        (Outcome::Unknown, "unknown", 4),
    ] {
        db::submit(&mut sql, &msg, &c, 0).unwrap();
        let job = db::claim(&mut sql, 3).unwrap().unwrap();
        db::finish(&mut sql, &job, out, at).unwrap();
        assert_eq!(state(&sql, job.id), (expected.into(), None));
    }
    assert!(db::claim(&mut sql, 10).unwrap().is_none());
    db::sweep(&sql, 86400 * 8).unwrap();
    assert_eq!(
        db::status(&sql).unwrap(),
        "待发 0 · 失败 0 · 未确认 0 · 过期 0\n最近通知 暂无记录"
    );
}

#[test]
fn existing_unversioned_database_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("existing.sqlite");
    let sql = Connection::open(&file).unwrap();
    sql.execute_batch("CREATE TABLE other(v TEXT); INSERT INTO other VALUES('kept');")
        .unwrap();
    assert!(db::open(&file).is_err());
    let prior: String = sql
        .query_row("SELECT v FROM other", [], |r| r.get(0))
        .unwrap();
    assert_eq!(prior, "kept");
    assert!(sql.prepare("SELECT * FROM jobs").is_err());
}

#[test]
fn unrecognized_schema_is_preserved() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("future.sqlite");
    let sql = Connection::open(&f).unwrap();
    sql.execute_batch("PRAGMA user_version=999;").unwrap();
    assert!(db::open(&f).is_err());
    assert_eq!(
        sql.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        999
    );
}

// Run the real listeners, worker and storage lifecycle, using loopback for all Telegram traffic.
#[tokio::test]
async fn restart_during_outage_keeps_only_live_notifications() {
    let d = tempfile::tempdir().unwrap();
    let mut c = cfg(Mode::Webhook);
    c.data_dir = d.path().to_owned();
    let file = d.path().join("telebell.sqlite");
    let mock = Arc::new(Mutex::new(Mock::default()));
    let tg = fake(&c, mock.clone()).await;
    let start = || async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let tg = tg.clone();
        let path = file.clone();
        let c = Arc::new(Config {
            data_dir: d.path().to_owned(),
            ..cfg(Mode::Webhook)
        });
        let task = tokio::spawn(async move { super::serve(c, &path, tg, listener).await });
        (format!("http://{addr}"), task)
    };
    let (address, first) = start().await;
    let cl = client();
    let binding = cl
        .post(format!("{address}/telegram"))
        .header("X-Telegram-Bot-Api-Secret-Token", HOOK)
        .json(&data(5, 123, "/start"))
        .send()
        .await
        .unwrap();
    assert!(binding.status().is_success());
    let wait = |n| {
        let file = file.clone();
        async move {
            let target = n;
            tokio::time::timeout(Duration::from_secs(8), async {
                loop {
                    if db::open(&file)
                        .unwrap()
                        .query_row("SELECT count(*) FROM jobs WHERE state='sent'", [], |r| {
                            r.get::<_, i64>(0)
                        })
                        .unwrap()
                        >= target
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
            })
            .await
            .unwrap()
        }
    };
    wait(1).await;
    // Freeze dispatch, submit pending notifications and restart the entire service.
    let sql = db::open(&file).unwrap();
    db::set(&sql, "cooldown", now() + 3600).unwrap();
    for text in ["expired", "deliver me"] {
        let resp = cl
            .post(format!("{address}/notify"))
            .bearer_auth(KEY)
            .header("content-type", "text/plain")
            .body(text)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 202);
    }
    first.abort();
    let _ = first.await;
    sql.execute("UPDATE jobs SET expires=? WHERE body='expired'", [now()])
        .unwrap();
    db::set(&sql, "cooldown", 0).unwrap();
    drop(sql);
    let (_, second) = start().await;
    wait(2).await;
    second.abort();
    let _ = second.await;
    let sql = db::open(&file).unwrap();
    assert_eq!(state(&sql, 2), ("expired".into(), None));
    assert_eq!(state(&sql, 3), ("sent".into(), None));
    let sent = &mock.lock().unwrap().messages;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["text"], "deliver me");
}

#[tokio::test]
async fn deadline_is_checked_again_after_claim() {
    let c = cfg(Mode::Polling);
    let mut sql = memory(&c);
    bound(&sql);
    db::submit(&mut sql, &event(), &c, 0).unwrap();
    let job = db::claim(&mut sql, 1).unwrap().unwrap();
    let mock = Arc::new(Mutex::new(Mock::default()));
    let tg = fake(&c, mock.clone()).await;
    let outcome = tg.send(&job).await;
    assert!(matches!(outcome, Outcome::Expired));
    db::finish(&mut sql, &job, outcome, now()).unwrap();
    assert_eq!(state(&sql, job.id), ("expired".into(), None));
    assert!(db::notification(&sql, job.id).unwrap().contains("0/32"));
    assert!(mock.lock().unwrap().messages.is_empty());
}

#[tokio::test]
async fn dropped_reply_is_retried_without_reusing_an_attempt() {
    let c = cfg(Mode::Polling);
    let mut sql = memory(&c);
    bound(&sql);
    let at = now();
    db::submit(&mut sql, &event(), &c, at).unwrap();
    let job = db::claim(&mut sql, at).unwrap().unwrap();
    // Consume the full payload, then close without writing any response.
    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tg = Telegram::mock(&c, socket.local_addr().unwrap());
    let reader = async move {
        let (peer, _) = socket.accept().await.unwrap();
        let mut buf = [0; 4096];
        let mut used = 0;
        loop {
            peer.readable().await.unwrap();
            match peer.try_read(&mut buf[used..]) {
                Ok(0) => panic!("missing sendMessage payload"),
                Ok(n) => used += n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(e) => panic!("{e}"),
            }
            if let Some(pos) = buf[..used].windows(4).position(|w| w == b"\r\n\r\n")
                && let Ok(body) = serde_json::from_slice::<Value>(&buf[pos + 4..used])
            {
                assert_eq!(body["text"], event().text);
                break;
            }
        }
    };
    let (outcome, ()) = tokio::join!(tg.send(&job), reader);
    assert!(matches!(outcome, Outcome::Unknown));
    db::finish(&mut sql, &job, outcome, at).unwrap();
    assert!(db::claim(&mut sql, at + 1).unwrap().is_none());
    let retry = db::claim(&mut sql, at + 2).unwrap().unwrap();
    assert_eq!(retry.attempt, 2);
    let mock = Arc::new(Mutex::new(Mock::default()));
    let tg = fake(&c, mock).await;
    db::finish(&mut sql, &retry, tg.send(&retry).await, at + 2).unwrap();
    assert_eq!(state(&sql, job.id), ("sent".into(), None));
    let summary = db::notification(&sql, job.id).unwrap();
    assert!(summary.contains("2/32") && !summary.contains(&job.body));
}

#[tokio::test]
#[ignore = "requires Python 3 and openssl with -addext"]
async fn local_https_proxy() {
    let c = cfg(Mode::Webhook);
    let db = db::Db::start(memory(&c));
    let addr = serve(http::routes(Arc::new(c), db.clone(), Instant::now())).await;
    let exit = tokio::task::spawn_blocking(move || {
        let dir = tempfile::tempdir().unwrap();
        std::process::Command::new("python3")
            .arg("tests/https_proxy.py")
            .arg(addr.port().to_string())
            .arg(dir.path())
            .env("TEST_HOOK", HOOK)
            .env("TEST_PUSH_KEY", KEY)
            .status()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(exit.success());
    assert_eq!(db.call(|sql| db::pending(sql)).await.unwrap(), 2);
}
