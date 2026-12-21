//! One lazily initialized process per server family and selected root.
//! Coalesce edits during initialize into one didOpen per live buffer.
use super::{
    Arc, HashMap, LanguageId, LspClient, Mutex, OpenDoc, Path, PathBuf, ToolchainSettings, jsonrpc,
};
use std::sync::Condvar;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::registry::Adapter;
use open_deveco_core::{CoreError, CoreResult, WatchedFileChange};

#[derive(Default)]
struct State {
    waiting: HashMap<PathBuf, (LanguageId, i64, String)>,
    saved: HashMap<PathBuf, (i64, String)>,
    watched: Vec<WatchedFileChange>,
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
                    for (path, (language, version, text)) in std::mem::take(&mut state.waiting) {
                        let replay = || -> CoreResult<()> {
                            if let Some((saved_version, saved)) = state.saved.get(&path) {
                                // Edits made after saving during initialize still
                                // belong to the dirty buffer, never the disk image.
                                if *saved_version < version {
                                    client.open_version(&path, language, *saved_version, saved)?;
                                    client.did_save(&path, saved)?;
                                    return client.change_from(&path, version, saved, &text);
                                }
                                client.open_version(&path, language, version, &text)?;
                                client.did_save(&path, saved)
                            } else {
                                client.open_version(&path, language, version, &text)
                            }
                        };
                        if let Err(err) = replay() {
                            log::warn!("LSP document replay failed: {err}");
                        }
                    }
                    if let Err(err) = client.did_change_watched_files(&state.watched) {
                        log::warn!("LSP file event replay failed: {err}");
                    }
                    state.client = Some(Arc::new(client));
                }
                Some(Err(err)) => log::warn!("LSP initialization failed: {err}"),
                None => {}
            }
            state.waiting.clear();
            state.saved.clear();
            state.watched.clear();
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

    pub(super) fn active(&self) -> Option<Arc<LspClient>> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .client
            .clone()
    }

    pub(super) fn save(&self, path: &Path, content: &str) -> CoreResult<()> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(client) = &state.client {
            return client.did_save(path, content);
        }
        if let Some(version) = state.waiting.get(path).map(|doc| doc.1) {
            state
                .saved
                .insert(path.to_owned(), (version, content.to_owned()));
        }
        Ok(())
    }

    pub(super) fn changed(&self, changes: Arc<[WatchedFileChange]>) -> CoreResult<()> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(client) = &state.client {
            return client.enqueue_changes(changes);
        }
        if !state.ready {
            if state.watched.len() + changes.len() > 16_384 {
                return Err(CoreError::ProcessFailed(
                    "LSP initialization file event queue full".into(),
                ));
            }
            state.watched.extend_from_slice(&changes);
        }
        Ok(())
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
        state.saved.remove(path);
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
        state.saved.clear();
        state.watched.clear();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_preserves_the_saved_snapshot_and_discards_closed_buffers() {
        let backend = Backend::default();
        let path = Path::new("/project/entry.ets");
        let doc = |version, content: &str| OpenDoc {
            language: LanguageId::ArkTs,
            version,
            content: content.to_owned(),
            plugin_symbols: None,
        };
        backend.send(path, &doc(3, "disk"), None);
        backend.save(path, "disk").unwrap();
        backend.send(path, &doc(4, "new draft"), Some("disk"));
        backend
            .changed(
                vec![WatchedFileChange {
                    path: path.into(),
                    kind: open_deveco_core::WatchedFileKind::Changed,
                }]
                .into(),
            )
            .unwrap();
        {
            let state = backend.state.lock().unwrap();
            assert_eq!(state.saved[path], (3, "disk".to_owned()));
            assert_eq!(state.waiting[path].2, "new draft");
            assert_eq!(state.watched.len(), 1);
        }
        backend.close(path);
        backend.save(path, "late completion").unwrap();
        {
            let state = backend.state.lock().unwrap();
            assert!(state.saved.is_empty());
            assert!(state.waiting.is_empty());
        }
        backend.stop();
        assert!(backend.state.lock().unwrap().watched.is_empty());
    }
}
