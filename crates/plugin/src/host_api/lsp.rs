//! Host semantic LSP bridge (`lsp.read`). Exposes built-in language server
//! and local workspace symbol resolution without ever reentering plugins.
use super::{HostContext, encode, syntax::Permit};
use crate::api::host::{LspPoint, LspReadBridge};
use std::{
    cell::Cell,
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        mpsc::{RecvTimeoutError, sync_channel},
    },
    time::{Duration, Instant},
};

thread_local! {
    static IN_LSP_READ: Cell<bool> = const { Cell::new(false) };
}

struct ReentrancyGuard;

impl ReentrancyGuard {
    fn enter() -> Result<Self, String> {
        IN_LSP_READ.with(|active| {
            if active.get() {
                return Err("Reentrant lsp.read host call rejected".into());
            }
            active.set(true);
            Ok(Self)
        })
    }
}

impl Drop for ReentrancyGuard {
    fn drop(&mut self) {
        IN_LSP_READ.with(|active| active.set(false));
    }
}

pub(super) fn is_active() -> bool {
    IN_LSP_READ.with(Cell::get)
}

fn validate_workspace_rel_path(workspace: &Path, raw: &str) -> Result<String, String> {
    if raw.is_empty()
        || raw.len() > 1024
        || raw.starts_with('/')
        || raw.contains(['\\', ':', '\0'])
        || raw.chars().any(char::is_control)
    {
        return Err("LSP path must be a normalized workspace-relative path".into());
    }
    let rel = Path::new(raw);
    if !rel.is_relative() {
        return Err("LSP path must be relative to workspace".into());
    }
    let canonical_root = workspace
        .canonicalize()
        .map_err(|e| format!("Invalid workspace root: {e}"))?;
    let mut current = workspace.to_path_buf();
    for component in rel.components() {
        let Component::Normal(segment) = component else {
            return Err("LSP path cannot traverse outside workspace".into());
        };
        let text = segment.to_string_lossy();
        if text == ".git" || matches!(text.as_ref(), "credentials" | "id_rsa" | "id_ed25519") {
            return Err("LSP path targets a restricted segment".into());
        }
        current.push(segment);
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err("LSP path cannot follow symbolic links".into());
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("Cannot inspect workspace path: {err}")),
        }
    }
    if current.exists() {
        let canonical = current
            .canonicalize()
            .map_err(|e| format!("Cannot resolve workspace path: {e}"))?;
        if !canonical.starts_with(&canonical_root) {
            return Err("LSP path escapes active workspace root".into());
        }
    } else if let Some(parent) = current.parent()
        && parent.exists()
    {
        let canonical = parent
            .canonicalize()
            .map_err(|e| format!("Cannot resolve workspace directory: {e}"))?;
        if !canonical.starts_with(&canonical_root) {
            return Err("LSP directory escapes active workspace root".into());
        }
    }
    Ok(raw.to_owned())
}

