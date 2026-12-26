//! Paired development host. The UI only sees the services from core.
//! Every pairing owns a disposable project mirror and a fresh session.
mod build;
mod debug;
mod device;
mod lsp;
mod operations;
#[cfg(feature = "server")]
mod server;
mod sync;
mod terminal;
mod workloads;
#[cfg(feature = "server")]
use server::Node;
#[cfg(feature = "server")]
pub use server::{serve, serve_with_pairing};

use open_deveco_core::{CompanionService, CoreError, CoreResult, LspService, TerminalService};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

const SESSION_IDLE: Duration = Duration::from_secs(3600);
const MAX_MESSAGE: u64 = 8 * 1024 * 1024;
const ROUTE: &str = "/open-deveco/v1";
fn failed(err: impl ToString) -> CoreError {
    CoreError::ProcessFailed(err.to_string())
}
fn invalid(err: impl ToString) -> CoreError {
    CoreError::InvalidInput(err.to_string())
}

/// Paths on the wire always use forward slashes, even on Windows nodes.
/// Check existing ancestors too, since a build may have produced symlinks.
fn join(root: &Path, relative: &str) -> CoreResult<PathBuf> {
    let mut path = root.to_path_buf();
    if relative.is_empty() {
        return Ok(path);
    }
    for part in relative.split('/') {
        if part.contains(['\\', ':', '\0'])
            || part.chars().any(char::is_control)
            || !matches!(
                Path::new(part).components().next(),
                Some(Component::Normal(_))
            )
        {
            return Err(invalid("Expected a project-relative path"));
        }
        path.push(part);
        match path.symlink_metadata() {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(invalid("Linked paths cannot be synchronized"));
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed(e)),
            _ => {}
        }
    }
    Ok(path)
}

fn relative(root: &Path, path: &Path) -> CoreResult<String> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| invalid("Select a file in the paired project"))?;
    let mut parts = Vec::new();
    for item in rel.components() {
        let Component::Normal(name) = item else {
            return Err(invalid("Invalid project path"));
        };
        parts.push(
            name.to_str()
                .ok_or_else(|| invalid("Expected a UTF-8 path"))?,
        );
    }
    let wire = parts.join("/");
    join(root, &wire)?;
    Ok(wire)
}

fn endpoint(value: &str) -> CoreResult<String> {
    let value = value.trim().trim_end_matches('/');
    let uri = value
        .parse::<ureq::http::Uri>()
        .map_err(|_| invalid("Invalid companion endpoint"))?;
    let loopback = matches!(uri.host(), Some("127.0.0.1" | "[::1]"));
    if !(uri.scheme_str() == Some("https") || loopback && uri.scheme_str() == Some("http"))
        || uri.authority().is_none_or(|a| a.as_str().contains('@'))
        || uri.query().is_some()
        || uri.path() != "/"
        || value.contains(['#', '\\'])
    {
        return Err(invalid(
            "Use HTTPS or an HTTP loopback tunnel without credentials or a URL path",
        ));
    }
    Ok(value.to_owned())
}

struct Connection {
    root: PathBuf,
    agent: ureq::Agent,
    url: String,
    token: String,
    sync: Mutex<sync::Index>,
}

