use std::path::Path;
use std::sync::mpsc;

use open_deveco_core::{OhpmDepScope, OhpmOperation};

use crate::services::app_services;

use super::*;

pub fn show_ohpm_window() -> bool {
    state().with(|s| s.show_ohpm_window)
}

pub fn open_ohpm_window() {
    refresh_ohpm_modules();
    state().update(|s| s.show_ohpm_window = true);
}

pub fn toggle_ohpm_window() {
    let will_open = state().with(|s| !s.show_ohpm_window);
    if will_open {
        refresh_ohpm_modules();
    }
    state().update(|s| {
        s.show_ohpm_window = will_open;
        if !will_open {
            s.ohpm_confirmation = None;
        }
    });
}

pub fn set_ohpm_window_open(open: bool) {
    if open {
        refresh_ohpm_modules();
    }
    state().update(|s| {
        s.show_ohpm_window = open;
        if !open {
            s.ohpm_confirmation = None;
        }
    });
}

pub fn ohpm_modules() -> Vec<OhpmModuleDeps> {
    state().with(|s| s.ohpm_modules.clone())
}

pub fn ohpm_active_module() -> Option<OhpmModuleDeps> {
    state().with(|s| {
        s.ohpm_modules
            .get(s.ohpm_selected_module)
            .or_else(|| s.ohpm_modules.first())
            .cloned()
    })
}

pub fn refresh_ohpm_modules() {
    let services = app_services();
    let root = state().with(|s| s.project.root.clone());
    if let Ok(mods) = services.project.list_ohpm_modules(&root) {
        state().update(|s| {
            s.ohpm_modules = mods;
            if s.ohpm_selected_module >= s.ohpm_modules.len() {
                s.ohpm_selected_module = 0;
            }
        });
    }
}

pub fn ohpm_search_query() -> String {
    state().with(|s| s.ohpm_search_query.clone())
}

pub fn set_ohpm_search_query(query: String) {
    state().update(|s| s.ohpm_search_query = query);
}

pub fn ohpm_use_custom_host() -> bool {
    state().with(|s| s.ohpm_use_custom_host)
}

pub fn toggle_ohpm_custom_host() {
    let next_host = state().with(|s| {
        if !s.ohpm_use_custom_host {
            (!s.ohpm_custom_host.trim().is_empty()).then(|| s.ohpm_custom_host.clone())
        } else {
            None
        }
    });
    let _ = app_services()
        .project
        .save_ohpm_custom_host(next_host.as_deref());
    state().update(|s| {
        s.ohpm_use_custom_host = !s.ohpm_use_custom_host;
        s.ohpm_confirmation = None;
    });
}

pub fn ohpm_custom_host() -> String {
    state().with(|s| s.ohpm_custom_host.clone())
}

pub fn set_ohpm_custom_host(host: String) {
    let trimmed = host.trim().to_owned();
    let _ = app_services()
        .project
        .save_ohpm_custom_host((!trimmed.is_empty()).then_some(trimmed.as_str()));
    state().update(|s| {
        s.ohpm_custom_host = host;
        s.ohpm_confirmation = None;
    });
}

pub fn ohpm_select_module(index: usize) {
    state().update(|s| {
        if index < s.ohpm_modules.len() {
            if index != s.ohpm_selected_module {
                s.ohpm_confirmation = None;
            }
            s.ohpm_selected_module = index;
        }
    });
}

pub fn ohpm_ensure_initial_search() {
    let should_search = state().with(|s| {
        !s.ohpm_busy
            && s.ohpm_confirmation.is_none()
            && s.ohpm_results.is_empty()
            && s.ohpm_auto_loaded_root.as_ref() != Some(&s.project.root)
    });
    if should_search {
        state().update(|s| {
            s.ohpm_auto_loaded_root = Some(s.project.root.clone());
        });
        ohpm_search(false);
    }
}

pub fn ohpm_prev_page() {
    let (busy, page) = state().with(|s| (s.ohpm_busy, s.ohpm_page));
    if busy || page <= 1 {
        return;
    }
    state().update(|s| {
        s.ohpm_page = page.saturating_sub(2);
    });
    ohpm_search(true);
}

