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

/// Reuse this one instance for build, devices, debug, LSP and terminal services.
#[derive(Clone)]
pub struct Client {
    active: Arc<RwLock<Option<Arc<Connection>>>>,
    pairing: Arc<Mutex<()>>,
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

    fn clear(&self) {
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
        let _guard = self
            .pairing
            .try_lock()
            .map_err(|_| invalid("Pairing already in progress"))?;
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
        if let Err(err) = conn
            .synchronize()
            .and_then(|_| self.terminals.discover(&conn))
        {
            let _ = conn.call::<()>("disconnect", &());
            return Err(err);
        }
        let connection = Arc::new(conn);
        *self.active.write().unwrap_or_else(|e| e.into_inner()) = Some(connection.clone());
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
            if let Ok((mut stream, _)) = listener.accept() {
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
                let _ = stream.write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Write);
                while matches!(stream.read(&mut buf), Ok(n) if n > 0) {}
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
}
