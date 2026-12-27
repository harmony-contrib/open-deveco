//! `PluginLspProvider` implementation bridging Open-DevEco plugins and Zed extensions.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

use open_deveco_core::{
    CodeLabel, CodeLabelRange, CodeLabelSpan, PluginLspCommand, PluginLspCompletion,
    PluginLspCompletionKind, PluginLspInsertTextFormat, PluginLspInstallationStatus,
    PluginLspProvider, PluginLspServerSpec, PluginLspStatusListener, PluginLspSymbol,
    PluginLspSymbolKind, merge_json_values,
    plugin::{Catalog, Request, ZedLanguageServerManifest, host::PluginNotification},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    PluginHost, package,
    registry::Registry,
    tasks::TaskHub,
    zed_runtime::{
        self, ZedCallKind, ZedCodeLabel, ZedCodeLabelSpan, ZedCompletion, ZedCompletionKind,
        ZedCompletionLabelDetails, ZedHostCallbacks, ZedInsertTextFormat, ZedLsInstallationStatus,
        ZedLsStatusListener, ZedRange, ZedSymbol, ZedSymbolKind, ZedWorktreeSnapshot,
        sandbox::{resolve_command_binary, which_in_path},
    },
};

#[derive(Default, Deserialize)]
#[serde(default)]
struct NativeLspServerConfig {
    server_name: Option<String>,
    display_name: Option<String>,
    language: Option<String>,
    languages: Vec<String>,
    language_ids: BTreeMap<String, String>,
    code_action_kinds: Option<Vec<String>>,
}

pub(crate) type LspTaskCancels = Arc<Mutex<BTreeMap<(String, String), Arc<AtomicBool>>>>;

#[derive(Clone)]
pub(crate) struct LspStatusBridge {
    plugin_id: String,
    current: Arc<RwLock<Arc<Registry>>>,
    tasks: Arc<TaskHub>,
    listeners: Arc<Mutex<Vec<PluginLspStatusListener>>>,
    cancels: LspTaskCancels,
}

impl LspStatusBridge {
    pub(crate) fn emit(&self, server_name: &str, status: PluginLspInstallationStatus) {
        let generation = self
            .current
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .catalog
            .generation;
        let task_id = lsp_task_id(server_name);
        let key = (self.plugin_id.clone(), task_id.clone());

        match &status {
            PluginLspInstallationStatus::CheckingForUpdate => {
                let cancel = self.ensure_cancel(&key);
                let msg =
                    single_line_bounded(&format!("Checking {server_name} for updates..."), 256);
                let _ = self.tasks.report(
                    &self.plugin_id,
                    generation,
                    &task_id,
                    0.25,
                    &msg,
                    false,
                    cancel,
                );
            }
            PluginLspInstallationStatus::Downloading => {
                let cancel = self.ensure_cancel(&key);
                let msg = single_line_bounded(&format!("Downloading {server_name}..."), 256);
                let _ = self.tasks.report(
                    &self.plugin_id,
                    generation,
                    &task_id,
                    0.5,
                    &msg,
                    false,
                    cancel,
                );
            }
            PluginLspInstallationStatus::None => {
                self.finish_active_task(&key, &task_id);
            }
            PluginLspInstallationStatus::Failed(error) => {
                self.finish_active_task(&key, &task_id);
                let title = single_line_bounded(&format!("{server_name} failed"), 128);
                let body = error.chars().take(512).collect();
                let _ = self.tasks.notify(PluginNotification {
                    plugin_id: self.plugin_id.clone(),
                    generation,
                    group: "plugins".into(),
                    severity: "error".into(),
                    title,
                    body,
                    actions: Vec::new(),
                });
            }
        }

        let snapshot_listeners = self
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        for listener in snapshot_listeners {
            listener(&self.plugin_id, server_name, &status);
        }
    }

    fn ensure_cancel(&self, key: &(String, String)) -> Arc<AtomicBool> {
        let mut map = self.cancels.lock().unwrap_or_else(|e| e.into_inner());
        let cancel = map
            .entry(key.clone())
            .or_insert_with(|| Arc::new(AtomicBool::new(false)));
        cancel.store(false, Ordering::Release);
        cancel.clone()
    }

