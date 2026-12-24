use std::path::Path;
use std::sync::mpsc;

use open_deveco_core::{OhpmDepScope, OhpmOperation};

use crate::services::app_services;

use super::*;

pub(crate) mod ohpm_detail;
pub(crate) mod ohpm_tools;

/// The result page a selected package belongs to. Selection is only valid on
/// the page, query and registry that produced it, so a pagination, filter or
/// registry change cannot leave a stale row highlighted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OhpmResultSelection {
    pub(crate) name: String,
    pub(crate) query: String,
    pub(crate) source: Option<String>,
    pub(crate) page: u32,
}

fn selection_matches_page(s: &IdeState, selection: &OhpmResultSelection) -> bool {
    selection.query == s.ohpm_result_query
        && selection.source == s.ohpm_result_source
        && selection.page == s.ohpm_page
}

fn close_detail_if(name: Option<String>) {
    if let Some(name) = name {
        ohpm_detail::close_package(&name);
    }
}

/// Keep a selection only when the completed search still shows the same page
/// and package; empty results, a new query, registry or page drop it.
pub(crate) fn keep_selection_after_search(
    selection: Option<OhpmResultSelection>,
    query: &str,
    source: Option<&str>,
    page: u32,
    rows: &[OhpmRegistryPackage],
) -> Option<OhpmResultSelection> {
    selection.filter(|selection| {
        selection.query == query
            && selection.source.as_deref() == source
            && selection.page == page
            && rows.iter().any(|row| row.name == selection.name)
    })
}

pub(crate) fn ohpm_selected_result() -> Option<String> {
    state().with(|s| {
        let selection = s.ohpm_selected_result.as_ref()?;
        selection_matches_page(s, selection).then(|| selection.name.clone())
    })
}

fn assign_selection(s: &mut IdeState, package_name: &str) -> Option<String> {
    if s.ohpm_results
        .iter()
        .any(|package| package.name == package_name)
    {
        s.ohpm_selected_result = Some(OhpmResultSelection {
            name: package_name.to_owned(),
            query: s.ohpm_result_query.clone(),
            source: s.ohpm_result_source.clone(),
            page: s.ohpm_page,
        });
        None
    } else {
        s.ohpm_selected_result
            .take()
            .map(|selection| selection.name)
    }
}

#[cfg(test)]
pub(crate) fn ohpm_select_result(package_name: &str) {
    let mut dropped = None;
    state().update(|s| dropped = assign_selection(s, package_name));
    close_detail_if(dropped);
}

/// Highlight the package whose detail is opening without closing that detail
/// while it is being replaced.
pub(crate) fn ohpm_link_detail_selection(package_name: &str) {
    state().update(|s| {
        assign_selection(s, package_name);
    });
}

fn ohpm_tool() -> super::dock::Tool {
    super::dock::Tool::Ohpm
}

pub fn show_ohpm_window() -> bool {
    state().with(|s| s.dock.is_open(ohpm_tool()))
}

fn reveal_ohpm_tool() {
    state().update(|s| s.open_tool(ohpm_tool()));
    super::dock::set_active_tool(Some(ohpm_tool()));
}

/// Refresh module metadata once when the tool opens, never on a mode switch.
pub(crate) fn prepare_open() {
    if !show_ohpm_window() {
        refresh_ohpm_modules();
    }
}

/// Release transient package dialogs when the tool actually closes.
pub(crate) fn closed() {
    ohpm_detail::reset();
    ohpm_tools::reset();
    state().update(|s| s.ohpm_confirmation = None);
}

pub fn open_ohpm_window() {
    super::dock::ensure_tool(ohpm_tool());
}

pub fn toggle_ohpm_window() {
    if show_ohpm_window() {
        hide_ohpm_window();
    } else {
        open_ohpm_window();
    }
}

/// Move the OHPM Index window back into its dock slot without reloading data.
pub fn dock_ohpm_index() {
    ohpm_tool().set_mode(super::dock::Mode::Dock);
}

pub fn hide_ohpm_window() {
    if show_ohpm_window() {
        state().update(|s| s.hide_tool(ohpm_tool()));
        super::dock::clear_active_tool(ohpm_tool());
        closed();
    }
}

