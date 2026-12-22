//! Single-user node. Bind to loopback and require an authenticated tunnel
//! when crossing machines. Pairing grants the same privileges as a terminal.
use super::*;
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path as RoutePath, State},
    http::{HeaderMap, StatusCode},
    routing::post,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use open_deveco_core::{AppServices, ToolchainSettings};
use serde_json::Value;
use std::{io::IsTerminal, time::Instant};

pub(crate) struct Node {
    pub(crate) services: AppServices,
    pub(crate) root: PathBuf,
    pub(crate) terminals: terminal::NodeTerminals,
    pub(crate) debug: debug::NodeDebug,
    pub(crate) devices: device::NodeDevices,
    pub(crate) files: Mutex<sync::Mirror>,
    pub(crate) jobs: workloads::Jobs,
    pub(crate) building: Mutex<()>,
    tools: ToolchainSettings,
    // Delete only our disposable directory, after all service handles close.
    _folder: tempfile::TempDir,
}

impl Node {
    fn new(services: AppServices) -> CoreResult<Self> {
        let folder = tempfile::Builder::new()
            .prefix("open-deveco-node-")
            .tempdir()
            .map_err(failed)?;
        let root = folder.path().canonicalize().map_err(failed)?;
        let tools = services.project.load_toolchain_settings()?;
        services.device.configure_toolchain(&tools);
        Ok(Self {
            services,
            root,
            tools,
            terminals: Default::default(),
            debug: Default::default(),
            devices: Default::default(),
            files: Default::default(),
            building: Default::default(),
            jobs: Default::default(),
            _folder: folder,
        })
    }
    pub(crate) fn resolve(&self, relative: &str) -> CoreResult<PathBuf> {
        join(&self.root, relative)
    }
    pub(crate) fn toolchain(&self) -> ToolchainSettings {
        self.tools.clone()
    }
    fn dispatch(&self, method: &str, args: Value) -> CoreResult<Value> {
        match method {
            "ping" => Ok(Value::Null),
            "sync" => sync::handle(self, args),
            "terminal" => terminal::handle(self, args),
            "device" => device::handle(self, args),
            "debug" => debug::handle(self, args),
            "lsp" => lsp::handle(self, args),
            "operations" => operations::handle(self, args),
            "workload" => workloads::handle(self, args),
            "build" | "cancel" | "output" => build::handle(self, method, args),
            _ => Err(invalid("Unknown companion operation")),
        }
    }
}

fn token() -> CoreResult<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(failed)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

struct Access {
    token: String,
    paired: bool,
    closed: bool,
    last: Instant,
}
impl Access {
    fn expired(&self) -> bool {
        self.closed
            || self.last.elapsed()
                > if self.paired {
                    SESSION_IDLE
                } else {
                    Duration::from_secs(300)
                }
    }
    fn authorize(
        &mut self,
        method: &str,
        headers: &HeaderMap,
    ) -> Result<Option<String>, StatusCode> {
        let bearer = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "));
        if self.expired()
            || bearer != Some(self.token.as_str())
            || self.paired == (method == "pair")
        {
            return Err(StatusCode::UNAUTHORIZED);
        }
        self.last = Instant::now();
        match method {
            "pair" => {
                self.token = token().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                self.paired = true;
                Ok(Some(self.token.clone()))
            }
            "disconnect" => {
                self.closed = true;
                Ok(None)
            }
            _ => Ok(None),
        }
    }
}

struct Session {
    node: Node,
    access: Mutex<Access>,
    permits: tokio::sync::Semaphore,
}

async fn rpc(
    State(session): State<Arc<Session>>,
    RoutePath(method): RoutePath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Vec<u8>, StatusCode> {
    let secret = session
        .access
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .authorize(&method, &headers)?;
    let result = if let Some(secret) = secret {
        Ok(Value::String(secret))
    } else if matches!(method.as_str(), "disconnect" | "ping") {
        Ok(Value::Null)
    } else {
        let _permit = session
            .permits
            .try_acquire()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        let node = session.clone();
        tokio::task::spawn_blocking(move || {
            let args = serde_json::from_slice(&body).map_err(invalid)?;
            node.node.dispatch(&method, args)
        })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    };
    let bytes = serde_json::to_vec(&result.map_err(|e| e.to_string()))
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if bytes.len() as u64 > MAX_MESSAGE {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    Ok(bytes)
}

fn app(session: Arc<Session>) -> Router {
    Router::new()
        .route(&format!("{ROUTE}/{{method}}"), post(rpc))
        .layer(DefaultBodyLimit::max(MAX_MESSAGE as usize))
        .with_state(session)
}

async fn run(listener: tokio::net::TcpListener, session: Arc<Session>) -> CoreResult<()> {
    axum::serve(listener, app(session.clone()))
        .with_graceful_shutdown(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if session
                    .access
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .expired()
                {
                    session.node.jobs.cancel_all();
                    session.node.services.profiler.cancel_capture();
                    let _ = session.node.services.build.cancel_active();
                    break;
                }
            }
        })
        .await
        .map_err(failed)
}

impl Session {
    fn new(services: AppServices, key: String) -> CoreResult<Arc<Self>> {
        Ok(Arc::new(Self {
            node: Node::new(services)?,
            permits: tokio::sync::Semaphore::new(20),
            access: Mutex::new(Access {
                token: key,
                paired: false,
                closed: false,
                last: Instant::now(),
            }),
        }))
    }
}

/// Start one foreground node. Never put a pairing credential in argv or in a log.
pub fn serve(services: AppServices, port: u16) -> CoreResult<()> {
    if !std::io::stderr().is_terminal() {
        return Err(invalid(
            "Start the companion in an interactive terminal to display its pairing code",
        ));
    }
    serve_with_pairing(services, port, |address, key| {
        eprintln!("Development node at http://{address}");
        eprintln!("Only pair a trusted client. It can use your shell, build tools and devices.");
        eprintln!("One-time pairing code (expires in five minutes)\n{key}");
    })
}

/// Allow a foreground host to present the one-time code on a private surface.
/// The callback receives the bound loopback address and must not log the key.
pub fn serve_with_pairing(
    services: AppServices,
    port: u16,
    ready: impl FnOnce(std::net::SocketAddr, &str),
) -> CoreResult<()> {
    let key = token()?;
    let session = Session::new(services, key.clone())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(failed)?;
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .map_err(failed)?;
        ready(listener.local_addr().map_err(failed)?, &key);
        run(listener, session).await
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pairing_rotates_the_code_and_closing_revokes_the_session() {
        let mut access = Access {
            token: token().unwrap(),
            paired: false,
            closed: false,
            last: Instant::now(),
        };
        let mut headers = HeaderMap::new();
        assert!(access.authorize("pair", &headers).is_err());
        headers.insert(
            "authorization",
            format!("Bearer {}", access.token).parse().unwrap(),
        );
        assert!(access.authorize("terminal", &headers).is_err());
        let session = access.authorize("pair", &headers).unwrap().unwrap();
        assert!(access.authorize("pair", &headers).is_err());
        assert!(access.authorize("terminal", &headers).is_err());
        headers.insert(
            "authorization",
            format!("Bearer {session}").parse().unwrap(),
        );
        assert!(access.authorize("pair", &headers).is_err());
        access.last -= Duration::from_secs(180);
        assert!(access.authorize("terminal", &headers).is_ok());
        assert!(access.authorize("disconnect", &headers).is_ok());
        assert!(access.authorize("ping", &headers).is_err());
    }
}