    fn finish_active_task(&self, key: &(String, String), task_id: &str) {
        let removed = self
            .cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
        if let Some(cancel) = removed {
            self.tasks
                .finish(&self.plugin_id, &[task_id.to_owned()], &cancel);
        }
    }

    fn clear_spinner_if_active(&self, server_name: &str) {
        let task_id = lsp_task_id(server_name);
        let key = (self.plugin_id.clone(), task_id.clone());
        self.finish_active_task(&key, &task_id);
    }
}

impl PluginHost {
    pub(crate) fn status_bridge(&self, plugin_id: &str) -> LspStatusBridge {
        LspStatusBridge {
            plugin_id: plugin_id.to_owned(),
            current: self.current.clone(),
            tasks: self.tasks.clone(),
            listeners: self.lsp_status_listeners.clone(),
            cancels: self.lsp_task_cancels.clone(),
        }
    }

    pub(crate) fn zed_callbacks_for(&self, plugin_id: &str) -> ZedHostCallbacks {
        let mut callbacks = self.zed_callbacks();
        let existing = callbacks.on_ls_status.clone();
        let bridge = self.status_bridge(plugin_id);
        let wrapped: ZedLsStatusListener = Arc::new(move |server_name, status| {
            if let Some(inner) = &existing {
                inner(server_name, status);
            }
            bridge.emit(server_name, convert_zed_status(status));
        });
        callbacks.on_ls_status = Some(wrapped);
        callbacks
    }

    fn is_zed_plugin(&self, snapshot: &Registry, plugin_id: &str) -> Result<bool, String> {
        if !snapshot
            .catalog
            .plugins
            .iter()
            .any(|p| p.id == plugin_id && p.enabled)
        {
            return Err(format!(
                "Plugin '{plugin_id}' is missing, disabled, or not approved in the current workspace"
            ));
        }
        let entry = snapshot
            .entries
            .get(plugin_id)
            .ok_or_else(|| format!("Unknown plugin '{plugin_id}'"))?;
        let pkg = entry.package.as_ref().map_err(Clone::clone)?;
        Ok(pkg.manifest.format == crate::api::PackageFormat::Zed)
    }

    fn native_lsp_extension_id(
        &self,
        catalog: &Catalog,
        plugin_id: &str,
        server_name: &str,
    ) -> Result<String, String> {
        catalog
            .extensions
            .iter()
            .filter(|ext| {
                ext.plugin_id == plugin_id && ext.point == "lsp.server" && ext.version == 1
            })
            .find_map(|ext| {
                let cfg: NativeLspServerConfig = serde_json::from_value(ext.config.clone()).ok()?;
                let name = cfg.server_name.as_deref().unwrap_or(&ext.id);
                (name == server_name).then(|| ext.id.clone())
            })
            .ok_or_else(|| {
                format!("Plugin '{plugin_id}' does not declare language server '{server_name}'")
            })
    }

    fn invoke_native_lsp(
        &self,
        plugin_id: &str,
        server_name: &str,
        action: &str,
        payload: Value,
        background: bool,
    ) -> Result<Option<Value>, String> {
        let snapshot = self.snapshot();
        let ext_id = self.native_lsp_extension_id(&snapshot.catalog, plugin_id, server_name)?;
        let req = Request {
            generation: snapshot.catalog.generation,
            kind: "extension".into(),
            command: ext_id,
            data: json!({
                "action": action,
                "server_name": server_name,
                "payload": payload,
            }),
            ..Default::default()
        };
        let reply = self.dispatch_from(req, None, background)?;
        Ok((!reply.data.is_null()).then_some(reply.data))
    }

