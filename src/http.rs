use crate::{
    bot,
    config::{Config, Mode, digest, now},
    db::{self, Accepted, Db, Event},
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode as Code},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use subtle::ConstantTimeEq;
use tokio::time::Instant;

#[derive(Clone)]
struct App {
    c: Arc<Config>,
    db: Db,
    start: Instant,
    limits: Arc<Mutex<HashMap<String, (u64, u32)>>>,
}

pub const MAX_BODY: usize = 32 * 1024;

pub fn valid_event_id(key: &str) -> bool {
    (1..=128).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic())
}

pub fn routes(c: Arc<Config>, db: Db, start: Instant) -> Router {
    let webhook = c.mode == Mode::Webhook;
    let mut router = Router::new().route(
        "/notify",
        post(notify).layer(DefaultBodyLimit::max(MAX_BODY)),
    );
    if webhook {
        router = router.route(
            "/telegram",
            post(update).layer(DefaultBodyLimit::max(1024 * 1024)),
        );
    }
    router.with_state(App {
        c,
        db,
        start,
        limits: Default::default(),
    })
}

fn header<'a>(headers: &'a HeaderMap, key: &str) -> Option<&'a str> {
    let mut values = headers.get_all(key).iter();
    let first = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(first)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    title: Option<String>,
    content: String,
}

fn fail(code: Code, why: &'static str) -> Response {
    (code, Json(json!({"error":why}))).into_response()
}

async fn notify(State(app): State<App>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(token) = header(&headers, "authorization").and_then(|s| s.strip_prefix("Bearer "))
    else {
        return fail(Code::UNAUTHORIZED, "unauthorized");
    };
    let Some((source, _)) = app
        .c
        .sources
        .iter()
        .find(|(_, s)| bool::from(s.as_bytes().ct_eq(token.as_bytes())))
    else {
        return fail(Code::UNAUTHORIZED, "unauthorized");
    };
    {
        let minute = app.start.elapsed().as_secs() / 60;
        let mut limits = app.limits.lock().expect("rate limit");
        let count = limits.entry(source.clone()).or_insert((minute, 0));
        if count.0 != minute {
            *count = (minute, 0)
        }
        if count.1 >= app.c.requests_per_minute {
            return fail(Code::TOO_MANY_REQUESTS, "rate_limit");
        }
        count.1 += 1;
    }
    let key = if headers.contains_key("idempotency-key") {
        match header(&headers, "idempotency-key") {
            Some(s) if valid_event_id(s) => Some(digest(s)),
            _ => return fail(Code::BAD_REQUEST, "invalid_event_id"),
        }
    } else {
        None
    };
    let mime = header(&headers, "content-type")
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let msg = match mime.as_str() {
        "application/json" => match serde_json::from_slice::<Message>(&body) {
            Ok(m) => m,
            Err(_) => return fail(Code::BAD_REQUEST, "invalid_json"),
        },
        "text/plain" => match std::str::from_utf8(&body) {
            Ok(text) => Message {
                title: None,
                content: text.to_owned(),
            },
            Err(_) => return fail(Code::BAD_REQUEST, "invalid_text"),
        },
        _ => return fail(Code::UNSUPPORTED_MEDIA_TYPE, "unsupported_type"),
    };
    if msg.content.trim().is_empty() {
        return fail(Code::BAD_REQUEST, "empty_content");
    }
    let title = msg.title.as_deref().unwrap_or_default().trim();
    let text = if title.is_empty() {
        msg.content
    } else {
        format!("{title}\n{}", msg.content)
    };
    if text.contains('\0') {
        return fail(Code::BAD_REQUEST, "invalid_text");
    }
    if text.encode_utf16().count() > 4096 {
        return fail(Code::PAYLOAD_TOO_LARGE, "message_too_long");
    }
    let event = Event {
        source: source.clone(),
        key,
        text,
    };
    let c = app.c.clone();
    match app
        .db
        .call(move |sql| db::submit(sql, &event, &c, now()))
        .await
    {
        Ok(Accepted::Id(id)) => (Code::ACCEPTED, Json(json!({"id":id}))).into_response(),
        Ok(Accepted::Unbound) => fail(Code::SERVICE_UNAVAILABLE, "unbound"),
        Ok(Accepted::Full) => fail(Code::SERVICE_UNAVAILABLE, "queue_full"),
        Ok(Accepted::Conflict) => fail(Code::CONFLICT, "id_conflict"),
        Err(_) => fail(Code::SERVICE_UNAVAILABLE, "storage_unavailable"),
    }
}
async fn update(State(app): State<App>, headers: HeaderMap, body: Bytes) -> Code {
    let Some(secret) = header(&headers, "x-telegram-bot-api-secret-token") else {
        return Code::UNAUTHORIZED;
    };
    if !app
        .c
        .webhook_secret
        .as_ref()
        .is_some_and(|v| bool::from(v.as_bytes().ct_eq(secret.as_bytes())))
    {
        return Code::UNAUTHORIZED;
    }
    let Ok(update) = serde_json::from_slice::<bot::Update>(&body) else {
        return Code::BAD_REQUEST;
    };
    let c = app.c.clone();
    match app
        .db
        .call(move |sql| bot::handle(sql, &c, update, now(), app.start.elapsed().as_secs()))
        .await
    {
        Ok(()) => Code::OK,
        Err(_) => Code::SERVICE_UNAVAILABLE,
    }
}
