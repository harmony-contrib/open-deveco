//! One lazily initialized process per workspace and server family.
//! Coalesce edits during initialize into one didOpen per live buffer.
use super::{
    Arc, HashMap, LanguageId, LspClient, Mutex, OpenDoc, Path, PathBuf, ToolchainSettings, jsonrpc,
};
use std::sync::Condvar;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::registry::Adapter;

#[derive(Default)]
struct State {
    waiting: HashMap<PathBuf, (LanguageId, i64, String)>,
    ready: bool,
    client: Option<Arc<LspClient>>,
}

#[derive(Default)]
pub(super) struct Backend {
    state: Mutex<State>,
    ready: Condvar,
    retired: Arc<AtomicBool>,
}

impl Backend {
    pub(super) fn start(
        route: Adapter,
        root: PathBuf,
        settings: ToolchainSettings,
        arkts: Option<(PathBuf, Option<PathBuf>)>,
        tool: Option<Arc<dyn open_deveco_core::LanguageToolchainService>>,
    ) -> Arc<Self> {
        let server = Arc::new(Self::default());
        let weak = Arc::downgrade(&server);
        let cancelled = server.retired.clone();
        std::thread::spawn(move || {
            let launch = match route {
                Adapter::Arkts => jsonrpc::start_arkts(&root, &settings, arkts, &cancelled),
                Adapter::Formatter => crate::oxk::start(&root, &settings, "format"),
                Adapter::Linter => crate::oxk::start(&root, &settings, "lint"),
                Adapter::Clangd | Adapter::Rust | Adapter::Cangjie => {
                    let report =
                        tool.map(|service| service.detect_toolchain(Some(&root), &settings));
                    jsonrpc::start_native(route, &root, &settings, report, &cancelled)
                }
            };
            let Some(server) = weak.upgrade() else {
                return;
            };
            let mut state = server.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.ready {
                return; // Workspace closed or changed during initialize.
            }
            match launch {
                Some(Ok(client)) => {
                    for (path, (language, version, text)) in state.waiting.drain() {
                        if let Err(err) = client.open_version(&path, language, version, &text) {
                            log::warn!("LSP didOpen failed: {err}");
                        }
                    }
                    state.client = Some(Arc::new(client));
                }
                Some(Err(err)) => log::warn!("LSP initialization failed: {err}"),
                None => {}
            }
            state.waiting.clear();
            state.ready = true;
            server.ready.notify_all();
        });
        server
    }

    pub(super) fn client(&self) -> Option<Arc<LspClient>> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (state, _) = self
            .ready
            .wait_timeout_while(guard, Duration::from_secs(6), |s| !s.ready)
            .unwrap_or_else(|e| e.into_inner());
        state.client.clone()
    }

    pub(super) fn send(&self, path: &Path, doc: &OpenDoc, previous: Option<&str>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.ready {
            state.waiting.insert(
                path.to_owned(),
                (doc.language, doc.version, doc.content.clone()),
            );
        } else if let Some(client) = &state.client {
            let result = match previous {
                Some(old) => client.change_from(path, doc.version, old, &doc.content),
                None => client.open_version(path, doc.language, doc.version, &doc.content),
            };
            if let Err(err) = result {
                log::warn!("LSP document sync failed: {err}");
            }
        }
    }

    pub(super) fn close(&self, path: &Path) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.waiting.remove(path);
        if let Some(client) = &state.client
            && let Err(err) = client.did_close(path)
        {
            log::warn!("LSP didClose failed: {err}");
        }
    }

    pub(super) fn stop(&self) {
        self.retired.store(true, Ordering::Release);
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.waiting.clear();
        state.ready = true;
        self.ready.notify_all();
        let previous = state.client.take();
        drop(state);
        if let Some(client) = previous {
            client.retire();
        }
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        self.retired.store(true, Ordering::Release);
    }
}