    fn collect_zed_additional_json(
        &self,
        target_server_name: &str,
        worktree: &ZedWorktreeSnapshot,
        init_options: bool,
    ) -> Result<Option<Value>, String> {
        let snapshot = self.snapshot();
        let mut servers_by_plugin: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for ext in &snapshot.catalog.extensions {
            if ext.point != "zed.capabilities" {
                continue;
            }
            if !snapshot
                .catalog
                .plugins
                .iter()
                .any(|p| p.id == ext.plugin_id && p.enabled)
            {
                continue;
            }
            let ids = ext
                .config
                .get("language_servers")
                .and_then(|v| {
                    serde_json::from_value::<BTreeMap<String, ZedLanguageServerManifest>>(v.clone())
                        .ok()
                })
                .map(|map| map.into_keys().collect())
                .unwrap_or_default();
            servers_by_plugin.insert(ext.plugin_id.clone(), ids);
        }

        let mut merged: Option<Value> = None;
        for plugin in &snapshot.catalog.plugins {
            if !plugin.enabled {
                continue;
            }
            let Some(entry) = snapshot.entries.get(&plugin.id) else {
                continue;
            };
            let Ok(pkg) = entry.package.as_ref() else {
                continue;
            };
            if pkg.manifest.format != crate::api::PackageFormat::Zed {
                continue;
            }
            let Ok(instance) = self.zed_extension(&plugin.id) else {
                continue;
            };
            let export_name = if init_options {
                "language-server-additional-initialization-options"
            } else {
                "language-server-additional-workspace-configuration"
            };
            if instance.api_version() < zed_runtime::ZedApiVersion::V0_4_0
                || !instance.has_export(export_name)
            {
                continue;
            }
            let contrib_ids = servers_by_plugin
                .get(&plugin.id)
                .filter(|ids| !ids.is_empty())
                .cloned()
                .unwrap_or_else(|| vec![target_server_name.to_owned()]);
            for contrib_id in contrib_ids {
                let raw = if init_options {
                    instance.language_server_additional_initialization_options(
                        &contrib_id,
                        target_server_name,
                        worktree,
                        ZedCallKind::Interactive,
                    )?
                } else {
                    instance.language_server_additional_workspace_configuration(
                        &contrib_id,
                        target_server_name,
                        worktree,
                        ZedCallKind::Interactive,
                    )?
                };
                if let Some(json_str) = raw.filter(|s| !s.trim().is_empty()) {
                    let overlay: Value = serde_json::from_str(&json_str).map_err(|e| {
                        format!(
                            "Invalid additional JSON from plugin '{}' ({contrib_id}): {e}",
                            plugin.id
                        )
                    })?;
                    merge_option_json(&mut merged, overlay);
                }
            }
        }
        Ok(merged)
    }
}