pub fn ohpm_install_or_update_scoped(scope: OhpmDepScope, pkg_name: String, version_input: String) {
    let version = version_input.trim();
    let version = if version.starts_with(|c: char| c.is_ascii_digit()) {
        format!("^{version}")
    } else {
        version.to_owned()
    };
    package_operation(OhpmOperation::Add {
        scope,
        name: pkg_name.trim().to_owned(),
        version,
    });
}

pub fn ohpm_remove_dependency_scoped(scope: OhpmDepScope, pkg_name: String) {
    // ohpm-core removes a package across all maps. Never remove another scope silently.
    if let Some(module) = ohpm_active_module() {
        let other_scope = [
            (OhpmDepScope::Dependencies, &module.dependencies),
            (OhpmDepScope::DevDependencies, &module.dev_dependencies),
            (
                OhpmDepScope::DynamicDependencies,
                &module.dynamic_dependencies,
            ),
        ]
        .iter()
        .any(|(k, deps)| *k != scope && deps.iter().any(|(name, _)| name == &pkg_name));
        if other_scope {
            state().update(|s| {
                s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_duplicate_scope").into())
            });
            return;
        }
    }
    package_operation(OhpmOperation::Remove { name: pkg_name });
}

pub(super) fn sync_open_file_from_disk(path: &Path) {
    let services = app_services();
    let Ok(disk_text) = services.project.read_project_file(path) else {
        return;
    };
    let Some(index) = super::editor::indexed_file(path) else {
        return;
    };
    state().update(|s| {
        if let Some(entry) = s.files.get_mut(index) {
            if entry.dirty {
                return;
            }
            entry.content = Some(disk_text.clone().into());
            entry.dirty = false;
            let _ = services
                .lsp
                .change_document(&entry.full_path, entry.language, &disk_text);
        }
    });
}

pub fn ohpm_results() -> Vec<OhpmRegistryPackage> {
    state().with(|s| s.ohpm_results.clone())
}

pub fn ohpm_page_summary() -> SharedString {
    state().with(|s| {
        if s.ohpm_results.is_empty() {
            SharedString::default()
        } else {
            format!("{} · {}/{}", s.ohpm_total, s.ohpm_page, s.ohpm_pages).into()
        }
    })
}

pub fn ohpm_can_next_page() -> bool {
    state().with(|s| !s.ohpm_busy && (s.ohpm_page as usize) < s.ohpm_pages)
}

pub fn ohpm_busy() -> bool {
    state().with(|s| s.ohpm_busy)
}

pub fn ohpm_notice() -> Option<SharedString> {
    state().with(|s| s.ohpm_notice.clone())
}

pub fn ohpm_search(next_page: bool) {
    let services = app_services();
    let (busy, query, use_custom, custom_host, current_page) = state().with(|s| {
        (
            s.ohpm_busy,
            s.ohpm_search_query.clone(),
            s.ohpm_use_custom_host,
            s.ohpm_custom_host.clone(),
            s.ohpm_page,
        )
    });
    if busy {
        return;
    }
    let page = if next_page {
        current_page.saturating_add(1)
    } else {
        1
    };
    let host = if use_custom && !custom_host.trim().is_empty() {
        Some(custom_host)
    } else {
        None
    };

    state().update(|s| {
        s.ohpm_busy = true;
        s.ohpm_notice = Some(nsh_core::t!("status.ohpm_searching").into());
        s.status_message = StatusText::Key("status.ohpm_searching");
    });

    let (tx, rx) = mpsc::channel();
    *ohpm_search_rx_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        let result = services
            .project
            .search_ohpm_registry(host.as_deref(), &query, page)
            .map_err(|e| e.to_string());
        let _ = tx.send(OhpmSearchOutcome {
            source: host,
            append: next_page,
            result,
        });
    });
}

pub fn ohpm_run_install_active() {
    package_operation(OhpmOperation::Install)
}

