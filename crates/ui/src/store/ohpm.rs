use std::path::PathBuf;
use std::sync::mpsc;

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

pub fn cycle_ohpm_module() {
    state().update(|s| {
        if !s.ohpm_modules.is_empty() {
            s.ohpm_selected_module = (s.ohpm_selected_module + 1) % s.ohpm_modules.len();
        }
    });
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
    state().update(|s| s.ohpm_use_custom_host = !s.ohpm_use_custom_host);
}

pub fn ohpm_custom_host() -> String {
    state().with(|s| s.ohpm_custom_host.clone())
}

pub fn set_ohpm_custom_host(host: String) {
    state().update(|s| s.ohpm_custom_host = host);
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

pub fn ohpm_installed_version_for(pkg_name: &str) -> Option<String> {
    state().with(|s| {
        let active = s
            .ohpm_modules
            .get(s.ohpm_selected_module)
            .or_else(|| s.ohpm_modules.first())?;
        active
            .dependencies
            .iter()
            .find(|(name, _)| name == pkg_name)
            .map(|(_, ver)| ver.clone())
    })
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
    let page = if next_page { current_page.saturating_add(1) } else { 1 };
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
    *ohpm_search_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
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

pub(super) fn spawn_ohpm_install_job(pkg_name: String, package_dir: PathBuf, toolchain: ToolchainSettings) {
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

pub fn ohpm_install_or_update(pkg_name: String, latest_version: String) {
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
    let ver_spec = format!("^{}", latest_version.trim_start_matches('^'));
    match services
        .project
        .update_ohpm_dependency(&module.oh_package_path, &pkg_name, Some(&ver_spec))
    {
        Ok(pkg_dir) => {
            refresh_ohpm_modules();
            state().update(|s| {
                s.ohpm_busy = true;
                s.ohpm_notice = Some(
                    format!("{}{pkg_name}@{ver_spec}", nsh_core::t!("status.ohpm_installing"))
                        .into(),
                );
                s.status_message = StatusText::Custom(
                    format!("{}{pkg_name}", nsh_core::t!("status.ohpm_installing")).into(),
                );
            });
            spawn_ohpm_install_job(pkg_name, pkg_dir, toolchain);
        }
        Err(err) => {
            state().update(|s| s.ohpm_notice = Some(format!("{err}").into()));
        }
    }
}

pub fn ohpm_remove_dependency(pkg_name: String) {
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
    match services
        .project
        .update_ohpm_dependency(&module.oh_package_path, &pkg_name, None)
    {
        Ok(pkg_dir) => {
            refresh_ohpm_modules();
            state().update(|s| {
                s.ohpm_busy = true;
                s.ohpm_notice = Some(
                    format!("{}{pkg_name}", nsh_core::t!("status.ohpm_installing")).into(),
                );
            });
            spawn_ohpm_install_job(pkg_name, pkg_dir, toolchain);
        }
        Err(err) => {
            state().update(|s| s.ohpm_notice = Some(format!("{err}").into()));
        }
    }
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
            format!("{}{}", nsh_core::t!("status.ohpm_installing"), module.module_name).into(),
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