impl PluginLspProvider for PluginHost {
    fn language_servers(&self, catalog: &Catalog) -> Vec<PluginLspServerSpec> {
        let mut out = Vec::new();
        for ext in &catalog.extensions {
            if !catalog
                .plugins
                .iter()
                .any(|p| p.id == ext.plugin_id && p.enabled)
            {
                continue;
            }
            if ext.point == "zed.capabilities" {
                let Some(servers_val) = ext.config.get("language_servers") else {
                    continue;
                };
                let Ok(servers) = serde_json::from_value::<
                    BTreeMap<String, ZedLanguageServerManifest>,
                >(servers_val.clone()) else {
                    continue;
                };
                for (server_name, manifest) in servers {
                    let mut languages: Vec<String> = manifest
                        .target_languages()
                        .into_iter()
                        .map(str::to_owned)
                        .collect();
                    if languages.is_empty()
                        && let Some(name) =
                            manifest.name.as_deref().filter(|s| !s.trim().is_empty())
                    {
                        languages.push(name.to_owned());
                    }
                    let display_name = manifest
                        .name
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| server_name.clone());
                    out.push(PluginLspServerSpec {
                        plugin_id: ext.plugin_id.clone(),
                        server_name,
                        display_name,
                        languages,
                        language_ids: manifest.language_ids,
                        code_action_kinds: manifest.code_action_kinds,
                    });
                }
            } else if ext.point == "lsp.server" && ext.version == 1 {
                let Ok(cfg) = serde_json::from_value::<NativeLspServerConfig>(ext.config.clone())
                else {
                    continue;
                };
                let server_name = cfg.server_name.unwrap_or_else(|| ext.id.clone());
                let display_name = cfg
                    .display_name
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| server_name.clone());
                let mut seen = BTreeSet::new();
                let mut languages = Vec::new();
                for lang in cfg
                    .language
                    .iter()
                    .chain(cfg.languages.iter())
                    .chain(cfg.language_ids.keys())
                {
                    if !lang.is_empty() && seen.insert(lang.as_str()) {
                        languages.push(lang.clone());
                    }
                }
                out.push(PluginLspServerSpec {
                    plugin_id: ext.plugin_id.clone(),
                    server_name,
                    display_name,
                    languages,
                    language_ids: cfg.language_ids,
                    code_action_kinds: cfg.code_action_kinds,
                });
            }
        }
        out
    }

    fn resolve_command(
        &self,
        plugin_id: &str,
        server_name: &str,
        workspace_root: &Path,
    ) -> Result<PluginLspCommand, String> {
        let snapshot = self.snapshot();
        if self.is_zed_plugin(&snapshot, plugin_id)? {
            let ext = self.zed_extension(plugin_id)?;
            let worktree = worktree_snapshot(workspace_root);
            let bridge = self.status_bridge(plugin_id);
            let cmd = match ext.language_server_command(
                server_name,
                &worktree,
                ZedCallKind::Background,
            ) {
                Ok(cmd) => {
                    bridge.clear_spinner_if_active(server_name);
                    cmd
                }
                Err(err) => {
                    bridge.clear_spinner_if_active(server_name);
                    return Err(err);
                }
            };
            let command = resolve_command_binary(ext.workdir(), &cmd.command)?;
            let env = cmd.env.into_iter().collect();
            return Ok(PluginLspCommand {
                command,
                args: cmd.args,
                env,
            });
        }

        let Some(data) = self.invoke_native_lsp(
            plugin_id,
            server_name,
            "resolve_command",
            json!({ "workspace_root": workspace_root }),
            true,
        )?
        else {
            return Err(format!(
                "Native plugin '{plugin_id}' returned no command for '{server_name}'"
            ));
        };
        let mut cmd: PluginLspCommand = serde_json::from_value(data)
            .map_err(|e| format!("Invalid command payload from plugin '{plugin_id}': {e}"))?;
        if Path::new(&cmd.command).is_absolute() {
            let meta = std::fs::metadata(&cmd.command)
                .map_err(|e| format!("LSP binary '{}' unavailable: {e}", cmd.command))?;
            if !meta.is_file() {
                return Err(format!("LSP binary '{}' is not a file", cmd.command));
            }
        } else if !cmd.command.contains(['/', '\\']) {
            cmd.command = which_in_path(&cmd.command).ok_or_else(|| {
                format!(
                    "LSP binary '{}' from plugin '{plugin_id}' not found in PATH",
                    cmd.command
                )
            })?;
        } else {
            return Err(format!(
                "Native plugin '{plugin_id}' must resolve an absolute binary path or executable name"
            ));
        }
        Ok(cmd)
    }

    fn initialization_options(
        &self,
        plugin_id: &str,
        server_name: &str,
        workspace_root: &Path,
    ) -> Result<Option<Value>, String> {
        let snapshot = self.snapshot();
        if self.is_zed_plugin(&snapshot, plugin_id)? {
            let ext = self.zed_extension(plugin_id)?;
            let worktree = worktree_snapshot(workspace_root);
            let mut merged: Option<Value> = None;
            if ext.has_export("language-server-initialization-options")
                && let Some(raw) = ext.language_server_initialization_options(
                    server_name,
                    &worktree,
                    ZedCallKind::Interactive,
                )?
                && !raw.trim().is_empty()
            {
                let base: Value = serde_json::from_str(&raw).map_err(|e| {
                    format!("Invalid initializationOptions JSON from plugin '{plugin_id}': {e}")
                })?;
                merge_option_json(&mut merged, base);
            }
            if let Some(additional) =
                self.collect_zed_additional_json(server_name, &worktree, true)?
            {
                merge_option_json(&mut merged, additional);
            }
            return Ok(merged);
        }

        self.invoke_native_lsp(
            plugin_id,
            server_name,
            "initialization_options",
            json!({ "workspace_root": workspace_root }),
            false,
        )
    }

    fn workspace_configuration(
        &self,
        plugin_id: &str,
        server_name: &str,
        workspace_root: &Path,
    ) -> Result<Option<Value>, String> {
        let snapshot = self.snapshot();
        if self.is_zed_plugin(&snapshot, plugin_id)? {
            let ext = self.zed_extension(plugin_id)?;
            let worktree = worktree_snapshot(workspace_root);
            let mut merged: Option<Value> = None;
            if ext.api_version() >= zed_runtime::ZedApiVersion::V0_0_6
                && ext.has_export("language-server-workspace-configuration")
                && let Some(raw) = ext.language_server_workspace_configuration(
                    server_name,
                    &worktree,
                    ZedCallKind::Interactive,
                )?
                && !raw.trim().is_empty()
            {
                let base: Value = serde_json::from_str(&raw).map_err(|e| {
                    format!("Invalid workspace/configuration JSON from plugin '{plugin_id}': {e}")
                })?;
                merge_option_json(&mut merged, base);
            }
            if let Some(additional) =
                self.collect_zed_additional_json(server_name, &worktree, false)?
            {
                merge_option_json(&mut merged, additional);
            }
            return Ok(merged);
        }

        self.invoke_native_lsp(
            plugin_id,
            server_name,
            "workspace_configuration",
            json!({ "workspace_root": workspace_root }),
            false,
        )
    }

    fn initialization_options_schema(
        &self,
        plugin_id: &str,
        server_name: &str,
        workspace_root: &Path,
    ) -> Result<Option<Value>, String> {
        let snapshot = self.snapshot();
        if self.is_zed_plugin(&snapshot, plugin_id)? {
            let ext = self.zed_extension(plugin_id)?;
            if ext.api_version() < zed_runtime::ZedApiVersion::V0_8_0
                || !ext.has_export("language-server-initialization-options-schema")
            {
                return Ok(None);
            }
            let worktree = worktree_snapshot(workspace_root);
            let Some(raw) = ext.language_server_initialization_options_schema(
                server_name,
                &worktree,
                ZedCallKind::Interactive,
            )?
            else {
                return Ok(None);
            };
            if raw.trim().is_empty() {
                return Ok(None);
            }
            return serde_json::from_str(&raw).map(Some).map_err(|e| {
                format!("Invalid initializationOptions schema JSON from plugin '{plugin_id}': {e}")
            });
        }

        self.invoke_native_lsp(
            plugin_id,
            server_name,
            "initialization_options_schema",
            json!({ "workspace_root": workspace_root }),
            false,
        )
    }

    fn workspace_configuration_schema(
        &self,
        plugin_id: &str,
        server_name: &str,
        workspace_root: &Path,
    ) -> Result<Option<Value>, String> {
        let snapshot = self.snapshot();
        if self.is_zed_plugin(&snapshot, plugin_id)? {
            let ext = self.zed_extension(plugin_id)?;
            if ext.api_version() < zed_runtime::ZedApiVersion::V0_8_0
                || !ext.has_export("language-server-workspace-configuration-schema")
            {
                return Ok(None);
            }
            let worktree = worktree_snapshot(workspace_root);
            let Some(raw) = ext.language_server_workspace_configuration_schema(
                server_name,
                &worktree,
                ZedCallKind::Interactive,
            )?
            else {
                return Ok(None);
            };
            if raw.trim().is_empty() {
                return Ok(None);
            }
            return serde_json::from_str(&raw).map(Some).map_err(|e| {
                format!(
                    "Invalid workspace/configuration schema JSON from plugin '{plugin_id}': {e}"
                )
            });
        }

        self.invoke_native_lsp(
            plugin_id,
            server_name,
            "workspace_configuration_schema",
            json!({ "workspace_root": workspace_root }),
            false,
        )
    }

    fn language_ids(&self, plugin_id: &str, server_name: &str) -> BTreeMap<String, String> {
        self.language_servers(&self.snapshot().catalog)
            .into_iter()
            .find(|s| s.plugin_id == plugin_id && s.server_name == server_name)
            .map(|s| s.language_ids)
            .unwrap_or_default()
    }

    fn code_action_kinds(&self, plugin_id: &str, server_name: &str) -> Option<Vec<String>> {
        self.language_servers(&self.snapshot().catalog)
            .into_iter()
            .find(|s| s.plugin_id == plugin_id && s.server_name == server_name)
            .and_then(|s| s.code_action_kinds)
    }

    fn labels_for_completions(
        &self,
        plugin_id: &str,
        server_name: &str,
        completions: &[PluginLspCompletion],
    ) -> Result<Vec<Option<CodeLabel>>, String> {
        if completions.is_empty() {
            return Ok(Vec::new());
        }
        let snapshot = self.snapshot();
        if self.is_zed_plugin(&snapshot, plugin_id)? {
            let ext = self.zed_extension(plugin_id)?;
            if ext.api_version() < zed_runtime::ZedApiVersion::V0_0_6
                || !ext.has_export("labels-for-completions")
            {
                return Ok(vec![None; completions.len()]);
            }
            let zed_items: Vec<ZedCompletion> = completions.iter().map(to_zed_completion).collect();
            let labels =
                ext.labels_for_completions(server_name, &zed_items, ZedCallKind::Interactive)?;
            return Ok(align_labels(
                labels.into_iter().map(|opt| opt.map(from_zed_code_label)),
                completions.len(),
            ));
        }

        let Some(data) = self.invoke_native_lsp(
            plugin_id,
            server_name,
            "labels_for_completions",
            json!({ "completions": completions }),
            false,
        )?
        else {
            return Ok(vec![None; completions.len()]);
        };
        let labels: Vec<Option<CodeLabel>> = serde_json::from_value(data).map_err(|e| {
            format!("Invalid completion labels payload from plugin '{plugin_id}': {e}")
        })?;
        Ok(align_labels(labels.into_iter(), completions.len()))
    }

    fn labels_for_symbols(
        &self,
        plugin_id: &str,
        server_name: &str,
        symbols: &[PluginLspSymbol],
    ) -> Result<Vec<Option<CodeLabel>>, String> {
        if symbols.is_empty() {
            return Ok(Vec::new());
        }
        let snapshot = self.snapshot();
        if self.is_zed_plugin(&snapshot, plugin_id)? {
            let ext = self.zed_extension(plugin_id)?;
            if ext.api_version() < zed_runtime::ZedApiVersion::V0_0_6
                || !ext.has_export("labels-for-symbols")
            {
                return Ok(vec![None; symbols.len()]);
            }
            let zed_items: Vec<ZedSymbol> = symbols.iter().map(to_zed_symbol).collect();
            let labels =
                ext.labels_for_symbols(server_name, &zed_items, ZedCallKind::Interactive)?;
            return Ok(align_labels(
                labels.into_iter().map(|opt| opt.map(from_zed_code_label)),
                symbols.len(),
            ));
        }

        let Some(data) = self.invoke_native_lsp(
            plugin_id,
            server_name,
            "labels_for_symbols",
            json!({ "symbols": symbols }),
            false,
        )?
        else {
            return Ok(vec![None; symbols.len()]);
        };
        let labels: Vec<Option<CodeLabel>> = serde_json::from_value(data)
            .map_err(|e| format!("Invalid symbol labels payload from plugin '{plugin_id}': {e}"))?;
        Ok(align_labels(labels.into_iter(), symbols.len()))
    }

    fn subscribe_status(&self, listener: PluginLspStatusListener) {
        self.lsp_status_listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(listener);
    }
}