pub fn set_ohpm_window_open(open: bool) {
    if open {
        open_ohpm_window();
    } else {
        hide_ohpm_window();
    }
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
    let mut dropped = None;
    state().update(|s| {
        let changed = s.ohpm_search_query != query;
        s.ohpm_search_query = query;
        if changed && s.ohpm_search_query.trim() != s.ohpm_result_query {
            dropped = s
                .ohpm_selected_result
                .take()
                .map(|selection| selection.name);
        }
    });
    close_detail_if(dropped);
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
    let mut dropped = None;
    state().update(|s| {
        let previous = registry(s);
        s.ohpm_use_custom_host = !s.ohpm_use_custom_host;
        s.ohpm_confirmation = None;
        if registry(s) != previous {
            dropped = s
                .ohpm_selected_result
                .take()
                .map(|selection| selection.name);
        }
    });
    close_detail_if(dropped);
}

pub fn ohpm_custom_host() -> String {
    state().with(|s| s.ohpm_custom_host.clone())
}

pub fn set_ohpm_custom_host(host: String) {
    let trimmed = host.trim().to_owned();
    let _ = app_services()
        .project
        .save_ohpm_custom_host((!trimmed.is_empty()).then_some(trimmed.as_str()));
    let mut dropped = None;
    state().update(|s| {
        let previous = registry(s);
        s.ohpm_custom_host = host;
        s.ohpm_confirmation = None;
        if registry(s) != previous {
            dropped = s
                .ohpm_selected_result
                .take()
                .map(|selection| selection.name);
        }
    });
    close_detail_if(dropped);
}

