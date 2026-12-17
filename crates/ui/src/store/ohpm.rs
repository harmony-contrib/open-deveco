use std::path::{Path, PathBuf};
use std::sync::mpsc;

use open_deveco_core::OhpmDepScope;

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
    state().update(|s| s.show_ohpm_window = will_open);
}

pub fn set_ohpm_window_open(open: bool) {
    if open {
        refresh_ohpm_modules();
    }
    state().update(|s| s.show_ohpm_window = open);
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
    state().update(|s| s.ohpm_use_custom_host = !s.ohpm_use_custom_host);
}

pub fn ohpm_custom_host() -> String {
    state().with(|s| s.ohpm_custom_host.clone())
}

pub fn set_ohpm_custom_host(host: String) {
    let trimmed = host.trim().to_owned();
    let _ = app_services()
        .project
        .save_ohpm_custom_host((!trimmed.is_empty()).then_some(trimmed.as_str()));
    state().update(|s| s.ohpm_custom_host = host);
}

pub fn ohpm_select_module(index: usize) {
    state().update(|s| {
        if index < s.ohpm_modules.len() {
            s.ohpm_selected_module = index;
        }
    });
}

pub fn ohpm_ensure_initial_search() {
    let should_search = state().with(|s| {
        !s.ohpm_busy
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
    let services = app_services();
    let (busy, module_opt, toolchain) = state().with(|s| {
        let mod_opt = s
            .ohpm_modules
            .get(s.ohpm_selected_module)
            .or_else(|| s.ohpm_modules.first())
            .cloned();
        (s.ohpm_busy, mod_opt, s.toolchain.clone())
    });
    if busy {
        return;
    }
    let Some(module) = module_opt else {
        state().update(|s| {
            s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_no_modules").into());
        });
        return;
    };
    let pkg_trimmed = pkg_name.trim().to_owned();
    if pkg_trimmed.is_empty() {
        return;
    }
    let raw_ver = version_input.trim();
    let ver_spec = if raw_ver.is_empty() {
        "latest".to_owned()
    } else if raw_ver.starts_with('^')
        || raw_ver.starts_with('~')
        || raw_ver.starts_with('>')
        || raw_ver.starts_with('<')
        || raw_ver.starts_with('=')
    {
        raw_ver.to_owned()
    } else {
        format!("^{raw_ver}")
    };
    match services.project.update_ohpm_dependency_scoped(
        &module.oh_package_path,
        scope,
        &pkg_trimmed,
        Some(&ver_spec),
    ) {
        Ok(pkg_dir) => {
            sync_open_file_from_disk(&module.oh_package_path);
            refresh_ohpm_modules();
            state().update(|s| {
                s.ohpm_busy = true;
                s.ohpm_notice = Some(
                    format!(
                        "{}{pkg_trimmed}@{ver_spec} ({})",
                        nsh_core::t!("status.ohpm_installing"),
                        scope.short_label()
                    )
                    .into(),
                );
                s.status_message = StatusText::Custom(
                    format!("{}{pkg_trimmed}", nsh_core::t!("status.ohpm_installing")).into(),
                );
            });
            spawn_ohpm_install_job(pkg_trimmed, pkg_dir, toolchain);
        }
        Err(err) => {
            state().update(|s| s.ohpm_notice = Some(format!("{err}").into()));
        }
    }
}

pub fn ohpm_remove_dependency_scoped(scope: OhpmDepScope, pkg_name: String) {
    let services = app_services();
    let (busy, module_opt, toolchain) = state().with(|s| {
        let mod_opt = s
            .ohpm_modules
            .get(s.ohpm_selected_module)
            .or_else(|| s.ohpm_modules.first())
            .cloned();
        (s.ohpm_busy, mod_opt, s.toolchain.clone())
    });
    if busy {
        return;
    }
    let Some(module) = module_opt else {
        return;
    };
    match services.project.update_ohpm_dependency_scoped(
        &module.oh_package_path,
        scope,
        &pkg_name,
        None,
    ) {
        Ok(pkg_dir) => {
            sync_open_file_from_disk(&module.oh_package_path);
            refresh_ohpm_modules();
            state().update(|s| {
                s.ohpm_busy = true;
                s.ohpm_notice =
                    Some(format!("{}{pkg_name}", nsh_core::t!("status.ohpm_installing")).into());
            });
            spawn_ohpm_install_job(pkg_name, pkg_dir, toolchain);
        }
        Err(err) => {
            state().update(|s| s.ohpm_notice = Some(format!("{err}").into()));
        }
    }
}

fn sync_open_file_from_disk(path: &Path) {
    let services = app_services();
    let Ok(disk_text) = services.project.read_project_file(path) else {
        return;
    };
    let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    state().update(|s| {
        if let Some(entry) = s.files.iter_mut().find(|f| {
            f.full_path == path
                || f.full_path
                    .canonicalize()
                    .unwrap_or_else(|_| f.full_path.clone())
                    == canon
        }) {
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
            append: next_page,
            result,
        });
    });
}

pub(super) fn spawn_ohpm_install_job(
    pkg_name: String,
    package_dir: PathBuf,
    toolchain: ToolchainSettings,
) {
    let services = app_services();
    let (tx, rx) = mpsc::channel();
    *ohpm_op_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        let report = services
            .build
            .run_ohpm_install(&package_dir, &toolchain)
            .map_err(|e| e.to_string());
        let _ = tx.send(OhpmOpOutcome { pkg_name, report });
    });
}

pub fn ohpm_run_install_active() {
    let (busy, module_opt, toolchain) = state().with(|s| {
        let mod_opt = s
            .ohpm_modules
            .get(s.ohpm_selected_module)
            .or_else(|| s.ohpm_modules.first())
            .cloned();
        (s.ohpm_busy, mod_opt, s.toolchain.clone())
    });
    if busy {
        return;
    }
    let Some(module) = module_opt else {
        state().update(|s| {
            s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_no_modules").into());
        });
        return;
    };
    state().update(|s| {
        s.ohpm_busy = true;
        s.ohpm_notice = Some(
            format!(
                "{}{}",
                nsh_core::t!("status.ohpm_installing"),
                module.module_name
            )
            .into(),
        );
    });
    spawn_ohpm_install_job(module.module_name, module.package_dir, toolchain);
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
    let _ = nsh_core::element::open_url(url);
}