fn worktree_snapshot(workspace_root: &Path) -> ZedWorktreeSnapshot {
    ZedWorktreeSnapshot::new(1, workspace_root)
}

fn merge_option_json(target: &mut Option<Value>, overlay: Value) {
    if overlay.is_null() {
        return;
    }
    match target {
        Some(base) => merge_json_values(base, overlay),
        None => *target = Some(overlay),
    }
}

fn align_labels(
    iter: impl Iterator<Item = Option<CodeLabel>>,
    expected: usize,
) -> Vec<Option<CodeLabel>> {
    let mut out: Vec<Option<CodeLabel>> = iter.take(expected).collect();
    if out.len() < expected {
        out.resize(expected, None);
    }
    out
}

fn lsp_task_id(server_name: &str) -> String {
    let mut out = String::from("lsp.");
    for b in server_name.bytes() {
        if out.len() >= 64 {
            break;
        }
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-') {
            out.push(b as char);
        } else {
            out.push('_');
        }
    }
    out
}

fn single_line_bounded(raw: &str, max_bytes: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.len() <= max_bytes {
        return trimmed.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].to_owned()
}

fn convert_zed_status(status: &ZedLsInstallationStatus) -> PluginLspInstallationStatus {
    match status {
        ZedLsInstallationStatus::None => PluginLspInstallationStatus::None,
        ZedLsInstallationStatus::Downloading => PluginLspInstallationStatus::Downloading,
        ZedLsInstallationStatus::CheckingForUpdate => {
            PluginLspInstallationStatus::CheckingForUpdate
        }
        ZedLsInstallationStatus::Failed(msg) => PluginLspInstallationStatus::Failed(msg.clone()),
    }
}