impl Connection {
    fn relative(&self, path: &Path) -> CoreResult<String> {
        relative(&self.root, path)
    }
    fn call<T: DeserializeOwned>(&self, method: &str, args: &impl Serialize) -> CoreResult<T> {
        let request = serde_json::to_vec(args).map_err(invalid)?;
        if request.len() as u64 > MAX_MESSAGE {
            return Err(invalid("Companion request is too large"));
        }
        let timeout = match method {
            "build" | "operations" | "workload" => 1800,
            "lsp" | "debug" | "device" => 120,
            _ => 15,
        };
        let mut response = self
            .agent
            .post(format!("{}{ROUTE}/{method}", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .content_type("application/json")
            .config()
            .timeout_global(Some(Duration::from_secs(timeout)))
            .build()
            .send(request.as_slice())
            .map_err(|err| match err {
                ureq::Error::StatusCode(401 | 403) if method == "pair" => {
                    invalid("Pairing code was rejected or expired")
                }
                ureq::Error::StatusCode(401 | 403) => {
                    failed("Development node session unauthorized")
                }
                ureq::Error::Timeout(_) => failed("Connection to the development node timed out"),
                ureq::Error::StatusCode(_) => failed("Unexpected development node response"),
                _ => failed("The development node rejected the request or is unreachable"),
            })?;
        if response.status().as_u16() != 200 {
            return Err(failed("Unexpected development node response"));
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_MESSAGE)
            .read_to_vec()
            .map_err(failed)?;
        serde_json::from_slice::<Result<T, String>>(&bytes)
            .map_err(|_| failed("Invalid development node response"))?
            .map_err(failed)
    }
}

#[derive(Default)]
struct PairingSlot {
    next_seq: u64,
    in_flight: Option<u64>,
}

struct PairingGuard {
    slot: Arc<Mutex<PairingSlot>>,
    token: u64,
}

impl Drop for PairingGuard {
    fn drop(&mut self) {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if slot.in_flight == Some(self.token) {
            slot.in_flight = None;
        }
    }
}

/// Reuse this one instance for build, devices, debug, LSP and terminal services.
#[derive(Clone)]
pub struct Client {
    active: Arc<RwLock<Option<Arc<Connection>>>>,
    pairing: Arc<Mutex<PairingSlot>>,
    terminals: Arc<terminal::Terminals>,
    devices: Arc<device::Devices>,
    debug: Arc<debug::DebugSessions>,
    local_terminal: Option<Arc<dyn TerminalService>>,
    local_lsp: Arc<dyn LspService>,
    lsp: Arc<lsp::LspState>,
    builds: Arc<build::Builds>,
    capture: Arc<Mutex<workloads::Capture>>,
}

impl Client {
    pub fn new(
        local_lsp: Arc<dyn LspService>,
        local_terminal: Option<Arc<dyn TerminalService>>,
    ) -> Self {
        Self {
            local_lsp,
            local_terminal,
            active: Default::default(),
            pairing: Default::default(),
            terminals: Default::default(),
            devices: Default::default(),
            debug: Default::default(),
            lsp: Default::default(),
            builds: Default::default(),
            capture: Default::default(),
        }
    }
    fn connection(&self) -> CoreResult<Arc<Connection>> {
        self.active
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| failed("Connect a remote development node for this project"))
    }

    fn pairing_cancelled(&self, token: u64) -> bool {
        self.pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .in_flight
            != Some(token)
    }

    fn cleanup_stale_connection(connection: Connection) {
        std::thread::spawn(move || {
            let _ = connection.call::<()>("disconnect", &());
        });
    }

    fn clear(&self) {
        {
            let mut slot = self.pairing.lock().unwrap_or_else(|e| e.into_inner());
            slot.in_flight = None;
            slot.next_seq = slot.next_seq.wrapping_add(1);
        }
        let old = self
            .active
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(connection) = old {
            self.cancel_poll();
            self.terminals.disconnect();
            self.devices.disconnect();
            self.debug.reset();
            std::thread::spawn(move || {
                let _ = connection.call::<()>("disconnect", &());
            });
        }
    }
}

impl CompanionService for Client {
    fn connect(&self, root: &Path, endpoint_url: &str, key: &str) -> CoreResult<()> {
        if self.connected_root().is_some() {
            return Err(invalid("Disconnect the previous development node first"));
        }
        if !root.is_absolute() || !root.is_dir() || root.parent().is_none() || root.is_symlink() {
            return Err(invalid("Open a project before pairing"));
        }
        let url = endpoint(endpoint_url)?;
        let key = key.trim();
        if key.len() != 43
            || !key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err(invalid("Invalid pairing code"));
        }
        let token = {
            let mut slot = self.pairing.lock().unwrap_or_else(|e| e.into_inner());
            if slot.in_flight.is_some() {
                return Err(invalid("Pairing already in progress"));
            }
            slot.next_seq = slot.next_seq.wrapping_add(1).max(1);
            slot.in_flight = Some(slot.next_seq);
            slot.next_seq
        };
        let _guard = PairingGuard {
            slot: self.pairing.clone(),
            token,
        };
        let mut conn = Connection {
            root: root.to_owned(),
            url,
            token: key.to_owned(),
            sync: Default::default(),
            agent: ureq::Agent::config_builder()
                .proxy(None)
                .timeout_connect(Some(Duration::from_secs(6)))
                .max_redirects(0)
                .build()
                .into(),
        };
        conn.token = conn.call("pair", &())?;
        if self.pairing_cancelled(token) {
            Self::cleanup_stale_connection(conn);
            return Err(failed("Development node pairing was cancelled"));
        }
        if let Err(err) = conn
            .synchronize()
            .and_then(|_| self.terminals.discover(&conn))
        {
            let _ = conn.call::<()>("disconnect", &());
            return Err(err);
        }
        let connection = Arc::new(conn);
        {
            let mut active = self.active.write().unwrap_or_else(|e| e.into_inner());
            if self.pairing_cancelled(token) || active.is_some() {
                drop(active);
                std::thread::spawn(move || {
                    let _ = connection.call::<()>("disconnect", &());
                });
                return Err(failed("Development node pairing was cancelled"));
            }
            *active = Some(connection.clone());
        }
        let active = Arc::downgrade(&self.active);
        let workers = (
            self.terminals.clone(),
            self.devices.clone(),
            self.debug.clone(),
        );
        std::thread::spawn(move || {
            let mut last_seen = std::time::Instant::now();
            loop {
                std::thread::sleep(Duration::from_secs(30));
                let Some(active) = active.upgrade() else {
                    break;
                };
                if !active
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .is_some_and(|c| Arc::ptr_eq(c, &connection))
                {
                    break;
                }
                if connection.call::<()>("ping", &()).is_ok() {
                    last_seen = std::time::Instant::now();
                } else if last_seen.elapsed() >= SESSION_IDLE {
                    // Keep the same disposable workspace and rotated credential
                    // across brief network loss. Never replay a mutating call.
                    let mut slot = active.write().unwrap_or_else(|e| e.into_inner());
                    if slot.as_ref().is_some_and(|c| Arc::ptr_eq(c, &connection)) {
                        slot.take();
                        workers.0.disconnect();
                        workers.1.disconnect();
                        workers.2.reset();
                    }
                    break;
                }
            }
        });
        Ok(())
    }

