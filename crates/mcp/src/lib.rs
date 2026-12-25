//! One disabled-by-default MCP server per workspace. UI access is mediated
//! by a request queue. All side effects require a one-shot grant or explicit
//! tool-specific authorization.
mod agent;
mod bridge;
mod catalog;
mod execution;
mod files;
mod http;
mod protocol;
mod workspace;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bridge::Bridge;
use open_deveco_core::{AppServices, CoreError, CoreResult, ProjectInfo, mcp::*};
use protocol::{Client, Server, error};
use serde_json::{Value, json};
use std::{
    io::{BufRead, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const MAX_REQUEST: usize = 512 * 1024;
fn token() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub struct Host(pub AppServices);

impl Host {
    fn server(
        &self,
        project: ProjectInfo,
        settings: Settings,
        bridge: Arc<Bridge>,
    ) -> Result<Arc<Server>, String> {
        catalog::validate(&settings)?;
        let backend = Arc::new(workspace::Workspace::new(
            self.0.clone(),
            project,
            bridge.clone(),
        )?);
        Ok(Arc::new(Server {
            settings,
            bridge,
            backend,
            action: Mutex::default(),
        }))
    }
    /// The caller starts its own private child process. No listener or
    /// shared tokens. Grants are independent of any running GUI instance.
    pub fn stdio(&self, root: &Path, flags: &[String]) -> Result<(), String> {
        let mut settings = Settings {
            enabled: true,
            ..Settings::default()
        };
        for pair in flags.chunks(2) {
            match pair {
                [flag, value] if flag == "--allow-tool" => {
                    settings.allow.insert(value.clone());
                }
                [flag, value] if flag == "--tools" => catalog::filter(&mut settings, value)?,
                _ => {
                    return Err(
                        "Usage: open-deveco --mcp-stdio <workspace> [--tools RULES] [--allow-tool NAME]"
                            .into(),
                    );
                }
            }
        }
        let project = self
            .0
            .project
            .detect_project(root)
            .map_err(|e| e.to_string())?;
        let tc = self
            .0
            .project
            .load_toolchain_settings()
            .map_err(|e| e.to_string())?;
        self.0.lsp.configure_workspace(&project.root, &tc);
        let server = self.server(project, settings, Arc::new(Bridge::default()))?;
        serve_stdio(&server, std::io::stdin().lock(), std::io::stdout().lock())
            .map_err(|e| e.to_string())
    }
}

fn serve_stdio(
    server: &Server,
    mut input: impl BufRead,
    mut output: impl Write,
) -> std::io::Result<()> {
    let client = Client::default();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let n = input
            .by_ref()
            .take(MAX_REQUEST as u64 + 1)
            .read_until(b'\n', &mut bytes)?;
        if n == 0 {
            break;
        }
        let reply = if n > MAX_REQUEST {
            if bytes.last() != Some(&b'\n') {
                input.skip_until(b'\n')?;
            }
            Some(error(&Value::Null, -32600, "Request too large"))
        } else {
            match serde_json::from_slice(&bytes) {
                Ok(msg) => client.dispatch(server, &msg),
                Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
            }
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

impl Service for Host {
    fn agent(
        &self,
        project: ProjectInfo,
        hidden: std::collections::BTreeSet<String>,
    ) -> CoreResult<Arc<dyn AgentSession>> {
        let settings = Settings {
            hidden,
            ..Settings::default()
        };
        let server = self
            .server(project, settings, Arc::new(Bridge::interactive()))
            .map_err(CoreError::InvalidInput)?;
        Ok(Arc::new(agent::Local(server)))
    }

    fn tools(&self) -> Vec<Tool> {
        catalog::TOOLS.iter().map(|s| s.tool).collect()
    }
    fn clients(&self) -> Vec<&'static str> {
        let (Some(home), Some(config)) = (dirs::home_dir(), dirs::config_dir()) else {
            return vec![];
        };
        [
            ("VSCode", config.join("Code/User")),
            ("Cursor", home.join(".cursor")),
            ("Claude App", config.join("Claude")),
            ("Claude Code", home.join(".claude")),
            ("Codex", home.join(".codex")),
        ]
        .into_iter()
        .filter_map(|(client, path)| path.is_dir().then_some(client))
        .collect()
    }
    fn start(&self, project: ProjectInfo, settings: Settings) -> CoreResult<Arc<dyn Session>> {
        if !settings.enabled {
            return Err(CoreError::InvalidInput("MCP is disabled".into()));
        }
        let bridge = Arc::new(Bridge::interactive());
        let root = project.root.clone();
        let server = self
            .server(project, settings.clone(), bridge.clone())
            .map_err(CoreError::InvalidInput)?;
        start_server(root, server, bridge, settings)
    }
}

fn start_server(
    root: PathBuf,
    server: Arc<Server>,
    bridge: Arc<Bridge>,
    mut settings: Settings,
) -> CoreResult<Arc<dyn Session>> {
    let secret = token().map_err(CoreError::Internal)?;
    let failed = |e: std::io::Error| CoreError::Internal(e.to_string());
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, settings.port))
        .map_err(failed)?;
    listener.set_nonblocking(true).map_err(failed)?;
    let port = listener.local_addr().map_err(failed)?.port();
    settings.port = port;
    let router = http::router(server, &secret, port);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(failed)?;
    let listener = {
        let _enter = rt.enter();
        tokio::net::TcpListener::from_std(listener).map_err(failed)?
    };
    let (shutdown, stop) = tokio::sync::oneshot::channel();
    let stopped = bridge.clone();
    let thread = std::thread::Builder::new()
        .name("mcp-loopback".into())
        .spawn(move || {
            rt.block_on(async {
                tokio::select! {
                    _ = stop => {},
                    result = axum::serve(listener, router) => {
                        if let Err(e)=result {log::error!("MCP listener: {e}")}
                    }
                }
            });
            stopped.stop();
            rt.shutdown_background();
        })
        .map_err(failed)?;
    Ok(Arc::new(Live {
        bridge,
        secret,
        root,
        port,
        settings,
        shutdown: Mutex::new(Some(shutdown)),
        thread: Mutex::new(Some(thread)),
    }))
}

struct Live {
    bridge: Arc<Bridge>,
    secret: String,
    root: PathBuf,
    port: u16,
    settings: Settings,
    shutdown: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}
impl Session for Live {
    fn port(&self) -> u16 {
        self.port
    }
    fn poll(&self, view: &mut dyn FnMut() -> View) -> (Option<Approval>, Vec<Audit>) {
        self.bridge.poll(view)
    }
    fn poll_editor(&self, handle: &mut open_deveco_core::mcp::EditorHandler<'_>) {
        self.bridge.poll_editor(handle);
    }
    fn decide(&self, id: u64, permit: bool) {
        self.bridge.decide(id, permit)
    }
    fn stop(&self) {
        self.bridge.stop();
        if let Some(tx) = self.shutdown.lock().unwrap().take() {
            let _ = tx.send(());
        }
        // Release the listener before Apply reuses the same port.
        if let Some(thread) = self.thread.lock().unwrap().take()
            && thread.join().is_err()
        {
            log::error!("MCP listener stopped unexpectedly");
        }
    }
    fn snippet(&self, client: &str, transport: Transport) -> CoreResult<String> {
        let url = format!("http://127.0.0.1:{}/mcp", self.port);
        let auth = format!("Bearer {}", self.secret);
        let mut entry = if transport == Transport::Http {
            if client == "Codex" {
                return Ok(format!(
                    "[mcp_servers.open_deveco]\nurl = \"{url}\"\nhttp_headers = {{ Authorization = \"{auth}\" }}\n"
                ));
            }
            json!({"type":"http","url":url,"headers":{"Authorization":auth}})
        } else {
            let exe = std::env::current_exe().map_err(|e| CoreError::Internal(e.to_string()))?;
            let mut args = vec!["--mcp-stdio".to_string(), self.root.display().to_string()];
            if !self.settings.hidden.is_empty() {
                args.push("--tools".to_string());
                args.push(
                    self.settings
                        .hidden
                        .iter()
                        .map(|n| format!("-{n}"))
                        .collect::<Vec<_>>()
                        .join(","),
                );
            }
            // Never propagate persistent execution grants to another process.
            json!({"type":"stdio","command":exe,"args":args})
        };
        let key = if client == "VSCode" {
            "servers"
        } else {
            "mcpServers"
        };
        if client == "Cursor" || client == "Claude App" {
            entry.as_object_mut().unwrap().remove("type");
        }
        serde_json::to_string_pretty(&json!({(key):{"open-deveco":entry}}))
            .map_err(|e| CoreError::Internal(e.to_string()))
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod start_tests {
    use super::*;
    use crate::protocol::{Backend, VERSION};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::AtomicBool;

    struct DummyBackend;
    impl Backend for DummyBackend {
        fn invoke(&self, _: &str, _: &Value, _: &AtomicBool) -> Result<Value, String> {
            Ok(json!({}))
        }
    }

    fn make_server(settings: Settings) -> (Arc<Server>, Arc<Bridge>) {
        let bridge = Arc::new(Bridge::interactive());
        let server = Arc::new(Server {
            settings,
            backend: Arc::new(DummyBackend),
            bridge: bridge.clone(),
            action: Mutex::default(),
        });
        (server, bridge)
    }

    fn http_initialize(session: &dyn Session) -> std::io::Result<String> {
        let port = session.port();
        let snippet: Value =
            serde_json::from_str(&session.snippet("", Transport::Http).unwrap()).unwrap();
        let auth = snippet["mcpServers"]["open-deveco"]["headers"]["Authorization"]
            .as_str()
            .unwrap()
            .to_owned();
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": VERSION,
                "clientInfo": {"name": "test", "version": "1"},
                "capabilities": {}
            }
        })
        .to_string();
        let request = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: {auth}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let mut stream = TcpStream::connect(("127.0.0.1", port))?;
        stream.write_all(request.as_bytes())?;
        let mut response = String::new();
        stream.read_to_string(&mut response)?;
        Ok(response)
    }

    #[test]
    fn switching_to_occupied_port_fails_without_disrupting_active_listener() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let occupied = blocker.local_addr().unwrap().port();

        let s1_settings = Settings {
            enabled: true,
            port: 0,
            ..Settings::default()
        };
        let (server1, bridge1) = make_server(s1_settings.clone());
        let session1 = start_server(dir.path().to_path_buf(), server1, bridge1, s1_settings)
            .expect("initial listener should bind");
        let port1 = session1.port();
        assert!(
            http_initialize(&*session1)
                .unwrap()
                .starts_with("HTTP/1.1 200")
        );

        let s2_settings = Settings {
            enabled: true,
            port: occupied,
            ..Settings::default()
        };
        let (server2, bridge2) = make_server(s2_settings.clone());
        let failed = start_server(dir.path().to_path_buf(), server2, bridge2, s2_settings);
        assert!(
            matches!(failed, Err(CoreError::Internal(_))),
            "binding occupied port should fail cleanly"
        );
        assert!(
            http_initialize(&*session1)
                .unwrap()
                .starts_with("HTTP/1.1 200"),
            "existing listener must stay reachable after failed port bind"
        );

        let s3_settings = Settings {
            enabled: true,
            port: 0,
            ..Settings::default()
        };
        let (server3, bridge3) = make_server(s3_settings.clone());
        let session2 = start_server(dir.path().to_path_buf(), server3, bridge3, s3_settings)
            .expect("free port should bind while old session is still open");
        let port2 = session2.port();
        assert_ne!(port2, port1);
        assert!(
            http_initialize(&*session2)
                .unwrap()
                .starts_with("HTTP/1.1 200")
        );

        session1.stop();
        assert!(
            TcpStream::connect(("127.0.0.1", port1)).is_err(),
            "old port must stop listening after replacement is active"
        );
        assert!(
            http_initialize(&*session2)
                .unwrap()
                .starts_with("HTTP/1.1 200")
        );
        session2.stop();
    }
}