fn from_zed_range(range: ZedRange) -> CodeLabelRange {
    CodeLabelRange {
        start: range.start,
        end: range.end,
    }
}

fn from_zed_code_label(label: ZedCodeLabel) -> CodeLabel {
    CodeLabel {
        code: label.code,
        spans: label
            .spans
            .into_iter()
            .map(|span| match span {
                ZedCodeLabelSpan::CodeRange(r) => CodeLabelSpan::CodeRange(from_zed_range(r)),
                ZedCodeLabelSpan::Literal {
                    text,
                    highlight_name,
                } => CodeLabelSpan::Literal {
                    text,
                    highlight_name,
                },
            })
            .collect(),
        filter_range: from_zed_range(label.filter_range),
    }
}

fn to_zed_completion(item: &PluginLspCompletion) -> ZedCompletion {
    ZedCompletion {
        label: item.label.clone(),
        label_details: item
            .label_details
            .as_ref()
            .map(|details| ZedCompletionLabelDetails {
                detail: details.detail.clone(),
                description: details.description.clone(),
            }),
        detail: item.detail.clone(),
        kind: item.kind.map(to_zed_completion_kind),
        insert_text_format: item.insert_text_format.map(to_zed_insert_text_format),
    }
}

fn to_zed_completion_kind(kind: PluginLspCompletionKind) -> ZedCompletionKind {
    match kind {
        PluginLspCompletionKind::Text => ZedCompletionKind::Text,
        PluginLspCompletionKind::Method => ZedCompletionKind::Method,
        PluginLspCompletionKind::Function => ZedCompletionKind::Function,
        PluginLspCompletionKind::Constructor => ZedCompletionKind::Constructor,
        PluginLspCompletionKind::Field => ZedCompletionKind::Field,
        PluginLspCompletionKind::Variable => ZedCompletionKind::Variable,
        PluginLspCompletionKind::Class => ZedCompletionKind::Class,
        PluginLspCompletionKind::Interface => ZedCompletionKind::Interface,
        PluginLspCompletionKind::Module => ZedCompletionKind::Module,
        PluginLspCompletionKind::Property => ZedCompletionKind::Property,
        PluginLspCompletionKind::Unit => ZedCompletionKind::Unit,
        PluginLspCompletionKind::Value => ZedCompletionKind::Value,
        PluginLspCompletionKind::Enum => ZedCompletionKind::Enum,
        PluginLspCompletionKind::Keyword => ZedCompletionKind::Keyword,
        PluginLspCompletionKind::Snippet => ZedCompletionKind::Snippet,
        PluginLspCompletionKind::Color => ZedCompletionKind::Color,
        PluginLspCompletionKind::File => ZedCompletionKind::File,
        PluginLspCompletionKind::Reference => ZedCompletionKind::Reference,
        PluginLspCompletionKind::Folder => ZedCompletionKind::Folder,
        PluginLspCompletionKind::EnumMember => ZedCompletionKind::EnumMember,
        PluginLspCompletionKind::Constant => ZedCompletionKind::Constant,
        PluginLspCompletionKind::Struct => ZedCompletionKind::Struct,
        PluginLspCompletionKind::Event => ZedCompletionKind::Event,
        PluginLspCompletionKind::Operator => ZedCompletionKind::Operator,
        PluginLspCompletionKind::TypeParameter => ZedCompletionKind::TypeParameter,
        PluginLspCompletionKind::Other(v) => ZedCompletionKind::Other(v),
    }
}