pub fn ohpm_update_active() {
    package_operation(OhpmOperation::Update)
}

pub(super) fn registry(s: &IdeState) -> Option<String> {
    let host = s.ohpm_custom_host.trim();
    (s.ohpm_use_custom_host && !host.is_empty()).then(|| host.to_owned())
}

#[derive(Clone)]
pub(super) struct Confirmation {
    root: PathBuf,
    manifest: PathBuf,
    op: OhpmOperation,
    source: String,
    host: Option<String>,
}

pub(crate) fn pending_registry() -> Option<String> {
    state().with(|s| s.ohpm_confirmation.as_ref().map(|p| p.source.clone()))
}

pub(crate) fn confirm_registry(add: bool) {
    crate::plugins::app_owner().run(|| resolve_registry(add))
}

fn resolve_registry(add: bool) {
    let Some(pending) = state().with(|s| s.ohpm_confirmation.clone()) else {
        return;
    };
    state().update(|s| s.ohpm_confirmation = None);
    if add
        && pending.root == current_project_root()
        && ohpm_active_module().is_some_and(|m| m.oh_package_path == pending.manifest)
    {
        install_from(pending.op, pending.host, true);
    }
}

pub(crate) fn add_partner(item: &open_deveco_core::kit::PartnerSdk) {
    // Closing the native partner window disposes its action owner. Resolve
    // the module and open OHPM on the originating project throughout.
    crate::plugins::app_owner().run(|| {
        kit::set_partners(false);
        add_partner_dependency(item);
    })
}

fn add_partner_dependency(item: &open_deveco_core::kit::PartnerSdk) {
    // Opening the window mounts the package search view. Resolve the
    // selected SDK first, so the initial search cannot occupy the same
    // package job or replace a repository confirmation or error.
    refresh_ohpm_modules();
    state().update(|s| s.ohpm_auto_loaded_root = Some(s.project.root.clone()));
    install_from(
        OhpmOperation::Add {
            scope: OhpmDepScope::Dependencies,
            name: item.package.clone(),
            version: item.version.clone(),
        },
        item.registry.clone(),
        false,
    );
    state().update(|s| s.show_ohpm_window = true);
}

fn package_operation(op: OhpmOperation) {
    let host = state().with(|s| match &op {
        OhpmOperation::Add { name, .. } if s.ohpm_results.iter().any(|r| r.name == *name) => {
            s.ohpm_result_source.clone()
        }
        _ => registry(s),
    });
    install_from(op, host, false)
}

fn install_from(op: OhpmOperation, host: Option<String>, confirm: bool) {
    run_package(op, host, confirm, None);
}

pub(crate) fn pin_ohpm_version(conflict: open_deveco_core::OhpmVersionConflict, version: String) {
    run_package(
        OhpmOperation::InstallAll,
        state().with(registry),
        false,
        Some((conflict, version)),
    )
}