    fn disconnect(&self) {
        self.clear();
    }
    fn connected_root(&self) -> Option<PathBuf> {
        self.connection().ok().map(|c| c.root.clone())
    }
    fn has_local_terminal(&self) -> bool {
        self.local_terminal.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restricts_endpoints_before_sending_pairing_material() {
        for value in [
            "http://example.org",
            "http://127.0.0.1.example",
            "https://x@host",
            "https://host?q=1",
            "https://host/#fragment",
            "https://host/sub",
        ] {
            assert!(endpoint(value).is_err(), "{value}");
        }
        assert_eq!(
            endpoint("http://127.0.0.1:8831/").unwrap(),
            "http://127.0.0.1:8831"
        );
        assert!(endpoint("https://host").is_ok());
    }
    #[test]
    fn rejects_traversal_and_links_even_before_an_output_exists() {
        let dir = tempfile::tempdir().unwrap();
        for path in [
            "..",
            "foo/../x",
            "a//b",
            "/etc",
            "file:ads",
            r"C:\root",
            r"..\outside",
        ] {
            assert!(join(dir.path(), path).is_err());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path(), dir.path().join("link")).unwrap();
            assert!(join(dir.path(), "link/out").is_err());
        }
        assert_eq!(
            relative(dir.path(), &dir.path().join("sub/new")).unwrap(),
            "sub/new"
        );
    }