fn to_zed_insert_text_format(fmt: PluginLspInsertTextFormat) -> ZedInsertTextFormat {
    match fmt {
        PluginLspInsertTextFormat::PlainText => ZedInsertTextFormat::PlainText,
        PluginLspInsertTextFormat::Snippet => ZedInsertTextFormat::Snippet,
        PluginLspInsertTextFormat::Other(v) => ZedInsertTextFormat::Other(v),
    }
}

fn to_zed_symbol(symbol: &PluginLspSymbol) -> ZedSymbol {
    ZedSymbol {
        kind: to_zed_symbol_kind(symbol.kind),
        name: symbol.name.clone(),
        container_name: symbol.container_name.clone(),
    }
}

fn to_zed_symbol_kind(kind: PluginLspSymbolKind) -> ZedSymbolKind {
    match kind {
        PluginLspSymbolKind::File => ZedSymbolKind::File,
        PluginLspSymbolKind::Module => ZedSymbolKind::Module,
        PluginLspSymbolKind::Namespace => ZedSymbolKind::Namespace,
        PluginLspSymbolKind::Package => ZedSymbolKind::Package,
        PluginLspSymbolKind::Class => ZedSymbolKind::Class,
        PluginLspSymbolKind::Method => ZedSymbolKind::Method,
        PluginLspSymbolKind::Property => ZedSymbolKind::Property,
        PluginLspSymbolKind::Field => ZedSymbolKind::Field,
        PluginLspSymbolKind::Constructor => ZedSymbolKind::Constructor,
        PluginLspSymbolKind::Enum => ZedSymbolKind::Enum,
        PluginLspSymbolKind::Interface => ZedSymbolKind::Interface,
        PluginLspSymbolKind::Function => ZedSymbolKind::Function,
        PluginLspSymbolKind::Variable => ZedSymbolKind::Variable,
        PluginLspSymbolKind::Constant => ZedSymbolKind::Constant,
        PluginLspSymbolKind::String => ZedSymbolKind::String,
        PluginLspSymbolKind::Number => ZedSymbolKind::Number,
        PluginLspSymbolKind::Boolean => ZedSymbolKind::Boolean,
        PluginLspSymbolKind::Array => ZedSymbolKind::Array,
        PluginLspSymbolKind::Object => ZedSymbolKind::Object,
        PluginLspSymbolKind::Key => ZedSymbolKind::Key,
        PluginLspSymbolKind::Null => ZedSymbolKind::Null,
        PluginLspSymbolKind::EnumMember => ZedSymbolKind::EnumMember,
        PluginLspSymbolKind::Struct => ZedSymbolKind::Struct,
        PluginLspSymbolKind::Event => ZedSymbolKind::Event,
        PluginLspSymbolKind::Operator => ZedSymbolKind::Operator,
        PluginLspSymbolKind::TypeParameter => ZedSymbolKind::TypeParameter,
        PluginLspSymbolKind::Other(v) => ZedSymbolKind::Other(v),
    }
}

// Keep unused imports clean across targets.
#[allow(dead_code)]
fn _assert_provider_object_safe(_p: &dyn PluginLspProvider) {}
#[allow(dead_code)]
fn _assert_package_valid_id(id: &str) -> bool {
    package::valid_id(id)
}