pub fn ohpm_select_module(index: usize) {
    if ohpm_busy() {
        return;
    }
    let mut dropped = None;
    if state().with_untracked(|s| index < s.ohpm_modules.len() && s.ohpm_selected_module != index) {
        ohpm_tools::invalidate();
        state().update(|s| {
            s.ohpm_results.clear();
            s.ohpm_page = 1;
            s.ohpm_pages = 0;
            s.ohpm_total = 0;
            s.ohpm_result_query.clear();
            s.ohpm_resolved_source = None;
            s.ohpm_result_source = None;
            dropped = s
                .ohpm_selected_result
                .take()
                .map(|selection| selection.name);
        });
    }
    state().update(|s| {
        if index < s.ohpm_modules.len() {
            if index != s.ohpm_selected_module {
                s.ohpm_confirmation = None;
            }
            s.ohpm_selected_module = index;
        }
    });
    close_detail_if(dropped);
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

fn current_search(s: &IdeState) -> bool {
    !s.ohpm_busy
        && s.ohpm_search_query.trim() == s.ohpm_result_query
        && registry(s) == s.ohpm_result_source
}

fn adjacent_page(next: bool) -> Option<u32> {
    state().with(|s| {
        if !current_search(s) {
            return None;
        }
        if next && (s.ohpm_page as usize) < s.ohpm_pages {
            s.ohpm_page.checked_add(1)
        } else if !next && s.ohpm_page > 1 {
            Some(s.ohpm_page - 1)
        } else {
            None
        }
    })
}

pub(crate) fn ohpm_can_prev_page() -> bool {
    adjacent_page(false).is_some()
}

pub fn ohpm_prev_page() {
    if let Some(page) = adjacent_page(false) {
        request_search(page);
    }
}

pub fn ohpm_install_or_update_scoped(scope: OhpmDepScope, pkg_name: String, version_input: String) {
    install_package(scope, pkg_name, version_input, state().with(registry));
}
pub(crate) fn ohpm_install_result(scope: OhpmDepScope, pkg_name: String, version_input: String) {
    // A scope-specific registry overrides the general host. Do not enroll
    // a different host in the project when the result came from .ohpmrc.
    let host = state().with(|s| {
        s.ohpm_result_source.clone().filter(|requested| {
            s.ohpm_resolved_source.as_ref().is_none_or(|active| {
                active.trim_end_matches('/') == requested.trim_end_matches('/')
            })
        })
    });
    install_package(scope, pkg_name, version_input, host);
}
fn install_package(
    scope: OhpmDepScope,
    pkg_name: String,
    version_input: String,
    host: Option<String>,
) {
    let version = version_input.trim();
    let version = if version.starts_with(|c: char| c.is_ascii_digit()) {
        format!("^{version}")
    } else {
        version.to_owned()
    };
    install_from(
        OhpmOperation::Add {
            scope,
            name: pkg_name.trim().to_owned(),
            version,
        },
        host,
        false,
    );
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

/// Identity of the displayed page, independent of edits or a failed request.
pub(crate) fn ohpm_displayed_page() -> (Option<String>, String, u32) {
    state().with(|s| {
        (
            s.ohpm_result_source.clone(),
            s.ohpm_result_query.clone(),
            s.ohpm_page,
        )
    })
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
    adjacent_page(true).is_some()
}

pub fn ohpm_busy() -> bool {
    state().with(|s| s.ohpm_busy)
}

pub fn ohpm_notice() -> Option<SharedString> {
    state().with(|s| s.ohpm_notice.clone())
}

pub fn ohpm_search(next_page: bool) {
    if !next_page {
        request_search(1);
    } else if let Some(page) = adjacent_page(true) {
        request_search(page);
    }
}

// Keep the currently displayed page and registry intact until the new
// response arrives. Both directions replace one complete page of results.
fn request_search(page: u32) {
    if ohpm_busy() {
        return;
    }
    let services = app_services();
    let (root, query, host) = state().with(|s| {
        (
            s.project.root.clone(),
            s.ohpm_search_query.trim().to_owned(),
            registry(s),
        )
    });
    let dir = ohpm_active_module()
        .map(|m| m.package_dir)
        .unwrap_or_else(|| root.clone());
    let (tx, rx) = mpsc::channel();
    state().update(|s| {
        *s.inboxes.search.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
        s.ohpm_busy = true;
        s.ohpm_notice = Some(nsh_core::t!("status.ohpm_searching").into());
        s.status_message = StatusText::Key("status.ohpm_searching");
    });

    std::thread::spawn(move || {
        let result = services
            .project
            .search_ohpm_registry_in(&dir, host.as_deref(), &query, page)
            .map_err(|e| e.to_string());
        let _ = tx.send(OhpmSearchOutcome {
            root,
            query,
            source: host,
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

pub(super) fn proxy(s: &IdeState) -> Option<String> {
    [
        &s.preferences.developer_tools.ohpm.proxy,
        &s.preferences.http_proxy,
    ]
    .into_iter()
    .map(|p| p.trim())
    .find(|p| !p.is_empty())
    .map(str::to_owned)
}
pub(super) fn registry(s: &IdeState) -> Option<String> {
    let host = s.ohpm_custom_host.trim();
    (s.ohpm_use_custom_host && !host.is_empty()).then(|| host.to_owned())
}
/// Registry host configured for the current project, when a custom host is active.
pub(crate) fn ohpm_registry() -> Option<String> {
    state().with(registry)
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
    reveal_ohpm_tool();
}

fn package_operation(op: OhpmOperation) {
    let host = state().with(registry);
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
        state().update(|s| {
            s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_task_busy").into());
        });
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
    if let OhpmOperation::Add { .. } = &op
        && host.is_some()
    {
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
    let root = current_project_root();
    let proxy = state().with(self::proxy);
    let job = execution::Job::new(Activity::Packages);
    let cancel = job.token();
    let (tx, rx) = mpsc::channel();
    state().update(|s| {
        *s.inboxes.packages.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
        s.ohpm_confirmation = None;
        s.ohpm_busy = true;
        s.job = Some(job);
        let msg = format!("{}{}", nsh_core::t!("status.ohpm_installing"), pkg_name);
        s.ohpm_notice = Some(msg.clone().into());
        s.status_message = StatusText::Custom(msg.into());
    });
    let services = app_services();
    std::thread::spawn(move || {
        let report = (|| {
            cancel.check()?;
            if let Some((conflict, version)) = pin {
                services
                    .project
                    .pin_ohpm_version(&dir, &conflict, &version)?;
                cancel.check()?;
            }
            let result =
                services
                    .build
                    .run_ohpm_with_proxy(&dir, &op, host.as_deref(), proxy.as_deref());
            cancel.check()?;
            result
        })()
        .map_err(|e| e.to_string());
        let _ = tx.send(OhpmOpOutcome {
            root,
            pkg_name,
            manifest,
            report,
        });
    });
}

pub fn ohpm_open_detail_url(pkg_name: String, pkg_id: Option<String>) {
    let custom_host = state()
        .with(|s| s.ohpm_resolved_source.clone())
        .unwrap_or_default();
    let use_custom = custom_host.trim_end_matches('/') != "https://ohpm.openharmony.cn/ohpm";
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
pub(crate) fn seed_ohpm_window(busy: bool) {
    state().update(|s| {
        let dir = s.project.root.join("entry");
        let dependency = ("demo".to_owned(), "1.0.0".to_owned());
        // Duplicate scope must require review in the manifest, not a write.
        s.ohpm_modules = vec![OhpmModuleDeps {
            module_name: "entry".into(),
            oh_package_path: dir.join("oh-package.json5"),
            package_dir: dir,
            dependencies: vec![dependency.clone()],
            dev_dependencies: vec![dependency],
            ..Default::default()
        }];
        s.ohpm_auto_loaded_root = Some(s.project.root.clone());
        s.ohpm_busy = busy;
        s.ohpm_search_query = "demo".into();
        s.ohpm_result_query = "demo".into();
        s.ohpm_page = 2;
        s.ohpm_pages = 3;
        s.ohpm_total = 25;
        s.ohpm_results = vec![tests::package("demo")];
        s.ohpm_selected_result = None;
    });
}

#[cfg(test)]
pub(crate) fn seed_ohpm_results(page: u32) {
    state().update(|s| {
        s.ohpm_page = page;
        s.ohpm_pages = 2;
        s.ohpm_total = 19;
        s.ohpm_results = (1..=if page == 1 { 10 } else { 9 })
            .map(|i| tests::package(&format!("sample-{page}-{i}")))
            .collect();
        s.ohpm_selected_result = None;
    });
}

#[cfg(test)]
pub(crate) fn seed_ohpm_page(
    query: &str,
    source: Option<&str>,
    page: u32,
    pages: usize,
    packages: Vec<OhpmRegistryPackage>,
) {
    state().update(|s| {
        s.ohpm_search_query = query.to_owned();
        s.ohpm_result_query = query.to_owned();
        s.ohpm_result_source = source.map(ToOwned::to_owned);
        s.ohpm_resolved_source = source.map(ToOwned::to_owned);
        s.ohpm_page = page;
        s.ohpm_pages = pages;
        s.ohpm_total = packages.len();
        s.ohpm_results = packages;
        s.ohpm_selected_result = None;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::primary_button;
    use nsh_testing::Headless;

    pub(super) fn package(name: &str) -> OhpmRegistryPackage {
        OhpmRegistryPackage {
            id: None,
            name: name.into(),
            description: String::new(),
            org: None,
            author_name: String::new(),
            latest_version: "1.0.0".into(),
            license: "MIT".into(),
            keywords: vec![],
            likes: 0,
            popularity: 0,
        }
    }

    fn finish_search(query: &str, source: Option<&str>, result: Result<OhpmSearchResult, String>) {
        let (tx, rx) = mpsc::channel();
        state().update(|s| {
            s.ohpm_busy = true;
            *s.inboxes.search.lock().unwrap() = Some(rx);
        });
        tx.send(OhpmSearchOutcome {
            root: current_project_root(),
            query: query.to_owned(),
            source: source.map(ToOwned::to_owned),
            result,
        })
        .unwrap();
        poll_runtime_streams();
    }

    fn finish_page(result: Result<OhpmSearchResult, String>) {
        finish_search("demo", None, result);
    }

    fn search_page(page: u32, rows: Vec<OhpmRegistryPackage>) -> OhpmSearchResult {
        OhpmSearchResult {
            page,
            total: rows.len(),
            pages: 2,
            registry: None,
            rows,
        }
    }

    fn seed_selection_state() {
        state().update(|s| {
            s.ohpm_search_query = "demo".into();
            s.ohpm_result_query = "demo".into();
            s.ohpm_result_source = None;
            s.ohpm_resolved_source = None;
            s.ohpm_page = 1;
            s.ohpm_pages = 2;
            s.ohpm_total = 2;
            s.ohpm_results = vec![package("alpha"), package("beta")];
            s.ohpm_selected_result = Some(OhpmResultSelection {
                name: "alpha".into(),
                query: "demo".into(),
                source: None,
                page: 1,
            });
        });
    }

    #[test]
    fn selection_survives_only_the_same_page_with_the_same_package() {
        let rows = vec![package("alpha"), package("beta")];
        let selection = Some(OhpmResultSelection {
            name: "alpha".into(),
            query: "demo".into(),
            source: Some("https://registry.example.test/ohpm/".into()),
            page: 1,
        });
        assert_eq!(
            keep_selection_after_search(
                selection.clone(),
                "demo",
                Some("https://registry.example.test/ohpm/"),
                1,
                &rows,
            ),
            selection
        );
        for (query, source, page, rows) in [
            (
                "other",
                Some("https://registry.example.test/ohpm/"),
                1,
                rows.clone(),
            ),
            (
                "demo",
                Some("https://other.example.test/ohpm/"),
                1,
                rows.clone(),
            ),
            (
                "demo",
                Some("https://registry.example.test/ohpm/"),
                2,
                rows.clone(),
            ),
            (
                "demo",
                Some("https://registry.example.test/ohpm/"),
                1,
                vec![package("beta")],
            ),
            (
                "demo",
                Some("https://registry.example.test/ohpm/"),
                1,
                Vec::new(),
            ),
        ] {
            assert_eq!(
                keep_selection_after_search(selection.clone(), query, source, page, &rows),
                None
            );
        }
    }

    #[component]
    fn SelectionState() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        untracked(seed_selection_state);
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                format!("selected={:?}", ohpm_selected_result())
            }))
            .child(primary_button("Reset", seed_selection_state))
            .child(primary_button("Filter", || {
                set_ohpm_search_query("other".into())
            }))
            .child(primary_button("Refresh", || {
                finish_page(Ok(search_page(1, vec![package("alpha"), package("beta")])))
            }))
            .child(primary_button("Select beta", || ohpm_select_result("beta")))
            .child(primary_button("Select alpha", || {
                ohpm_select_result("alpha")
            }))
            .child(primary_button("Refresh missing", || {
                finish_page(Ok(search_page(1, vec![package("alpha")])))
            }))
            .child(primary_button("Page 2", || {
                finish_page(Ok(search_page(2, vec![package("alpha"), package("beta")])))
            }))
            .child(primary_button("Empty", || {
                finish_page(Ok(search_page(2, Vec::new())))
            }))
    }

    #[test]
    fn result_selection_tracks_filter_refresh_pagination_and_empty_results() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            SelectionState,
        >()))
        .unwrap();
        app.wait_for("selected=Some(\"alpha\")")?;

        // Editing the query clears the old row immediately.
        app.press("Filter")?;
        app.wait_for("selected=None")?;

        app.press("Reset")?;
        app.wait_for("selected=Some(\"alpha\")")?;
        // Refreshing the same query and page keeps the row while it exists.
        app.press("Refresh")?;
        app.wait_for("selected=Some(\"alpha\")")?;

        app.press("Select beta")?;
        app.wait_for("selected=Some(\"beta\")")?;
        // A refresh that no longer contains the selected package clears it.
        app.press("Refresh missing")?;
        app.wait_for("selected=None")?;

        app.press("Select alpha")?;
        app.wait_for("selected=Some(\"alpha\")")?;
        // Moving to another page clears the selection even if the name repeats.
        app.press("Page 2")?;
        app.wait_for("selected=None")?;

        app.press("Select beta")?;
        app.wait_for("selected=Some(\"beta\")")?;
        app.press("Empty")?;
        app.wait_for("selected=None")?;
        Ok(())
    }

    #[component]
    fn Pages() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        state().update(|s| {
            s.ohpm_search_query = "demo".into();
            s.ohpm_result_query = "demo".into();
            s.ohpm_page = 2;
            s.ohpm_pages = 3;
            s.ohpm_total = 25;
            s.ohpm_results = vec![package("second")];
            s.ohpm_selected_result = None;
        });
        view()
            .flex_col()
            .child(text(ohpm_page_summary))
            .child(text(|| ohpm_results()[0].name.clone()))
            .child(primary_button("Fail", || {
                assert_eq!(adjacent_page(false), Some(1));
                assert_eq!(adjacent_page(true), Some(3));
                let displayed = ohpm_displayed_page();
                finish_page(Err("unavailable".into()));
                assert_eq!(ohpm_displayed_page(), displayed);
            }))
            .child(primary_button("Back", || {
                let page = adjacent_page(false).unwrap();
                finish_page(Ok(OhpmSearchResult {
                    page,
                    total: 25,
                    pages: 3,
                    registry: None,
                    rows: vec![package("first")],
                }));
                assert!(!ohpm_can_prev_page());
                assert_eq!(adjacent_page(true), Some(2));
                set_ohpm_search_query("unsubmitted".into());
                assert_eq!(ohpm_displayed_page(), (None, "demo".into(), 1));
                assert!(!ohpm_can_next_page());
                assert!(!ohpm_can_prev_page());
            }))
    }

    #[test]
    fn previous_failure_keeps_the_page_and_retry_replaces_rows() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            Pages,
        >()))
        .unwrap();
        app.wait_for("25 · 2/3")?;
        app.press("Fail")?;
        app.wait_for("25 · 2/3")?;
        app.wait_for("second")?;
        app.press("Back")?;
        app.wait_for("25 · 1/3")?;
        app.wait_for("first")?;
        assert!(!app.screen().matches("second")?);
        Ok(())
    }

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