fn run_package(
    op: OhpmOperation,
    host: Option<String>,
    confirm: bool,
    pin: Option<(open_deveco_core::OhpmVersionConflict, String)>,
) {
    if ohpm_busy() || build_busy() {
        return;
    }
    let (dir, manifest, label) = if let Some((conflict, _)) = &pin {
        let dir = current_project_root();
        (
            dir.clone(),
            dir.join("oh-package.json5"),
            conflict.name.clone(),
        )
    } else if let Some(m) = ohpm_active_module() {
        (m.package_dir, m.oh_package_path, m.module_name)
    } else {
        state().update(|s| s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_no_modules").into()));
        return;
    };
    if has_dirty_path(|path| {
        path == manifest
            || (pin.is_some()
                && path.starts_with(&dir)
                && path
                    .file_name()
                    .is_some_and(|n| n == "oh-package.json5" || n == "oh-package-lock.json5"))
    }) {
        state().update(|s| s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_dirty").into()));
        return;
    }
    let pkg_name = match &op {
        OhpmOperation::Add { name, .. } | OhpmOperation::Remove { name } => name.clone(),
        _ => label,
    };
    if pkg_name.is_empty() {
        return;
    }
    if let OhpmOperation::Add { .. } = &op {
        let root = current_project_root();
        let source = host
            .as_deref()
            .unwrap_or("https://ohpm.openharmony.cn/ohpm/")
            .to_owned();
        let rc = root.join(".ohpmrc");
        if state().with(|s| s.files.iter().any(|f| f.full_path == rc && f.dirty)) {
            state().update(|s| s.ohpm_notice = Some(nsh_core::t!("kit.dirty").into()));
            return;
        }
        match app_services()
            .project
            .ohpm_repository(&root, &source, confirm)
        {
            Ok(false) => {
                state().update(|s| {
                    s.ohpm_confirmation = Some(Confirmation {
                        root,
                        manifest,
                        op,
                        source,
                        host,
                    })
                });
                return;
            }
            Err(e) => {
                state().update(|s| s.ohpm_notice = Some(e.to_string().into()));
                return;
            }
            Ok(true) => {
                if confirm {
                    sync_open_file_from_disk(&rc);
                }
            }
        }
    }
    state().update(|s| {
        s.ohpm_confirmation = None;
        s.ohpm_busy = true;
        s.job = Some(execution::Job::new(Activity::Packages));
        let msg = format!("{}{}", nsh_core::t!("status.ohpm_installing"), pkg_name);
        s.ohpm_notice = Some(msg.clone().into());
        s.status_message = StatusText::Custom(msg.into());
    });
    let services = app_services();
    let (tx, rx) = mpsc::channel();
    *ohpm_op_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        let report = pin
            .map_or(Ok(()), |(conflict, version)| {
                services.project.pin_ohpm_version(&dir, &conflict, &version)
            })
            .and_then(|()| services.build.run_ohpm_rs(&dir, &op, host.as_deref()))
            .map_err(|e| e.to_string());
        let _ = tx.send(OhpmOpOutcome {
            pkg_name,
            manifest,
            report,
        });
    });
}

pub fn ohpm_open_detail_url(pkg_name: String, pkg_id: Option<String>) {
    let (use_custom, custom_host) =
        state().with(|s| (s.ohpm_use_custom_host, s.ohpm_custom_host.clone()));
    let encoded: String = pkg_name
        .as_bytes()
        .iter()
        .map(|b| {
            let ch = *b as char;
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
                ch.to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    let url = if use_custom && !custom_host.trim().is_empty() {
        let base = custom_host.trim().trim_end_matches('/');
        match pkg_id {
            Some(id) => format!("{base}/#/cn/detail/{encoded}?id={id}"),
            None => format!("{base}/#/cn/detail/{encoded}"),
        }
    } else {
        format!("https://ohpm.openharmony.cn/#/cn/detail/{encoded}")
    };
    drop(nsh_core::element::open_url(url));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::primary_button;
    use nsh_testing::Headless;

    #[component]
    fn RegistryPrompt() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        state().update(|s| {
            s.ohpm_confirmation = Some(Confirmation {
                root: "previous-project".into(),
                manifest: "previous-project/oh-package.json5".into(),
                op: OhpmOperation::Add {
                    scope: OhpmDepScope::Dependencies,
                    name: "demo".into(),
                    version: "1.0.0".into(),
                },
                source: "https://packages.example.org/ohpm".into(),
                host: Some("https://packages.example.org/ohpm".into()),
            })
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                pending_registry().unwrap_or_else(|| format!("Closed / busy {}", ohpm_busy()))
            }))
            .child(primary_button("Cancel", || confirm_registry(false)))
            .child(primary_button("Approve", || confirm_registry(true)))
    }

    #[test]
    fn cancel_or_stale_project_does_not_start_an_install() -> Result<(), String> {
        for action in ["Cancel", "Approve"] {
            let mut ui =
                Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                    RegistryPrompt,
                >()))
                .unwrap();
            ui.wait_for("text:https://packages.example.org/ohpm")?;
            ui.press(action)?;
            ui.wait_for("Closed / busy false")?;
        }
        Ok(())
    }
}
