//! Streamable HTTP, scoped to one IPv4 loopback endpoint. Responses may be
//! single SSE events. There are no unsolicited events, so GET returns 405.
use crate::{
    protocol::{Client, Server, VERSION, error},
    token,
};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, atomic::Ordering},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

const SESSION: &str = "mcp-session-id";
struct Host {
    server: Arc<Server>,
    key: String,
    host: String,
    peers: Mutex<HashMap<String, (Arc<Client>, Instant)>>,
    limit: Arc<Semaphore>,
}
impl Host {
    fn accepts(&self, headers: &HeaderMap) -> Result<(), StatusCode> {
        if headers.get_all("host").iter().count() != 1
            || headers["host"] != self.host
            || headers
                .get_all("origin")
                .iter()
                .any(|origin| *origin != format!("http://{}", self.host))
        {
            return Err(StatusCode::FORBIDDEN);
        }
        if headers.get_all("authorization").iter().count() != 1
            || headers["authorization"] != self.key
        {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if headers.get_all(SESSION).iter().count() > 1
            || headers
                .get_all("mcp-protocol-version")
                .iter()
                .any(|v| v != VERSION)
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        if self.server.bridge.stopped.load(Ordering::Acquire) {
            return Err(StatusCode::GONE);
        }
        Ok(())
    }
}
pub(crate) fn router(server: Arc<Server>, secret: &str, port: u16) -> Router {
    let host = Arc::new(Host {
        server,
        key: format!("Bearer {secret}"),
        host: format!("127.0.0.1:{port}"),
        peers: Mutex::default(),
        limit: Arc::new(Semaphore::new(8)),
    });
    Router::new()
        .route("/mcp", post(message).delete(disconnect))
        .layer(DefaultBodyLimit::max(crate::MAX_REQUEST))
        .with_state(host)
}

async fn disconnect(
    State(h): State<Arc<Host>>,
    headers: HeaderMap,
) -> Result<StatusCode, StatusCode> {
    h.accepts(&headers)?;
    let key = headers
        .get(SESSION)
        .and_then(|v| v.to_str().ok())
        .ok_or(StatusCode::BAD_REQUEST)?;
    let (c, _) = h
        .peers
        .lock()
        .unwrap()
        .remove(key)
        .ok_or(StatusCode::NOT_FOUND)?;
    c.cancel();
    Ok(StatusCode::NO_CONTENT)
}

async fn message(
    State(h): State<Arc<Host>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, StatusCode> {
    h.accepts(&headers)?;
    if !headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        })
    {
        return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return Ok((
            StatusCode::BAD_REQUEST,
            [("content-type", "application/json")],
            error(&Value::Null, -32700, "Parse error").to_string(),
        )
            .into_response());
    };
    let mut new_id = None;
    let client = {
        let mut peers = h.peers.lock().unwrap();
        peers.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(1800));
        if let Some(key) = headers.get(SESSION) {
            let (client, seen) = peers
                .get_mut(key.to_str().map_err(|_| StatusCode::BAD_REQUEST)?)
                .ok_or(StatusCode::NOT_FOUND)?;
            *seen = Instant::now();
            client.clone()
        } else {
            if msg["method"] != "initialize" {
                return Err(StatusCode::BAD_REQUEST);
            }
            if peers.len() >= 32 {
                return Err(StatusCode::TOO_MANY_REQUESTS);
            }
            new_id = Some(token().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?);
            Arc::new(Client::default())
        }
    };
    let reply = if msg["method"] == "tools/call" || msg["method"] == "resources/read" {
        let permit = h
            .limit
            .clone()
            .try_acquire_owned()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        let server = h.server.clone();
        let c = client.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            c.dispatch(&server, &msg)
        })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    } else {
        client.dispatch(&h.server, &msg)
    };
    let Some(reply) = reply else {
        return Ok(StatusCode::ACCEPTED.into_response());
    };
    let sse = headers
        .get("accept")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/event-stream") && !v.contains("application/json"));
    let (content_type, data) = if sse {
        (
            "text/event-stream",
            format!("event: message\ndata: {reply}\n\n"),
        )
    } else {
        ("application/json", reply.to_string())
    };
    let mut response = (
        [
            ("content-type", content_type),
            ("cache-control", "no-store"),
        ],
        data,
    )
        .into_response();
    if let Some(key) = new_id
        && reply.get("result").is_some()
    {
        response.headers_mut().insert(
            SESSION,
            HeaderValue::from_str(&key).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        );
        h.peers
            .lock()
            .unwrap()
            .insert(key, (client, Instant::now()));
    }
    Ok(response)
}