impl HostContext {
    fn execute_lsp<T: serde::Serialize + Send + 'static>(
        &self,
        rel_path: String,
        deadline: Instant,
        op: impl FnOnce(Arc<dyn LspReadBridge>, String, PathBuf, String) -> Result<T, String>
        + Send
        + 'static,
    ) -> Result<String, String> {
        if is_active() {
            return Err("Reentrant lsp.read host call rejected".into());
        }
        let workspace = self.authorized(Some("lsp.read"), deadline, |registry| {
            registry
                .workspace
                .as_deref()
                .map(PathBuf::from)
                .ok_or_else(|| "No active workspace".to_owned())
        })?;
        let rel = validate_workspace_rel_path(&workspace, &rel_path)?;
        let bridge = super::lsp_read_bridge(&self.current)
            .ok_or_else(|| "LSP semantic bridge unavailable".to_owned())?;
        let plugin_id = self.meta.plugin_id.clone();
        let permit = Permit::acquire()?;
        let (tx, rx) = sync_channel(1);
        std::thread::Builder::new()
            .name("plugin-lsp-read".into())
            .spawn(move || {
                let _permit = permit;
                if Instant::now() >= deadline {
                    return;
                }
                let result = match ReentrancyGuard::enter() {
                    Ok(_guard) => op(bridge, plugin_id, workspace, rel).and_then(|v| encode(&v)),
                    Err(err) => Err(err),
                };
                let _ = tx.send(result);
            })
            .map_err(|e| format!("Cannot start lsp.read worker: {e}"))?;

        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .ok_or("LSP semantic query timed out")?;
            match rx.recv_timeout(remaining.min(Duration::from_millis(25))) {
                Ok(result) => {
                    self.authorized(Some("lsp.read"), deadline, |_| Ok(()))?;
                    return result;
                }
                Err(RecvTimeoutError::Disconnected) => return Err("LSP worker stopped".into()),
                Err(RecvTimeoutError::Timeout) => {
                    self.authorized(Some("lsp.read"), deadline, |_| Ok(()))?;
                }
            }
        }
    }

    pub(super) fn lsp_definition(
        &self,
        path: String,
        line: u32,
        character: u32,
        deadline: Instant,
    ) -> Result<String, String> {
        let pos = LspPoint { line, character };
        self.execute_lsp(path, deadline, move |bridge, plugin, root, rel| {
            bridge.definition(&plugin, &root, &rel, pos)
        })
    }

    pub(super) fn lsp_references(
        &self,
        path: String,
        line: u32,
        character: u32,
        include_declaration: bool,
        deadline: Instant,
    ) -> Result<String, String> {
        let pos = LspPoint { line, character };
        self.execute_lsp(path, deadline, move |bridge, plugin, root, rel| {
            bridge.references(&plugin, &root, &rel, pos, include_declaration)
        })
    }

    pub(super) fn lsp_hover(
        &self,
        path: String,
        line: u32,
        character: u32,
        deadline: Instant,
    ) -> Result<String, String> {
        let pos = LspPoint { line, character };
        self.execute_lsp(path, deadline, move |bridge, plugin, root, rel| {
            bridge.hover(&plugin, &root, &rel, pos)
        })
    }

    pub(super) fn lsp_document_symbols(
        &self,
        path: String,
        deadline: Instant,
    ) -> Result<String, String> {
        self.execute_lsp(path, deadline, move |bridge, plugin, root, rel| {
            bridge.document_symbols(&plugin, &root, &rel)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Registry,
        api::{
            Catalog, PluginInfo,
            host::{
                Context, HostCall, LspHoverResult, LspPoint, LspSpan, LspSymbolEntry,
                LspTargetLocation,
            },
        },
    };
    use std::sync::{Arc, Mutex, RwLock};

    struct StubBridge {
        seen_paths: Mutex<Vec<String>>,
    }

    impl LspReadBridge for StubBridge {
        fn definition(
            &self,
            _plugin_id: &str,
            _workspace: &Path,
            rel_path: &str,
            position: LspPoint,
        ) -> Result<Vec<LspTargetLocation>, String> {
            self.seen_paths.lock().unwrap().push(rel_path.to_owned());
            Ok(vec![LspTargetLocation {
                path: rel_path.to_owned(),
                range: LspSpan {
                    start: position,
                    end: LspPoint {
                        line: position.line,
                        character: position.character + 3,
                    },
                },
            }])
        }

        fn references(
            &self,
            _plugin_id: &str,
            _workspace: &Path,
            rel_path: &str,
            position: LspPoint,
            _include_declaration: bool,
        ) -> Result<Vec<LspTargetLocation>, String> {
            self.definition("demo", Path::new("."), rel_path, position)
        }

        fn hover(
            &self,
            _plugin_id: &str,
            _workspace: &Path,
            _rel_path: &str,
            _position: LspPoint,
        ) -> Result<Option<LspHoverResult>, String> {
            Ok(Some(LspHoverResult {
                contents: "number".into(),
                range: None,
            }))
        }

        fn document_symbols(
            &self,
            _plugin_id: &str,
            _workspace: &Path,
            _rel_path: &str,
        ) -> Result<Vec<LspSymbolEntry>, String> {
            Ok(vec![LspSymbolEntry {
                name: "Entry".into(),
                detail: None,
                kind: "struct".into(),
                range: LspSpan::default(),
                selection_range: LspSpan::default(),
                children: Vec::new(),
            }])
        }
    }

    fn make_host(registry: &Arc<RwLock<Arc<Registry>>>, plugin_id: &str) -> HostContext {
        HostContext {
            current: Arc::downgrade(registry),
            options: Default::default(),
            events: None,
            meta: Context {
                plugin_id: plugin_id.into(),
                generation: 1,
                workspace: true,
                kind: "diagnostics".into(),
                command: String::new(),
            },
            text: Some(Arc::from("let count = 1;")),
            documents: Vec::new(),
            syntax: None,
            incoming: false,
            calls: 0,
            traffic: 0,
            https_requests: 0,
            tasks: Arc::default(),
            contexts: Arc::default(),
            secrets: Arc::new(crate::secrets::MemorySecretVault::new()),
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            task_ids: Vec::new(),
            background: false,
            promoted: false,
        }
    }

    #[test]
    fn lsp_read_enforces_permission_workspace_bounds_and_non_reentrancy() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("app");
        let outside = dir.path().join("outside.ets");
        std::fs::create_dir_all(workspace.join("src")).unwrap();
        std::fs::write(workspace.join("src/Index.ets"), "let count = 1;").unwrap();
        std::fs::write(&outside, "secret").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, workspace.join("src/escape.ets")).unwrap();

        let catalog = Catalog {
            generation: 1,
            workspace_active: true,
            plugins: vec![
                PluginInfo {
                    id: "denied".into(),
                    enabled: true,
                    permissions: vec![],
                    ..Default::default()
                },
                PluginInfo {
                    id: "allowed".into(),
                    enabled: true,
                    permissions: vec!["lsp.read".into()],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let registry = Arc::new(RwLock::new(Arc::new(Registry {
            catalog: Arc::new(catalog),
            workspace: Some(workspace.clone().into_os_string()),
            ..Default::default()
        })));
        let bridge = Arc::new(StubBridge {
            seen_paths: Mutex::new(Vec::new()),
        });
        super::super::with_bridge_slot_mut(&registry, |slot| {
            slot.lsp_read = Some(bridge.clone());
            Ok(())
        })
        .unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut denied_ctx = make_host(&registry, "denied");
        assert!(
            denied_ctx
                .call(
                    HostCall::LspDefinition {
                        path: "src/Index.ets".into(),
                        line: 0,
                        character: 4,
                    },
                    64,
                    deadline,
                )
                .unwrap_err()
                .contains("lsp.read")
        );

        let mut allowed_ctx = make_host(&registry, "allowed");
        let mut bad_paths = vec![
            "../outside.ets",
            "/etc/passwd",
            ".git/config",
            "C:\\outside.ets",
            "src\\Index.ets",
        ];
        if cfg!(unix) {
            bad_paths.push("src/escape.ets");
        }
        for bad in bad_paths {
            assert!(
                allowed_ctx
                    .call(
                        HostCall::LspHover {
                            path: bad.into(),
                            line: 0,
                            character: 0,
                        },
                        32,
                        deadline,
                    )
                    .is_err(),
                "expected rejection for {bad}"
            );
        }

        let raw = allowed_ctx
            .call(
                HostCall::LspDefinition {
                    path: "src/Index.ets".into(),
                    line: 0,
                    character: 4,
                },
                32,
                deadline,
            )
            .unwrap();
        let locs: Vec<LspTargetLocation> = serde_json::from_str(&raw).unwrap();
        assert_eq!(locs[0].path, "src/Index.ets");

        let _active = ReentrancyGuard::enter().unwrap();
        assert!(
            allowed_ctx
                .call(
                    HostCall::LspDocumentSymbols {
                        path: "src/Index.ets".into(),
                    },
                    32,
                    deadline,
                )
                .unwrap_err()
                .contains("Reentrant")
        );
    }
}