    struct StubLsp;
    impl LspService for StubLsp {
        fn name(&self) -> &'static str {
            "stub-lsp"
        }
        fn open_document(
            &self,
            _: &Path,
            _: open_deveco_core::LanguageId,
            _: &str,
        ) -> CoreResult<()> {
            Ok(())
        }
        fn close_document(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn lint_document(
            &self,
            _: &Path,
            _: &str,
        ) -> CoreResult<Vec<open_deveco_core::Diagnostic>> {
            Ok(Vec::new())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.to_owned())
        }
        fn hover(
            &self,
            _: &Path,
            _: &str,
            _: open_deveco_core::TextPosition,
        ) -> CoreResult<Option<open_deveco_core::HoverInfo>> {
            Ok(None)
        }
        fn goto_definition(
            &self,
            _: &Path,
            _: &str,
            _: open_deveco_core::TextPosition,
        ) -> CoreResult<Option<open_deveco_core::LocationLink>> {
            Ok(None)
        }
        fn rename(
            &self,
            _: &Path,
            _: &str,
            _: open_deveco_core::TextPosition,
            _: &str,
        ) -> CoreResult<Option<open_deveco_core::WorkspaceEdit>> {
            Ok(None)
        }
        fn workspace_symbols(&self, _: &str) -> CoreResult<Vec<open_deveco_core::WorkspaceSymbol>> {
            Ok(Vec::new())
        }
    }

    fn respond_http(mut stream: std::net::TcpStream, status: &str, body: &[u8]) -> String {
        use std::io::{Read, Write};
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let mut raw = Vec::new();
        let mut buf = [0u8; 512];
        let mut body_start = None;
        let mut expected_len = None;
        loop {
            let reached_end = body_start
                .zip(expected_len)
                .is_some_and(|(start, len)| raw.len() >= start + len);
            if reached_end {
                break;
            }
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    raw.extend_from_slice(&buf[..n]);
                    if body_start.is_none()
                        && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        let start = pos + 4;
                        body_start = Some(start);
                        let headers = String::from_utf8_lossy(&raw[..pos]);
                        let content_length = headers
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                if name.trim().eq_ignore_ascii_case("content-length") {
                                    value.trim().parse::<usize>().ok()
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(0);
                        expected_len = Some(content_length);
                    }
                }
            }
        }
        let header = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(header.as_bytes());
        if !body.is_empty() {
            let _ = stream.write_all(body);
        }
        let _ = stream.flush();
        let _ = stream.shutdown(std::net::Shutdown::Write);
        while matches!(stream.read(&mut buf), Ok(n) if n > 0) {}
        String::from_utf8_lossy(&raw).into_owned()
    }

    #[test]
    fn pairing_errors_preserve_categories_without_echoing_secrets() {
        let client = Client::new(Arc::new(StubLsp), None);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let secret_key = "SecretOneTimeCode_0123456789ABCDEFGHJKLMNPQ";
        assert_eq!(secret_key.len(), 43);

        let project_err = client
            .connect(
                Path::new("relative/project"),
                "http://127.0.0.1:8831",
                secret_key,
            )
            .unwrap_err();
        assert!(matches!(project_err, CoreError::InvalidInput(ref msg) if msg.contains("project")));
        assert!(!project_err.to_string().contains(secret_key));

        let secret_endpoint =
            "https://user:top-secret-pass@node.example.test/?token=secret123#frag";
        let endpoint_err = client
            .connect(&root, secret_endpoint, secret_key)
            .unwrap_err();
        assert!(matches!(
            endpoint_err,
            CoreError::InvalidInput(ref msg)
                if msg.contains("HTTPS") || msg.contains("endpoint")
        ));
        for secret in [
            "top-secret-pass",
            "secret123",
            "node.example.test",
            secret_key,
        ] {
            assert!(!endpoint_err.to_string().contains(secret));
        }

        let short_secret = "short-secret-token";
        let code_err = client
            .connect(&root, "http://127.0.0.1:8831", short_secret)
            .unwrap_err();
        assert!(
            matches!(code_err, CoreError::InvalidInput(ref msg) if msg.contains("pairing code"))
        );
        assert!(!code_err.to_string().contains(short_secret));

        // Simulate a reachable node rejecting a syntactically valid one-time pairing code (HTTP 401).
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = respond_http(stream, "401 Unauthorized", b"");
            }
        });
        let rejected = client
            .connect(&root, &format!("http://{addr}"), secret_key)
            .unwrap_err();
        let _ = handle.join();
        assert!(matches!(
            rejected,
            CoreError::InvalidInput(ref msg) if msg.contains("Pairing code was rejected")
        ));
        assert!(!rejected.to_string().contains(secret_key));

        // Connect to a closed port -> unreachable connection error, never echoing secrets.
        let closed_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_addr = closed_listener.local_addr().unwrap();
        drop(closed_listener);
        let unreachable = client
            .connect(&root, &format!("http://{closed_addr}"), secret_key)
            .unwrap_err();
        assert!(matches!(unreachable, CoreError::ProcessFailed(_)));
        assert!(!unreachable.to_string().contains(secret_key));
    }

    #[test]
    fn cancelled_in_flight_pairing_cleans_up_late_session_and_allows_immediate_retry() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let client = Arc::new(Client::new(Arc::new(StubLsp), None));
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let secret_key = "SecretOneTimeCode_0123456789ABCDEFGHJKLMNPQ";

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let pair_entered = Arc::new(AtomicBool::new(false));
        let release_pair = Arc::new(AtomicBool::new(false));
        let disconnect_seen = Arc::new(AtomicBool::new(false));
        let pair_entered_srv = pair_entered.clone();
        let release_pair_srv = release_pair.clone();
        let disconnect_seen_srv = disconnect_seen.clone();

        let server = std::thread::spawn(move || {
            for idx in 0..2 {
                let Ok((stream, _)) = listener.accept() else {
                    break;
                };
                pair_entered_srv.store(true, Ordering::Release);
                let deadline = std::time::Instant::now() + Duration::from_secs(3);
                while !release_pair_srv.load(Ordering::Acquire)
                    && std::time::Instant::now() < deadline
                {
                    std::thread::sleep(Duration::from_millis(2));
                }
                let body: &[u8] = if idx == 0 {
                    br#"{"Ok":"rotated-token"}"#
                } else {
                    br#"{"Ok":null}"#
                };
                let req = respond_http(stream, "200 OK", body);
                if req.contains("/disconnect") {
                    disconnect_seen_srv.store(true, Ordering::Release);
                }
            }
        });

        let client_worker = client.clone();
        let root_worker = root.clone();
        let url = format!("http://{addr}");
        let pairing =
            std::thread::spawn(move || client_worker.connect(&root_worker, &url, secret_key));

        let wait_deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !pair_entered.load(Ordering::Acquire) && std::time::Instant::now() < wait_deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(pair_entered.load(Ordering::Acquire));

        // Cancel/disconnect while pairing is in flight, then verify immediate re-pair attempt does
        // not fail with "Pairing already in progress".
        client.disconnect();
        let retry_closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let retry_addr = retry_closed.local_addr().unwrap();
        drop(retry_closed);
        let retry_err = client
            .connect(&root, &format!("http://{retry_addr}"), secret_key)
            .unwrap_err();
        assert!(matches!(retry_err, CoreError::ProcessFailed(_)));

        // Allow delayed pair request to complete: late session must be disconnected, not activated.
        release_pair.store(true, Ordering::Release);
        let late_err = pairing.join().unwrap().unwrap_err();
        assert!(matches!(late_err, CoreError::ProcessFailed(_)));
        assert!(client.connected_root().is_none());

        let cleanup_deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !disconnect_seen.load(Ordering::Acquire)
            && std::time::Instant::now() < cleanup_deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(disconnect_seen.load(Ordering::Acquire));
        let _ = server.join();
    }
}
