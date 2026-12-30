use std::path::Path;
use std::sync::mpsc;

use open_deveco_core::{OhpmDepScope, OhpmOperation};

use crate::services::app_services;

use super::*;

pub(super) mod categories;
pub(crate) mod ohpm_detail;
pub(crate) mod ohpm_tools;

pub(crate) use self::categories::{CategoryCatalogState, CategoryKey};
use self::categories::{
    all_status, category_page, category_status, normalize_selection, select_all, toggle_category,
};

pub(crate) const DEFAULT_OHPM_REGISTRY: &str = "https://ohpm.openharmony.cn/ohpm/";
const OFFICIAL_DETAIL_ORIGIN: &str = "https://ohpm.openharmony.cn";

pub(crate) fn normalized_registry(source: &str) -> &str {
    source.trim().trim_end_matches('/')
}

pub(crate) fn is_default_registry(source: &str) -> bool {
    let base = normalized_registry(source);
    base.is_empty()
        || base.eq_ignore_ascii_case("https://ohpm.openharmony.cn/ohpm")
        || base.eq_ignore_ascii_case(OFFICIAL_DETAIL_ORIGIN)
}

pub(crate) fn same_registry(a: &str, b: &str) -> bool {
    normalized_registry(a) == normalized_registry(b)
}

pub(crate) fn compact_registry_label(source: &str) -> String {
    let base = if is_default_registry(source) {
        DEFAULT_OHPM_REGISTRY
    } else {
        source.trim()
    };
    base.strip_prefix("https://")
        .or_else(|| base.strip_prefix("http://"))
        .unwrap_or(base)
        .trim_end_matches('/')
        .to_owned()
}

/// Search result row paired with the registry origin that produced it so
/// switching or editing the active registry cannot mix old IDs into another
/// host's detail URL or metadata requests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OhpmResultEntry {
    pub(crate) package: OhpmRegistryPackage,
    pub(crate) requested_source: Option<String>,
    pub(crate) resolved_source: String,
}

impl OhpmResultEntry {
    pub(crate) fn new(
        package: OhpmRegistryPackage,
        requested_source: Option<String>,
        resolved_source: Option<String>,
    ) -> Self {
        let requested_source = requested_source
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty());
        let resolved_source = resolved_source
            .or_else(|| requested_source.clone())
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| DEFAULT_OHPM_REGISTRY.to_owned());
        Self {
            package,
            requested_source,
            resolved_source,
        }
    }
}

/// The result page a selected package belongs to. Selection is only valid on
/// the page, query, categories and registry that produced it, so a
/// pagination, filter or registry change cannot leave a stale row highlighted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OhpmResultSelection {
    pub(crate) name: String,
    pub(crate) query: String,
    pub(crate) source: Option<String>,
    pub(crate) categories: BTreeSet<String>,
    pub(crate) page: u32,
}

/// Identity of the displayed result page, including its active category filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OhpmResultPage {
    pub(crate) source: Option<String>,
    pub(crate) query: String,
    pub(crate) categories: BTreeSet<String>,
    pub(crate) page: u32,
}

#[derive(Clone, Default)]
struct OhpmSearchStatus {
    error: Option<SharedString>,
}

fn search_status() -> Signal<OhpmSearchStatus> {
    crate::projects::local::<OhpmSearchStatus>()
}

/// Last OHPM registry search error message while that error notice remains active.
pub fn ohpm_search_error() -> Option<SharedString> {
    let error = search_status().with(|status| status.error.clone())?;
    (ohpm_notice().as_ref() == Some(&error)).then_some(error)
}

pub(crate) fn reset_ohpm_search_error() {
    search_status().set(OhpmSearchStatus::default());
}

fn set_ohpm_search_error(error: Option<SharedString>) {
    search_status().set(OhpmSearchStatus { error });
}

fn selection_matches_page(s: &IdeState, selection: &OhpmResultSelection) -> bool {
    selection.query == s.ohpm_result_query
        && selection.source == s.ohpm_result_source
        && selection.categories == s.ohpm_result_categories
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
    categories: &BTreeSet<String>,
    page: u32,
    rows: &[OhpmRegistryPackage],
) -> Option<OhpmResultSelection> {
    selection.filter(|selection| {
        selection.query == query
            && selection.source.as_deref() == source
            && selection.categories == *categories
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
        .any(|entry| entry.package.name == package_name)
    {
        s.ohpm_selected_result = Some(OhpmResultSelection {
            name: package_name.to_owned(),
            query: s.ohpm_result_query.clone(),
            source: s.ohpm_result_source.clone(),
            categories: s.ohpm_result_categories.clone(),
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
    let had_search_error = ohpm_search_error().is_some();
    let busy = ohpm_busy();
    state().update(|s| {
        s.ohpm_confirmation = None;
        if !s.ohpm_busy {
            s.ohpm_notice = None;
            if had_search_error && s.ohpm_results.is_empty() {
                s.ohpm_auto_loaded_root = None;
            }
        }
    });
    if !busy {
        reset_ohpm_search_error();
    }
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

fn match_module_index(modules: &[OhpmModuleDeps], target_manifest: &Path) -> Option<usize> {
    modules
        .iter()
        .position(|m| m.oh_package_path == target_manifest)
}

fn resolve_partner_target(
    expected_root: &Path,
    current_root: &Path,
    target_manifest: &Path,
    refreshed: Result<Vec<OhpmModuleDeps>, String>,
) -> Result<(Vec<OhpmModuleDeps>, usize), String> {
    if expected_root != current_root {
        return Err("Active project changed before installing partner SDK".into());
    }
    let mods = refreshed?;
    let idx = match_module_index(&mods, target_manifest).ok_or_else(|| {
        "Selected module is no longer available; please select it again".to_owned()
    })?;
    Ok((mods, idx))
}

pub fn refresh_ohpm_modules() {
    let services = app_services();
    let (root, prev_manifest) = state().with(|s| {
        let prev = s
            .ohpm_modules
            .get(s.ohpm_selected_module)
            .map(|m| m.oh_package_path.clone());
        (s.project.root.clone(), prev)
    });
    if let Ok(mods) = services.project.list_ohpm_modules(&root) {
        state().update(|s| {
            if s.project.root != root {
                return;
            }
            s.ohpm_selected_module = prev_manifest
                .as_deref()
                .and_then(|manifest| match_module_index(&mods, manifest))
                .unwrap_or(0);
            s.ohpm_modules = mods;
        });
    }
}

fn current_category_key(s: &IdeState) -> CategoryKey {
    let dir = s
        .ohpm_modules
        .get(s.ohpm_selected_module)
        .map(|module| module.package_dir.clone())
        .unwrap_or_else(|| s.project.root.clone());
    CategoryKey {
        root: s.project.root.clone(),
        dir,
        source: registry(s),
    }
}

fn reset_category_state(s: &mut IdeState) {
    s.ohpm_category_state = CategoryCatalogState::default();
    s.ohpm_category_catalog = Default::default();
    s.ohpm_category_key = None;
    s.ohpm_selected_categories.clear();
    s.ohpm_result_categories.clear();
}

/// Clear per-project category metadata during a project switch.
pub(crate) fn reset_project_categories(s: &mut IdeState) {
    reset_category_state(s);
}

/// Load registry category metadata for the active project/module/registry.
/// Retry transient category fetch errors on subsequent opens or searches.
pub(crate) fn ohpm_ensure_categories() {
    let key = state().with(current_category_key);
    let needed = state().with(|s| {
        s.ohpm_category_key.as_ref() != Some(&key)
            || matches!(
                s.ohpm_category_state,
                CategoryCatalogState::Idle | CategoryCatalogState::Unavailable(Some(_))
            )
    });
    if needed {
        request_categories(key);
    }
}

pub(crate) fn ohpm_retry_categories() {
    let key = state().with(current_category_key);
    request_categories(key);
}

fn request_categories(key: CategoryKey) {
    let services = app_services();
    let (tx, rx) = mpsc::channel();
    state().update(|s| {
        let changed = s.ohpm_category_key.as_ref() != Some(&key);
        *s.inboxes
            .categories
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(rx);
        s.ohpm_category_key = Some(key.clone());
        s.ohpm_category_state = CategoryCatalogState::Loading;
        s.ohpm_category_catalog = Default::default();
        if changed {
            s.ohpm_selected_categories.clear();
            s.ohpm_result_categories.clear();
        }
    });
    std::thread::spawn(move || {
        let result = services
            .project
            .fetch_ohpm_categories(&key.dir, key.source.as_deref())
            .map_err(|error| error.to_string());
        let _ = tx.send(OhpmCategoryOutcome { key, result });
    });
}

/// UI view of the category metadata state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OhpmCategoryView {
    Loading,
    Unavailable(Option<String>),
    Ready(OhpmCategoryCatalog),
}

pub(crate) fn ohpm_categories_ready() -> bool {
    state().with(category_catalog_ready)
}

pub(crate) fn ohpm_categories_unavailable() -> bool {
    state().with(|s| {
        matches!(s.ohpm_category_state, CategoryCatalogState::Unavailable(_))
            || (matches!(s.ohpm_category_state, CategoryCatalogState::Ready)
                && (!s.ohpm_category_catalog.available
                    || s.ohpm_category_catalog.categories.is_empty()))
    })
}

pub(crate) fn ohpm_category_error() -> Option<String> {
    state().with(|s| match &s.ohpm_category_state {
        CategoryCatalogState::Unavailable(error) => error.clone(),
        _ => None,
    })
}

pub(crate) fn ohpm_category_view() -> OhpmCategoryView {
    state().with(|s| match &s.ohpm_category_state {
        CategoryCatalogState::Idle | CategoryCatalogState::Loading => OhpmCategoryView::Loading,
        CategoryCatalogState::Unavailable(error) => OhpmCategoryView::Unavailable(error.clone()),
        CategoryCatalogState::Ready
            if s.ohpm_category_catalog.available
                && !s.ohpm_category_catalog.categories.is_empty() =>
        {
            OhpmCategoryView::Ready(s.ohpm_category_catalog.clone())
        }
        CategoryCatalogState::Ready => OhpmCategoryView::Unavailable(None),
    })
}

#[cfg(test)]
pub(crate) fn ohpm_selected_categories() -> BTreeSet<String> {
    state().with(|s| s.ohpm_selected_categories.clone())
}

/// Stable category key used between the tree UI and selection state.
pub fn ohpm_category_key(parent: &str, name: &str) -> String {
    self::categories::category_key(parent, name)
}

pub(crate) fn ohpm_category_filter_active() -> bool {
    state().with(|s| !s.ohpm_selected_categories.is_empty())
}

pub(crate) fn ohpm_category_total_count() -> usize {
    state().with(|s| categories::key_count(&s.ohpm_category_catalog.categories))
}

pub(crate) fn ohpm_category_selected_count() -> usize {
    state().with(|s| s.ohpm_selected_categories.len())
}

pub(crate) fn ohpm_category_all_status() -> nsh_core::Checked {
    state().with(|s| {
        all_status(
            &s.ohpm_category_catalog.categories,
            &s.ohpm_selected_categories,
        )
    })
}

pub(crate) fn ohpm_category_status(key: &str) -> nsh_core::Checked {
    state().with(|s| {
        category_status(
            &s.ohpm_category_catalog.categories,
            &s.ohpm_selected_categories,
            key,
        )
    })
}

fn apply_category_selection(next: BTreeSet<String>) {
    if ohpm_busy() {
        return;
    }
    let mut dropped = None;
    let mut reload = false;
    let mut applied = false;
    state().update(|s| {
        if s.ohpm_selected_categories == next || !category_catalog_ready(s) {
            return;
        }
        s.ohpm_selected_categories = next.clone();
        dropped = s
            .ohpm_selected_result
            .take()
            .map(|selection| selection.name);
        if next.is_empty() {
            invalidate_pending_search(s);
            reload = true;
        } else {
            invalidate_pending_search(s);
            let query = s.ohpm_search_query.trim().to_owned();
            let source = registry(s);
            let result = category_page(&s.ohpm_category_catalog, &next, &query, 1);
            let lost = apply_ohpm_search_result(s, result, &query, source, next.clone());
            if lost.is_some() {
                dropped = lost;
            }
            applied = true;
        }
    });
    if applied {
        reset_ohpm_search_error();
    }
    close_detail_if(dropped);
    if reload {
        request_search(1);
    }
}

pub(crate) fn set_ohpm_category(key: String, on: bool) {
    if ohpm_busy() {
        return;
    }
    let next = state().with(|s| {
        if !category_catalog_ready(s) {
            return s.ohpm_selected_categories.clone();
        }
        toggle_category(
            &s.ohpm_category_catalog.categories,
            &s.ohpm_selected_categories,
            &key,
            on,
        )
    });
    apply_category_selection(next);
}

pub(crate) fn set_all_ohpm_categories(on: bool) {
    if ohpm_busy() {
        return;
    }
    let next = state().with(|s| {
        if !category_catalog_ready(s) {
            return s.ohpm_selected_categories.clone();
        }
        select_all(&s.ohpm_category_catalog.categories, on)
    });
    apply_category_selection(next);
}

pub(crate) fn clear_ohpm_categories() {
    apply_category_selection(BTreeSet::new());
}

pub(super) struct CategoryOutcomeEffect {
    pub(super) dropped_selection: Option<String>,
    pub(super) reload_page: bool,
}

fn apply_category_unavailable(
    s: &mut IdeState,
    previous_selected: &BTreeSet<String>,
    had_category_results: bool,
) -> CategoryOutcomeEffect {
    s.ohpm_selected_categories.clear();
    let mut effect = CategoryOutcomeEffect {
        dropped_selection: None,
        reload_page: false,
    };
    if !previous_selected.is_empty() || had_category_results {
        effect.dropped_selection = s
            .ohpm_selected_result
            .take()
            .map(|selection| selection.name);
        s.ohpm_result_categories.clear();
        effect.reload_page = true;
    }
    effect
}

/// Apply a category metadata response for the active origin. Stale selections
/// are dropped against the new tree; when a category page was displayed the
/// caller reloads page 1 with the cleaned selection.
pub(super) fn apply_category_catalog(
    s: &mut IdeState,
    key: &CategoryKey,
    result: Result<OhpmCategoryCatalog, String>,
) -> CategoryOutcomeEffect {
    if s.ohpm_category_key.as_ref() != Some(key) {
        return CategoryOutcomeEffect {
            dropped_selection: None,
            reload_page: false,
        };
    }
    let previous_selected = s.ohpm_selected_categories.clone();
    let had_category_results = !s.ohpm_result_categories.is_empty();
    match result {
        Ok(catalog) if catalog.available && !catalog.categories.is_empty() => {
            let mut selected = previous_selected.clone();
            let stale_or_expanded = normalize_selection(&catalog.categories, &mut selected)
                || selected != previous_selected;
            let changed = stale_or_expanded || had_category_results;
            s.ohpm_category_catalog = catalog;
            s.ohpm_category_state = CategoryCatalogState::Ready;
            s.ohpm_selected_categories = selected;
            let mut effect = CategoryOutcomeEffect {
                dropped_selection: None,
                reload_page: false,
            };
            if changed {
                effect.dropped_selection = s
                    .ohpm_selected_result
                    .take()
                    .map(|selection| selection.name);
            }
            if !s.ohpm_selected_categories.is_empty() {
                if changed {
                    effect.reload_page = true;
                }
            } else if had_category_results {
                s.ohpm_result_categories.clear();
                effect.reload_page = true;
            }
            effect
        }
        Ok(catalog) => {
            s.ohpm_category_catalog = catalog;
            s.ohpm_category_state = CategoryCatalogState::Unavailable(None);
            apply_category_unavailable(s, &previous_selected, had_category_results)
        }
        Err(error) => {
            s.ohpm_category_catalog = Default::default();
            s.ohpm_category_state = CategoryCatalogState::Unavailable(Some(error));
            apply_category_unavailable(s, &previous_selected, had_category_results)
        }
    }
}

pub fn ohpm_search_query() -> String {
    state().with(|s| s.ohpm_search_query.clone())
}

fn invalidate_pending_search(s: &mut IdeState) {
    s.ohpm_search_serial = s.ohpm_search_serial.wrapping_add(1);
    if s.job.is_none() && s.ohpm_busy {
        *s.inboxes.search.lock().unwrap_or_else(|e| e.into_inner()) = None;
        s.ohpm_busy = false;
        let searching: SharedString = nsh_core::t!("status.ohpm_searching").into();
        if s.ohpm_notice.as_ref() == Some(&searching) {
            s.ohpm_notice = None;
        }
        if matches!(s.status_message, StatusText::Key("status.ohpm_searching")) {
            s.status_message = StatusText::Key("status.ready");
        }
    }
}

pub fn set_ohpm_search_query(query: String) {
    let mut dropped = None;
    state().update(|s| {
        let trimmed_changed = s.ohpm_search_query.trim() != query.trim();
        let changed = s.ohpm_search_query != query;
        s.ohpm_search_query = query;
        if trimmed_changed {
            invalidate_pending_search(s);
        }
        if changed && s.ohpm_search_query.trim() != s.ohpm_result_query {
            dropped = s
                .ohpm_selected_result
                .take()
                .map(|selection| selection.name);
        }
    });
    close_detail_if(dropped);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingCustomHost {
    Toggle { enabled: bool, host: String },
    Host(String),
}

impl PendingCustomHost {
    fn persist_host(&self) -> Option<&str> {
        match self {
            Self::Toggle { enabled: false, .. } => None,
            Self::Toggle {
                enabled: true,
                host,
            }
            | Self::Host(host) => {
                let trimmed = host.trim();
                (!trimmed.is_empty()).then_some(trimmed)
            }
        }
    }
}

pub(super) fn load_persisted_custom_host(
    services: &open_deveco_core::AppServices,
) -> (bool, String) {
    let host = services
        .project
        .load_ohpm_custom_host()
        .ok()
        .flatten()
        .unwrap_or_default();
    let enabled = !host.trim().is_empty();
    (enabled, host)
}

pub fn ohpm_use_custom_host() -> bool {
    state().with(|s| s.ohpm_use_custom_host)
}

pub(super) fn on_registry_changed(s: &mut IdeState) -> Option<String> {
    invalidate_pending_search(s);
    let dropped = s
        .ohpm_selected_result
        .take()
        .map(|selection| selection.name);
    reset_category_state(s);
    dropped
}

pub(super) fn apply_saved_custom_host(
    s: &mut IdeState,
    enabled: bool,
    host: String,
    sync_draft: bool,
) -> Option<String> {
    let previous = registry(s);
    s.ohpm_use_custom_host = enabled;
    s.ohpm_custom_host = host;
    if sync_draft {
        s.ohpm_custom_host_draft = s.ohpm_custom_host.clone();
    }
    s.ohpm_custom_host_pending = None;
    s.ohpm_custom_host_error = None;
    s.ohpm_confirmation = None;
    if registry(s) != previous {
        on_registry_changed(s)
    } else {
        None
    }
}

fn commit_custom_host(pending: PendingCustomHost) -> bool {
    let save_result = app_services()
        .project
        .save_ohpm_custom_host(pending.persist_host());
    let mut dropped = None;
    let succeeded = match save_result {
        Ok(()) => {
            state().update(|s| {
                let (next_enabled, next_host) = match &pending {
                    PendingCustomHost::Toggle { enabled: false, .. } => {
                        (false, s.ohpm_custom_host.clone())
                    }
                    PendingCustomHost::Toggle {
                        enabled: true,
                        host,
                    } => (true, host.clone()),
                    PendingCustomHost::Host(host) => (s.ohpm_use_custom_host, host.clone()),
                };
                dropped = apply_saved_custom_host(s, next_enabled, next_host, true);
            });
            true
        }
        Err(err) => {
            let message: SharedString = err.to_string().into();
            log::warn!("Failed to save custom OHPM registry setting: {message}");
            state().update(|s| {
                if let PendingCustomHost::Host(host) = &pending {
                    s.ohpm_custom_host_draft = host.clone();
                }
                s.ohpm_custom_host_pending = Some(pending);
                s.ohpm_custom_host_error = Some(message);
            });
            false
        }
    };
    close_detail_if(dropped);
    succeeded
}

pub fn toggle_ohpm_custom_host() {
    let pending = state().with(|s| {
        let enabled = !s.ohpm_use_custom_host;
        let host = if !s.ohpm_custom_host_draft.is_empty() || s.ohpm_custom_host_pending.is_some() {
            s.ohpm_custom_host_draft.clone()
        } else {
            s.ohpm_custom_host.clone()
        };
        PendingCustomHost::Toggle { enabled, host }
    });
    let _ = commit_custom_host(pending);
}

pub fn ohpm_custom_host() -> String {
    state().with(|s| s.ohpm_custom_host.clone())
}

pub fn ohpm_custom_host_draft() -> String {
    state().with(|s| s.ohpm_custom_host_draft.clone())
}

pub(crate) fn ohpm_custom_host_pending() -> Option<PendingCustomHost> {
    state().with(|s| s.ohpm_custom_host_pending.clone())
}

pub fn ohpm_custom_host_error() -> Option<SharedString> {
    state().with(|s| s.ohpm_custom_host_error.clone())
}

pub fn set_ohpm_custom_host(host: String) {
    let _ = commit_custom_host(PendingCustomHost::Host(host));
}

pub fn submit_ohpm_custom_host(host: String) {
    if commit_custom_host(PendingCustomHost::Host(host)) {
        ohpm_search(false);
    }
}

pub fn retry_ohpm_custom_host() {
    let Some(pending) = state().with_untracked(|s| s.ohpm_custom_host_pending.clone()) else {
        return;
    };
    let _ = commit_custom_host(pending);
}

pub fn discard_ohpm_custom_host_changes() {
    state().update(|s| {
        s.ohpm_custom_host_draft = s.ohpm_custom_host.clone();
        s.ohpm_custom_host_pending = None;
        s.ohpm_custom_host_error = None;
    });
}

#[cfg(test)]
pub(crate) fn reload_ohpm_custom_host() {
    match app_services().project.load_ohpm_custom_host() {
        Ok(loaded) => {
            let host = loaded.unwrap_or_default();
            let enabled = !host.trim().is_empty();
            let mut dropped = None;
            state().update(|s| {
                dropped = apply_saved_custom_host(s, enabled, host, true);
            });
            close_detail_if(dropped);
        }
        Err(err) => {
            let message: SharedString = err.to_string().into();
            log::warn!("Failed to load custom OHPM registry setting: {message}");
            state().update(|s| {
                s.ohpm_custom_host_error = Some(message);
            });
        }
    }
}

pub fn ohpm_select_module(index: usize) {
    if ohpm_busy() {
        return;
    }
    let mut dropped = None;
    if state().with_untracked(|s| index < s.ohpm_modules.len() && s.ohpm_selected_module != index) {
        ohpm_tools::invalidate();
        state().update(|s| {
            invalidate_pending_search(s);
            s.ohpm_results.clear();
            s.ohpm_page = 1;
            s.ohpm_pages = 0;
            s.ohpm_total = 0;
            s.ohpm_result_query.clear();
            s.ohpm_resolved_source = None;
            s.ohpm_result_source = None;
            reset_category_state(s);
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
        && !s.ohpm_results.is_empty()
        && s.ohpm_search_query.trim() == s.ohpm_result_query
        && results_match_active_registry(s)
        && s.ohpm_selected_categories == s.ohpm_result_categories
}

pub(crate) fn ohpm_pagination_stale() -> bool {
    state().with(|s| !s.ohpm_busy && !s.ohpm_results.is_empty() && !current_search(s))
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

/// Active repository URL used for manual dependency additions and current searches.
pub(crate) fn ohpm_active_registry_source() -> String {
    state()
        .with(registry)
        .unwrap_or_else(|| DEFAULT_OHPM_REGISTRY.to_owned())
}

pub(crate) fn effective_result_source(
    requested_source: Option<&str>,
    resolved_source: Option<&str>,
) -> String {
    resolved_source
        .or(requested_source)
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .unwrap_or(DEFAULT_OHPM_REGISTRY)
        .to_owned()
}

fn resolve_result_install_source(
    requested_source: Option<String>,
    resolved_source: Option<String>,
) -> Option<String> {
    let resolved = resolved_source
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty());
    match requested_source
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty())
    {
        // A scope-specific .ohpmrc registry overrides the general host. Do not enroll
        // a different host in the project when the search resolved to another registry.
        Some(requested) => resolved
            .as_deref()
            .is_none_or(|active| same_registry(active, &requested))
            .then_some(requested),
        // Default-origin cards still show the official registry even after the active
        // registry changes; pass it explicitly unless .ohpmrc redirected that search.
        None => match resolved {
            Some(active) if !is_default_registry(&active) => None,
            _ => Some(DEFAULT_OHPM_REGISTRY.to_owned()),
        },
    }
}

/// Manually add or update a dependency using the user's currently selected
/// repository, never matching historical search results by package name.
pub fn ohpm_install_or_update_scoped(scope: OhpmDepScope, pkg_name: String, version_input: String) {
    install_package(
        scope,
        pkg_name,
        version_input,
        Some(ohpm_active_registry_source()),
    );
}
pub(crate) fn ohpm_install_result(
    scope: OhpmDepScope,
    pkg_name: String,
    version_input: String,
    requested_source: Option<String>,
    resolved_source: Option<String>,
) {
    let host = resolve_result_install_source(requested_source, resolved_source);
    install_package(scope, pkg_name, version_input, host);
}
fn find_other_scope<'a>(
    module: &'a OhpmModuleDeps,
    target_scope: OhpmDepScope,
    pkg_name: &str,
) -> Option<(OhpmDepScope, &'a str)> {
    [
        (OhpmDepScope::Dependencies, &module.dependencies),
        (OhpmDepScope::DevDependencies, &module.dev_dependencies),
        (
            OhpmDepScope::DynamicDependencies,
            &module.dynamic_dependencies,
        ),
    ]
    .into_iter()
    .filter(|(scope, _)| *scope != target_scope)
    .find_map(|(scope, deps)| {
        deps.iter()
            .find(|(name, _)| name == pkg_name)
            .map(|(_, version)| (scope, version.as_str()))
    })
}

fn install_package(
    scope: OhpmDepScope,
    pkg_name: String,
    version_input: String,
    host: Option<String>,
) {
    let name = pkg_name.trim().to_owned();
    if let Some(module) = ohpm_active_module()
        && let Some((existing_scope, existing_version)) = find_other_scope(&module, scope, &name)
    {
        state().update(|s| {
            s.ohpm_notice = Some(
                nsh_core::t!(
                    "panels.ohpm_scope_conflict",
                    package = name,
                    from = existing_scope.json_key(),
                    version = existing_version,
                    to = scope.json_key()
                )
                .into(),
            )
        });
        return;
    }
    let version = version_input.trim().to_owned();
    install_from(
        OhpmOperation::Add {
            scope,
            name,
            version,
        },
        host,
        false,
    );
}

pub fn ohpm_remove_dependency_scoped(scope: OhpmDepScope, pkg_name: String) {
    // ohpm-core removes a package across all maps. Never remove another scope silently.
    if let Some(module) = ohpm_active_module()
        && find_other_scope(&module, scope, &pkg_name).is_some()
    {
        state()
            .update(|s| s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_duplicate_scope").into()));
        return;
    }
    package_operation(OhpmOperation::Remove { name: pkg_name });
}

pub(super) fn same_package_path(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (
                open_deveco_core::path::canonicalize_clean(a),
                open_deveco_core::path::canonicalize_clean(b),
            ),
            (Ok(ca), Ok(cb)) if ca == cb
        )
}

fn path_starts_with_dir(path: &Path, dir: &Path) -> bool {
    path.starts_with(dir)
        || matches!(
            (
                open_deveco_core::path::canonicalize_clean(path),
                open_deveco_core::path::canonicalize_clean(dir),
            ),
            (Ok(cp), Ok(cd)) if cp.starts_with(&cd)
        )
}

fn is_ohpm_package_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| matches!(n, "oh-package.json5" | "oh-package-lock.json5"))
}

fn relative_slash_path(dir: &Path, target: &Path) -> Option<String> {
    let format_rel = |rel: &Path| -> Option<String> {
        let joined = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str())
            .collect::<Vec<_>>()
            .join("/");
        (!joined.is_empty()).then_some(joined)
    };
    if let Ok(rel) = target.strip_prefix(dir) {
        return format_rel(rel);
    }
    let cp = open_deveco_core::path::canonicalize_clean(target).ok()?;
    let cd = open_deveco_core::path::canonicalize_clean(dir).ok()?;
    format_rel(cp.strip_prefix(cd).ok()?)
}

fn blocking_dirty_ohpm_file(dir: &Path, manifest: &Path, project_scope: bool) -> Option<String> {
    let lockfile = dir.join("oh-package-lock.json5");
    if has_dirty_path(|path| same_package_path(path, manifest)) {
        return Some(
            manifest
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("oh-package.json5")
                .to_owned(),
        );
    }
    if has_dirty_path(|path| same_package_path(path, &lockfile)) {
        return Some("oh-package-lock.json5".to_owned());
    }
    if !project_scope {
        return None;
    }
    state().with_untracked(|s| {
        s.files
            .iter()
            .find(|file| {
                file.dirty
                    && path_starts_with_dir(&file.full_path, dir)
                    && is_ohpm_package_file(&file.full_path)
            })
            .map(|file| {
                relative_slash_path(dir, &file.full_path).unwrap_or_else(|| {
                    file.full_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("oh-package.json5")
                        .to_owned()
                })
            })
    })
}

pub(super) fn sync_open_package_files(dir: &Path, manifest: &Path, project_scope: bool) {
    let mut targets = vec![manifest.to_path_buf(), dir.join("oh-package-lock.json5")];
    if project_scope {
        let extra = state().with_untracked(|s| {
            s.files
                .iter()
                .filter(|file| {
                    !file.dirty
                        && path_starts_with_dir(&file.full_path, dir)
                        && is_ohpm_package_file(&file.full_path)
                })
                .map(|file| file.full_path.clone())
                .collect::<Vec<_>>()
        });
        targets.extend(extra);
    }
    let mut synced: Vec<PathBuf> = Vec::new();
    for path in targets {
        if !synced
            .iter()
            .any(|existing| same_package_path(existing, &path))
        {
            sync_open_file_from_disk(&path);
            synced.push(path);
        }
    }
}

pub(super) fn sync_open_file_from_disk(path: &Path) {
    let services = app_services();
    let Ok(disk_text) = services.project.read_project_file(path) else {
        return;
    };
    let Some(index) = super::editor::indexed_file(path) else {
        return;
    };
    let mut bp_sync = None;
    state().update(|s| {
        let prev = if let Some(entry) = s.files.get_mut(index) {
            if entry.dirty {
                return;
            }
            let prev = entry.content.clone();
            entry.content = Some(disk_text.clone().into());
            entry.dirty = false;
            let _ = services
                .lsp
                .change_document(&entry.full_path, entry.language, &disk_text);
            prev
        } else {
            None
        };
        bp_sync = prev.and_then(|old| {
            super::debug::migrate_breakpoints_on_edit(s, path, &old, &disk_text, false)
        });
    });
    super::debug::apply_breakpoint_edit_sync(bp_sync);
}

pub fn ohpm_results() -> Vec<OhpmRegistryPackage> {
    state().with(|s| {
        s.ohpm_results
            .iter()
            .map(|entry| entry.package.clone())
            .collect()
    })
}

pub(crate) fn ohpm_result_entries() -> Vec<OhpmResultEntry> {
    state().with(|s| s.ohpm_results.clone())
}

pub(crate) fn ohpm_source_matches_active_registry(entry_source: &str) -> bool {
    state().with(|s| match registry(s) {
        None => is_default_registry(entry_source),
        Some(active) => same_registry(&active, entry_source),
    })
}

fn results_match_active_registry(s: &IdeState) -> bool {
    if s.ohpm_results.is_empty() {
        return true;
    }
    match (registry(s), s.ohpm_result_source.as_deref()) {
        (None, None) => true,
        (Some(active), Some(result)) => same_registry(&active, result),
        (Some(active), None) => s
            .ohpm_resolved_source
            .as_deref()
            .is_some_and(|resolved| same_registry(&active, resolved)),
        (None, Some(result)) => {
            is_default_registry(result)
                && s.ohpm_resolved_source
                    .as_deref()
                    .is_none_or(is_default_registry)
        }
    }
}

pub(crate) fn ohpm_results_match_active_registry() -> bool {
    state().with(results_match_active_registry)
}

pub(crate) fn ohpm_stale_result_source() -> Option<String> {
    if ohpm_results_match_active_registry() {
        return None;
    }
    state().with(|s| {
        s.ohpm_results
            .first()
            .map(|entry| entry.resolved_source.clone())
            .or_else(|| s.ohpm_resolved_source.clone())
            .or_else(|| s.ohpm_result_source.clone())
            .or_else(|| Some(DEFAULT_OHPM_REGISTRY.to_owned()))
    })
}

pub(crate) fn clear_ohpm_results() {
    if ohpm_busy() {
        return;
    }
    let mut dropped = None;
    state().update(|s| {
        invalidate_pending_search(s);
        s.ohpm_results.clear();
        s.ohpm_page = 1;
        s.ohpm_pages = 0;
        s.ohpm_total = 0;
        s.ohpm_result_query.clear();
        s.ohpm_resolved_source = None;
        s.ohpm_result_source = None;
        s.ohpm_result_categories.clear();
        dropped = s
            .ohpm_selected_result
            .take()
            .map(|selection| selection.name);
    });
    close_detail_if(dropped);
}

/// Apply a completed search page (registry or local category filtering).
/// Returns the name of a previously selected package whose detail must close.
fn apply_ohpm_search_result(
    s: &mut IdeState,
    result: OhpmSearchResult,
    query: &str,
    source: Option<String>,
    categories: BTreeSet<String>,
) -> Option<String> {
    let previous = s.ohpm_selected_result.take();
    let kept = keep_selection_after_search(
        previous.clone(),
        query,
        source.as_deref(),
        &categories,
        result.page,
        &result.rows,
    );
    let dropped = if kept.is_none() {
        previous.map(|selection| selection.name)
    } else {
        None
    };
    let resolved_source = result
        .registry
        .or_else(|| source.clone())
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty());
    s.ohpm_selected_result = kept;
    s.ohpm_page = result.page;
    s.ohpm_pages = result.pages;
    s.ohpm_total = result.total;
    s.ohpm_resolved_source = resolved_source.clone();
    s.ohpm_result_source = source.clone();
    s.ohpm_result_query = query.to_owned();
    s.ohpm_result_categories = categories;
    s.ohpm_results = result
        .rows
        .into_iter()
        .map(|package| OhpmResultEntry::new(package, source.clone(), resolved_source.clone()))
        .collect();
    let msg = format!(
        "{}{} ({}/{})",
        nsh_core::t!("status.ohpm_search_done"),
        s.ohpm_total,
        s.ohpm_page,
        s.ohpm_pages
    );
    s.ohpm_notice = Some(msg.clone().into());
    s.status_message = StatusText::Custom(msg.into());
    dropped
}

/// Identity of the displayed page, independent of edits or a failed request.
pub(crate) fn ohpm_displayed_page() -> OhpmResultPage {
    state().with(|s| OhpmResultPage {
        source: s.ohpm_result_source.clone(),
        query: s.ohpm_result_query.clone(),
        categories: s.ohpm_result_categories.clone(),
        page: s.ohpm_page,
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
        ohpm_ensure_categories();
        request_search(1);
    } else if let Some(page) = adjacent_page(true) {
        request_search(page);
    }
}

fn category_catalog_ready(s: &IdeState) -> bool {
    s.ohpm_category_state == CategoryCatalogState::Ready
        && !s.ohpm_category_catalog.categories.is_empty()
}

// Keep the currently displayed page and registry intact until the new
// response arrives. Both directions replace one complete page of results.
pub(super) fn request_search(page: u32) {
    if ohpm_busy() {
        return;
    }
    let local = state().with(|s| {
        let categories = s.ohpm_selected_categories.clone();
        if !categories.is_empty() && category_catalog_ready(s) {
            Some((
                categories,
                s.ohpm_search_query.trim().to_owned(),
                registry(s),
            ))
        } else {
            None
        }
    });
    if let Some((categories, query, source)) = local {
        let mut dropped = None;
        state().update(|s| {
            let result = category_page(&s.ohpm_category_catalog, &categories, &query, page);
            dropped = apply_ohpm_search_result(s, result, &query, source, categories);
        });
        reset_ohpm_search_error();
        close_detail_if(dropped);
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
    let mut serial = 0;
    state().update(|s| {
        s.ohpm_search_serial = s.ohpm_search_serial.wrapping_add(1);
        serial = s.ohpm_search_serial;
        *s.inboxes.search.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
        s.ohpm_busy = true;
        s.ohpm_notice = Some(nsh_core::t!("status.ohpm_searching").into());
        s.status_message = StatusText::Key("status.ohpm_searching");
    });
    reset_ohpm_search_error();

    std::thread::spawn(move || {
        let result = services
            .project
            .search_ohpm_registry_in(&dir, host.as_deref(), &query, page)
            .map_err(|e| e.to_string());
        let _ = tx.send(OhpmSearchOutcome {
            serial,
            root,
            query,
            source: host,
            categories: BTreeSet::new(),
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

pub(crate) fn parse_ohpm_command(input: &str) -> Option<OhpmOperation> {
    let tokens: Vec<&str> = input.split_whitespace().collect();
    let [cmd, args @ ..] = tokens.as_slice() else {
        return None;
    };
    if !cmd.eq_ignore_ascii_case("ohpm") {
        return None;
    }
    match args {
        ["install"] | ["i"] => Some(OhpmOperation::Install),
        ["install", "--all"] | ["i", "--all"] => Some(OhpmOperation::InstallAll),
        ["update"] | ["up"] => Some(OhpmOperation::Update),
        _ => None,
    }
}

pub(crate) fn run_anything_ohpm(input: &str) -> Result<(), String> {
    if super::trust::safe_mode_active() {
        return Err(nsh_core::t!("trust.safe_mode_blocked").to_string());
    }
    if ohpm_busy() || build_busy() {
        return Err(nsh_core::t!("run_anything.busy"));
    }
    if state().with(|s| s.ohpm_confirmation.is_some()) {
        return Err(nsh_core::t!("panels.ohpm_task_busy"));
    }
    let Some(mut op) = parse_ohpm_command(input) else {
        return Err(nsh_core::t!("run_anything.unsupported_command"));
    };
    if matches!(op, OhpmOperation::Install) && ohpm_active_module().is_none() {
        op = OhpmOperation::InstallAll;
    }
    let project_scope = matches!(op, OhpmOperation::InstallAll);
    let (dir, manifest) = if project_scope {
        let dir = current_project_root();
        let manifest = dir.join("oh-package.json5");
        (dir, manifest)
    } else if let Some(module) = ohpm_active_module() {
        if module.module_name.is_empty() {
            return Err(nsh_core::t!("panels.ohpm_no_modules"));
        }
        (module.package_dir, module.oh_package_path)
    } else {
        return Err(nsh_core::t!("panels.ohpm_no_modules"));
    };
    if let Some(dirty_file) = blocking_dirty_ohpm_file(&dir, &manifest, project_scope) {
        return Err(nsh_core::t!("panels.ohpm_dirty", file = dirty_file));
    }
    package_operation(op);
    Ok(())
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingRegistry {
    pub package: String,
    pub source: String,
    pub scope: Option<OhpmDepScope>,
}

pub(crate) fn pending_registry() -> Option<String> {
    state().with(|s| s.ohpm_confirmation.as_ref().map(|p| p.source.clone()))
}

pub(crate) fn pending_registry_details() -> Option<PendingRegistry> {
    state().with(|s| {
        s.ohpm_confirmation.as_ref().map(|p| {
            let (package, scope) = match &p.op {
                OhpmOperation::Add { name, scope, .. } => (name.clone(), Some(*scope)),
                OhpmOperation::Remove { name } => (name.clone(), None),
                _ => (String::new(), None),
            };
            PendingRegistry {
                package,
                source: p.source.clone(),
                scope,
            }
        })
    })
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

#[cfg(test)]
pub(crate) fn add_partner(item: &open_deveco_core::kit::PartnerSdk) {
    let root = current_project_root();
    let manifest = ohpm_active_module().map(|m| m.oh_package_path);
    add_partner_to(item, root, manifest);
}

pub(crate) fn add_partner_to(
    item: &open_deveco_core::kit::PartnerSdk,
    expected_root: PathBuf,
    target_manifest: Option<PathBuf>,
) {
    // Closing the native partner window disposes its action owner. Resolve
    // the module and open OHPM on the originating project throughout.
    crate::plugins::app_owner().run(|| {
        kit::set_partners(false);
        add_partner_dependency(item, expected_root, target_manifest);
    })
}

fn add_partner_dependency(
    item: &open_deveco_core::kit::PartnerSdk,
    expected_root: PathBuf,
    target_manifest: Option<PathBuf>,
) {
    // Opening the window mounts the package search view. Resolve the
    // selected SDK first, so the initial search cannot occupy the same
    // package job or replace a repository confirmation or error.
    let Some(manifest_path) = target_manifest else {
        state().update(|s| s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_no_modules").into()));
        reveal_ohpm_tool();
        return;
    };
    let services = app_services();
    let current_root = current_project_root();
    let refreshed = services
        .project
        .list_ohpm_modules(&expected_root)
        .map_err(|e| e.to_string());
    match resolve_partner_target(&expected_root, &current_root, &manifest_path, refreshed) {
        Ok((mods, idx)) => {
            state().update(|s| {
                s.ohpm_modules = mods;
                s.ohpm_selected_module = idx;
                s.ohpm_auto_loaded_root = Some(s.project.root.clone());
            });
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
        Err(message) => {
            state().update(|s| {
                s.ohpm_auto_loaded_root = Some(s.project.root.clone());
                s.ohpm_notice = Some(message.into());
            });
            reveal_ohpm_tool();
        }
    }
}

pub(super) fn verify_preserved_dependencies(
    before: &OhpmModuleDeps,
    after: &OhpmModuleDeps,
    op: &OhpmOperation,
) -> Result<(), Vec<String>> {
    let mut changed = Vec::new();
    let scopes = [
        (
            OhpmDepScope::Dependencies,
            &before.dependencies,
            &after.dependencies,
        ),
        (
            OhpmDepScope::DevDependencies,
            &before.dev_dependencies,
            &after.dev_dependencies,
        ),
        (
            OhpmDepScope::DynamicDependencies,
            &before.dynamic_dependencies,
            &after.dynamic_dependencies,
        ),
    ];
    for (scope, before_list, after_list) in scopes {
        for (name, before_ver) in before_list {
            let is_target = match op {
                OhpmOperation::Add {
                    scope: target_scope,
                    name: target_name,
                    ..
                } => *target_scope == scope && target_name == name,
                OhpmOperation::Remove { name: target_name } => target_name == name,
                OhpmOperation::Install | OhpmOperation::Update | OhpmOperation::InstallAll => false,
            };
            if is_target {
                continue;
            }
            let preserved = after_list
                .iter()
                .find(|(after_name, _)| after_name == name)
                .is_some_and(|(_, after_ver)| after_ver == before_ver);
            if !preserved {
                changed.push(format!("{}:{name}", scope.json_key()));
            }
        }
    }
    if changed.is_empty() {
        Ok(())
    } else {
        Err(changed)
    }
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
    if super::trust::safe_mode_active() {
        super::trust::report_blocked();
        state().update(|s| {
            s.ohpm_notice = Some(nsh_core::t!("trust.safe_mode_blocked").into());
        });
        return;
    }
    if ohpm_busy() || build_busy() {
        state().update(|s| {
            s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_task_busy").into());
        });
        return;
    }
    if !confirm && state().with(|s| s.ohpm_confirmation.is_some()) {
        return;
    }
    let project_scope = pin.is_some() || matches!(op, OhpmOperation::InstallAll);
    let active_module = (!project_scope).then(ohpm_active_module).flatten();
    let (dir, manifest, label) = if let Some((conflict, _)) = &pin {
        let dir = current_project_root();
        (
            dir.clone(),
            dir.join("oh-package.json5"),
            conflict.name.clone(),
        )
    } else if project_scope {
        let dir = current_project_root();
        let label = dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("root")
            .to_owned();
        (dir.clone(), dir.join("oh-package.json5"), label)
    } else if let Some(m) = active_module.clone() {
        (m.package_dir, m.oh_package_path, m.module_name)
    } else {
        state().update(|s| s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_no_modules").into()));
        return;
    };
    if let Some(dirty_file) = blocking_dirty_ohpm_file(&dir, &manifest, project_scope) {
        state().update(|s| {
            s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_dirty", file = dirty_file).into());
        });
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
        if has_dirty_path(|path| same_package_path(path, &rc)) {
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
    let outcome_dir = dir.clone();
    let outcome_op = op.clone();
    let before_deps = active_module;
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
            dir: outcome_dir,
            manifest,
            project_scope,
            pkg_name,
            op: outcome_op,
            before_deps,
            report,
        });
    });
}

pub(crate) fn detail_url_for_source(
    pkg_name: &str,
    pkg_id: Option<&str>,
    source: Option<&str>,
) -> String {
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
    match source
        .map(str::trim)
        .filter(|host| !is_default_registry(host))
    {
        Some(custom_host) => {
            let base = custom_host.trim_end_matches('/');
            match pkg_id.map(str::trim).filter(|id| !id.is_empty()) {
                Some(id) => format!("{base}/#/cn/detail/{encoded}?id={id}"),
                None => format!("{base}/#/cn/detail/{encoded}"),
            }
        }
        None => format!("{OFFICIAL_DETAIL_ORIGIN}/#/cn/detail/{encoded}"),
    }
}

pub(crate) fn ohpm_open_detail_url(
    pkg_name: String,
    pkg_id: Option<String>,
    source: Option<String>,
) {
    let url = detail_url_for_source(&pkg_name, pkg_id.as_deref(), source.as_deref());
    drop(nsh_core::element::open_url(url));
}

/// Poll in-flight OHPM registry search and category catalog streams regardless
/// of whether a workspace or only the welcome screen is currently mounted.
pub fn poll_ohpm_streams() {
    let (current_root, current_serial) =
        state().with_untracked(|s| (s.project.root.clone(), s.ohpm_search_serial));
    let mut stale_search = false;
    let search_done = {
        let inbox = ohpm_search_rx_slot();
        let mut guard = inbox.lock().unwrap_or_else(|e| e.into_inner());
        let mut clear_rx = false;
        let outcome = if let Some(rx) = guard.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(out) => {
                        if out.root != current_root {
                            clear_rx = true;
                            stale_search = true;
                            break None;
                        }
                        if out.serial != current_serial {
                            if !state().with_untracked(|s| s.ohpm_busy) {
                                clear_rx = true;
                                break None;
                            }
                            continue;
                        }
                        clear_rx = true;
                        break Some(out);
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        clear_rx = true;
                        if !state().with_untracked(|s| s.ohpm_busy) {
                            break None;
                        }
                        break Some(OhpmSearchOutcome {
                            serial: current_serial,
                            source: None,
                            root: current_root.clone(),
                            query: String::new(),
                            categories: BTreeSet::new(),
                            result: Err(nsh_core::t!("status.task_lost")),
                        });
                    }
                    Err(mpsc::TryRecvError::Empty) => break None,
                }
            }
        } else {
            None
        };
        if clear_rx {
            *guard = None;
        }
        outcome
    };

    let category_done = {
        let inbox = ohpm_category_rx_slot();
        let mut guard = inbox.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rx) = guard.as_ref() {
            match rx.try_recv() {
                Ok(out) => {
                    *guard = None;
                    Some(out)
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    *guard = None;
                    state()
                        .with(|s| s.ohpm_category_key.clone())
                        .map(|key| OhpmCategoryOutcome {
                            key,
                            result: Err(nsh_core::t!("status.task_lost")),
                        })
                }
                Err(mpsc::TryRecvError::Empty) => None,
            }
        } else {
            None
        }
    }
    .filter(|out| out.key.root == current_root);

    if !stale_search && search_done.is_none() && category_done.is_none() {
        return;
    }

    let mut dropped_selection = None;
    let mut reload_categories = false;
    let mut next_search_error: Option<Option<SharedString>> = None;
    let window_open = show_ohpm_window();

    state().update(|s| {
        if stale_search && s.job.is_none() {
            s.ohpm_busy = false;
            if s.ohpm_results.is_empty() {
                s.ohpm_auto_loaded_root = None;
            }
            s.ohpm_notice = None;
            next_search_error = Some(None);
        }
        if let Some(search_out) = search_done {
            s.ohpm_busy = false;
            match search_out.result {
                Ok(res) => {
                    next_search_error = Some(None);
                    if s.ohpm_auto_loaded_root.is_none() {
                        s.ohpm_auto_loaded_root = Some(s.project.root.clone());
                    }
                    dropped_selection = apply_ohpm_search_result(
                        s,
                        res,
                        &search_out.query,
                        search_out.source,
                        search_out.categories,
                    );
                }
                Err(err) => {
                    if !window_open && s.ohpm_results.is_empty() {
                        s.ohpm_auto_loaded_root = None;
                    }
                    let msg: SharedString = err.into();
                    s.ohpm_notice = Some(msg.clone());
                    s.status_message = StatusText::Custom(msg.clone());
                    next_search_error = Some(Some(msg));
                }
            }
        }
        if let Some(category_out) = category_done {
            let effect = apply_category_catalog(s, &category_out.key, category_out.result);
            if let Some(name) = effect.dropped_selection {
                dropped_selection = Some(name);
            }
            reload_categories = effect.reload_page;
        }
    });

    if let Some(err) = next_search_error {
        set_ohpm_search_error(err);
    }
    close_detail_if(dropped_selection);
    if reload_categories {
        state().update(|s| {
            if s.job.is_none() {
                invalidate_pending_search(s);
            }
        });
        request_search(1);
    }
}

#[cfg(test)]
pub(crate) fn seed_project_and_open_files_for_test(
    root: PathBuf,
    modules: Vec<OhpmModuleDeps>,
    selected: usize,
    open_files: Vec<(PathBuf, &str, bool)>,
) {
    state().update(|s| {
        s.project.root = root.clone();
        s.ohpm_auto_loaded_root = Some(root.clone());
        s.ohpm_modules = modules;
        s.ohpm_selected_module = selected;
        s.ohpm_notice = None;
        s.ohpm_busy = false;
        s.ohpm_confirmation = None;
        s.files = open_files
            .into_iter()
            .map(|(full_path, text, dirty)| {
                let rel = full_path
                    .strip_prefix(&root)
                    .unwrap_or(&full_path)
                    .to_string_lossy()
                    .into_owned();
                let name = full_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("oh-package-lock.json5")
                    .to_owned();
                FileEntry {
                    full_path,
                    path: rel.into(),
                    display_name: name.into(),
                    language: LanguageId::Json5,
                    content: Some(text.to_owned().into()),
                    dirty,
                    pinned: false,
                }
            })
            .collect();
    });
}

#[cfg(test)]
pub(crate) fn set_open_file_dirty_for_test(path: &Path, dirty: bool, content: Option<&str>) {
    state().update(|s| {
        if let Some(entry) = s
            .files
            .iter_mut()
            .find(|entry| same_package_path(&entry.full_path, path))
        {
            entry.dirty = dirty;
            if let Some(text) = content {
                entry.content = Some(text.to_owned().into());
            }
        }
    });
}

#[cfg(test)]
pub(crate) fn open_file_snapshot_for_test(path: &Path) -> Option<(bool, Option<String>)> {
    state().with(|s| {
        s.files
            .iter()
            .find(|entry| same_package_path(&entry.full_path, path))
            .map(|entry| {
                (
                    entry.dirty,
                    entry.content.as_ref().map(|c| c.as_ref().to_owned()),
                )
            })
    })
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
        s.ohpm_results = vec![OhpmResultEntry::new(tests::package("demo"), None, None)];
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
            .map(|i| {
                OhpmResultEntry::new(tests::package(&format!("sample-{page}-{i}")), None, None)
            })
            .collect();
        s.ohpm_selected_result = None;
    });
}

#[cfg(test)]
pub(crate) fn seed_ohpm_categories(catalog: OhpmCategoryCatalog) {
    let key = state().with(current_category_key);
    state().update(|s| {
        s.ohpm_category_key = Some(key);
        s.ohpm_category_state = if catalog.available && !catalog.categories.is_empty() {
            CategoryCatalogState::Ready
        } else {
            CategoryCatalogState::Unavailable(None)
        };
        s.ohpm_category_catalog = catalog;
        s.ohpm_selected_categories.clear();
        s.ohpm_result_categories.clear();
    });
}

#[cfg(test)]
pub(crate) fn seed_ohpm_categories_unavailable(error: Option<&str>) {
    let key = state().with(current_category_key);
    state().update(|s| {
        s.ohpm_category_key = Some(key);
        s.ohpm_category_state = CategoryCatalogState::Unavailable(error.map(ToOwned::to_owned));
        s.ohpm_category_catalog = Default::default();
        s.ohpm_selected_categories.clear();
        s.ohpm_result_categories.clear();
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
        let req = source.map(ToOwned::to_owned);
        s.ohpm_results = packages
            .into_iter()
            .map(|package| OhpmResultEntry::new(package, req.clone(), req.clone()))
            .collect();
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
        let mut serial = 0;
        state().update(|s| {
            s.ohpm_busy = true;
            serial = s.ohpm_search_serial;
            *s.inboxes.search.lock().unwrap() = Some(rx);
        });
        tx.send(OhpmSearchOutcome {
            serial,
            root: current_project_root(),
            query: query.to_owned(),
            source: source.map(ToOwned::to_owned),
            categories: state().with_untracked(|s| s.ohpm_selected_categories.clone()),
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
            s.ohpm_results = vec![
                OhpmResultEntry::new(package("alpha"), None, None),
                OhpmResultEntry::new(package("beta"), None, None),
            ];
            s.ohpm_selected_result = Some(OhpmResultSelection {
                name: "alpha".into(),
                query: "demo".into(),
                source: None,
                categories: BTreeSet::new(),
                page: 1,
            });
        });
    }

    #[test]
    fn selection_survives_only_the_same_page_with_the_same_package() {
        let rows = vec![package("alpha"), package("beta")];
        let categories: BTreeSet<String> = ["AI".to_owned()].into_iter().collect();
        let selection = Some(OhpmResultSelection {
            name: "alpha".into(),
            query: "demo".into(),
            source: Some("https://registry.example.test/ohpm/".into()),
            categories: categories.clone(),
            page: 1,
        });
        assert_eq!(
            keep_selection_after_search(
                selection.clone(),
                "demo",
                Some("https://registry.example.test/ohpm/"),
                &categories,
                1,
                &rows,
            ),
            selection
        );
        let other_categories: BTreeSet<String> = ["UI".to_owned()].into_iter().collect();
        for (query, source, categories, page, rows) in [
            (
                "other",
                Some("https://registry.example.test/ohpm/"),
                categories.clone(),
                1,
                rows.clone(),
            ),
            (
                "demo",
                Some("https://other.example.test/ohpm/"),
                categories.clone(),
                1,
                rows.clone(),
            ),
            (
                "demo",
                Some("https://registry.example.test/ohpm/"),
                other_categories,
                1,
                rows.clone(),
            ),
            (
                "demo",
                Some("https://registry.example.test/ohpm/"),
                categories.clone(),
                2,
                rows.clone(),
            ),
            (
                "demo",
                Some("https://registry.example.test/ohpm/"),
                categories.clone(),
                1,
                vec![package("beta")],
            ),
            (
                "demo",
                Some("https://registry.example.test/ohpm/"),
                categories,
                1,
                Vec::new(),
            ),
        ] {
            assert_eq!(
                keep_selection_after_search(
                    selection.clone(),
                    query,
                    source,
                    &categories,
                    page,
                    &rows
                ),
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
            s.ohpm_results = vec![OhpmResultEntry::new(package("second"), None, None)];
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
                assert_eq!(
                    ohpm_displayed_page(),
                    OhpmResultPage {
                        source: None,
                        query: "demo".into(),
                        categories: BTreeSet::new(),
                        page: 1,
                    }
                );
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
    fn StalePaginationStore() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            state().update(|s| {
                s.ohpm_use_custom_host = false;
                s.ohpm_custom_host.clear();
                s.ohpm_selected_categories.clear();
                s.ohpm_result_categories.clear();
                s.ohpm_search_query = "alpha".into();
                s.ohpm_result_query = "alpha".into();
                s.ohpm_result_source = None;
                s.ohpm_resolved_source = None;
                s.ohpm_page = 1;
                s.ohpm_pages = 2;
                s.ohpm_total = 12;
                s.ohpm_results = vec![OhpmResultEntry::new(package("alpha-1"), None, None)];
                s.ohpm_busy = false;
                s.ohpm_notice = None;
            });
            reset_ohpm_search_error();
        });
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                let first = ohpm_results()
                    .first()
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "none".into());
                let page = ohpm_displayed_page();
                format!(
                    "busy={} stale={} prev={} next={} query={} page={} first={} err={}",
                    ohpm_busy(),
                    ohpm_pagination_stale(),
                    ohpm_can_prev_page(),
                    ohpm_can_next_page(),
                    page.query,
                    page.page,
                    first,
                    ohpm_search_error().is_some(),
                )
            }))
            .child(primary_button(
                "Verify stale edit and serial filter",
                || {
                    let (tx_alpha, rx_alpha) = mpsc::channel();
                    let mut stale_serial = 0;
                    state().update(|s| {
                        s.ohpm_search_serial = s.ohpm_search_serial.wrapping_add(1);
                        stale_serial = s.ohpm_search_serial;
                        s.ohpm_busy = true;
                        *s.inboxes.search.lock().unwrap() = Some(rx_alpha);
                    });
                    set_ohpm_search_query("beta".into());
                    assert!(!ohpm_busy());
                    assert!(!ohpm_can_prev_page());
                    assert!(!ohpm_can_next_page());
                    assert!(ohpm_pagination_stale());
                    assert!(
                        tx_alpha
                            .send(OhpmSearchOutcome {
                                serial: stale_serial,
                                source: None,
                                root: current_project_root(),
                                query: "alpha".into(),
                                categories: BTreeSet::new(),
                                result: Ok(search_page(2, vec![package("alpha-2")])),
                            })
                            .is_err()
                    );
                    ohpm_search(true);
                    assert!(!ohpm_busy());

                    let (tx_mixed, rx_mixed) = mpsc::channel();
                    let mut active_serial = 0;
                    state().update(|s| {
                        s.ohpm_search_serial = s.ohpm_search_serial.wrapping_add(1);
                        active_serial = s.ohpm_search_serial;
                        s.ohpm_busy = true;
                        *s.inboxes.search.lock().unwrap() = Some(rx_mixed);
                    });
                    tx_mixed
                        .send(OhpmSearchOutcome {
                            serial: stale_serial,
                            source: None,
                            root: current_project_root(),
                            query: "alpha".into(),
                            categories: BTreeSet::new(),
                            result: Err("stale timeout".into()),
                        })
                        .unwrap();
                    poll_runtime_streams();
                    assert!(ohpm_busy());
                    assert!(ohpm_search_error().is_none());
                    assert_eq!(ohpm_displayed_page().query, "alpha");

                    tx_mixed
                        .send(OhpmSearchOutcome {
                            serial: active_serial,
                            source: None,
                            root: current_project_root(),
                            query: "beta".into(),
                            categories: BTreeSet::new(),
                            result: Ok(OhpmSearchResult {
                                page: 1,
                                total: 8,
                                pages: 2,
                                registry: None,
                                rows: vec![package("beta-1")],
                            }),
                        })
                        .unwrap();
                    poll_runtime_streams();
                    assert!(!ohpm_busy());
                    assert!(ohpm_can_next_page());
                    assert!(!ohpm_pagination_stale());
                },
            ))
            .child(primary_button("Switch registry", || {
                set_ohpm_custom_host("https://repo-b.example.test/ohpm/".into());
                toggle_ohpm_custom_host();
                ohpm_search(true);
                assert!(!ohpm_busy());
            }))
    }

    #[test]
    fn query_or_source_edit_invalidates_pending_search_and_drops_stale_responses()
    -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            StalePaginationStore,
        >()))
        .unwrap();
        app.wait_for("busy=false stale=false prev=false next=true query=alpha page=1 first=alpha-1 err=false")?;
        app.press("Verify stale edit and serial filter")?;
        app.wait_for(
            "busy=false stale=false prev=false next=true query=beta page=1 first=beta-1 err=false",
        )?;
        app.press("Switch registry")?;
        app.wait_for(
            "busy=false stale=true prev=false next=false query=beta page=1 first=beta-1 err=false",
        )?;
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
    fn category_state_fixture() -> OhpmCategoryCatalog {
        use open_deveco_core::{OhpmCategory, OhpmCategoryCatalog};
        OhpmCategoryCatalog {
            registry: None,
            available: true,
            categories: vec![
                OhpmCategory {
                    name: "AI".into(),
                    name_en: Some("AI".into()),
                    packages: Vec::new(),
                    children: vec![OhpmCategory {
                        name: "Chat".into(),
                        name_en: Some("Chat".into()),
                        packages: vec!["alpha".into()],
                        children: Vec::new(),
                    }],
                },
                OhpmCategory {
                    name: "UI".into(),
                    name_en: Some("UI".into()),
                    packages: vec!["beta".into()],
                    children: Vec::new(),
                },
            ],
            packages: vec![package("alpha"), package("beta")],
        }
    }

    fn seed_category_selection_state() {
        seed_ohpm_categories(category_state_fixture());
        state().update(|s| {
            s.ohpm_search_query = String::new();
            s.ohpm_result_query = String::new();
            s.ohpm_result_source = None;
            s.ohpm_resolved_source = None;
            s.ohpm_page = 2;
            s.ohpm_pages = 3;
            s.ohpm_total = 25;
            s.ohpm_results = vec![OhpmResultEntry::new(package("alpha"), None, None)];
            s.ohpm_selected_result = Some(OhpmResultSelection {
                name: "alpha".into(),
                query: String::new(),
                source: None,
                categories: BTreeSet::new(),
                page: 2,
            });
        });
    }

    #[component]
    fn CategoryState() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            seed_category_selection_state();
        });
        let chat = categories::category_key("AI", "Chat");
        let ui = categories::category_key("", "UI");
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                format!(
                    "selected={:?} page={} total={} cats={}",
                    ohpm_selected_result(),
                    state().with(|s| s.ohpm_page),
                    state().with(|s| s.ohpm_total),
                    ohpm_selected_categories().len()
                )
            }))
            .child(primary_button("Select AI", move || {
                set_ohpm_category(chat.clone(), true)
            }))
            .child(primary_button("Select UI", move || {
                set_ohpm_category(ui.clone(), true)
            }))
    }

    #[test]
    fn category_change_resets_page_and_clears_search_selection() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            CategoryState,
        >()))
        .unwrap();
        app.wait_for("selected=Some(\"alpha\") page=2 total=25 cats=0")?;
        app.press("Select AI")?;
        app.wait_for("selected=None page=1 total=1 cats=1")?;
        app.press("Select UI")?;
        app.wait_for("selected=None page=1 total=2 cats=2")?;
        Ok(())
    }

    #[test]
    fn stale_category_selection_is_pruned_and_filtered_results_follow() {
        let catalog = category_state_fixture();
        let ai = categories::category_key("AI", "Chat");
        let ui = categories::category_key("", "UI");
        let mut selected = BTreeSet::from([ai, ui.clone()]);
        let mut replaced = catalog.clone();
        replaced.categories.retain(|category| category.name != "AI");
        let changed = normalize_selection(&replaced.categories, &mut selected);
        assert!(changed);
        assert_eq!(selected, BTreeSet::from([ui.clone()]));
        let page = category_page(&replaced, &selected, "", 1);
        assert_eq!(page.total, 1);
        assert_eq!(page.rows[0].name, "beta");
        assert_eq!(page.page, 1);
    }

    #[test]
    fn detail_url_for_source_never_mixes_package_ids_across_registries() {
        assert_eq!(
            detail_url_for_source(
                "@ohos/axios",
                Some("default-id-1"),
                Some("https://ohpm.openharmony.cn/ohpm/"),
            ),
            "https://ohpm.openharmony.cn/#/cn/detail/%40ohos%2Faxios"
        );
        assert_eq!(
            detail_url_for_source("@ohos/axios", Some("default-id-1"), None),
            "https://ohpm.openharmony.cn/#/cn/detail/%40ohos%2Faxios"
        );
        assert_eq!(
            detail_url_for_source(
                "@ohos/axios",
                Some("a-42"),
                Some("https://repo-a.example.test/ohpm/"),
            ),
            "https://repo-a.example.test/ohpm/#/cn/detail/%40ohos%2Faxios?id=a-42"
        );
        assert_eq!(
            detail_url_for_source(
                "@ohos/axios",
                Some("  "),
                Some("https://repo-a.example.test")
            ),
            "https://repo-a.example.test/#/cn/detail/%40ohos%2Faxios"
        );
        assert!(same_registry(
            "https://repo-a.example.test/ohpm/",
            "https://repo-a.example.test/ohpm"
        ));
        assert_eq!(
            compact_registry_label("https://ohpm.openharmony.cn/ohpm/"),
            "ohpm.openharmony.cn/ohpm"
        );
        assert_eq!(
            compact_registry_label("https://repo-a.example.test/ohpm/"),
            "repo-a.example.test/ohpm"
        );
    }

    #[component]
    fn RegistryBindingState() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            state().update(|s| {
                s.ohpm_use_custom_host = false;
                s.ohpm_custom_host.clear();
            });
            let mut pkg = package("@ohos/shared");
            pkg.id = Some("default-1".into());
            finish_search(
                "shared",
                None,
                Ok(OhpmSearchResult {
                    page: 1,
                    total: 1,
                    pages: 1,
                    registry: Some(DEFAULT_OHPM_REGISTRY.to_owned()),
                    rows: vec![pkg],
                }),
            );
        });
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                let match_flag = ohpm_results_match_active_registry();
                let entry_src = ohpm_result_entries()
                    .first()
                    .map(|e| e.resolved_source.clone())
                    .unwrap_or_default();
                let (detail_src, detail_url) = ohpm_detail::current_package()
                    .map(|(_, pkg, _, src)| {
                        let url =
                            detail_url_for_source(&pkg.name, pkg.id.as_deref(), src.as_deref());
                        (src.unwrap_or_default(), url)
                    })
                    .unwrap_or_default();
                format!("match={match_flag} entry={entry_src} detail={detail_src} url={detail_url}")
            }))
            .child(primary_button("Switch to Custom B", || {
                set_ohpm_custom_host("https://repo-b.example.test/ohpm/".into());
                if !ohpm_use_custom_host() {
                    toggle_ohpm_custom_host();
                }
            }))
            .child(primary_button("Search Custom A", || {
                ohpm_detail::close();
                let mut pkg = package("@ohos/shared");
                pkg.id = Some("custom-a-42".into());
                set_ohpm_custom_host("https://repo-a.example.test/ohpm/".into());
                if !ohpm_use_custom_host() {
                    toggle_ohpm_custom_host();
                }
                finish_search(
                    "shared",
                    Some("https://repo-a.example.test/ohpm/"),
                    Ok(OhpmSearchResult {
                        page: 1,
                        total: 1,
                        pages: 1,
                        registry: Some("https://repo-a.example.test/ohpm/".to_owned()),
                        rows: vec![pkg],
                    }),
                );
            }))
            .child(primary_button("Switch to Default", || {
                if ohpm_use_custom_host() {
                    toggle_ohpm_custom_host();
                }
            }))
            .child(primary_button("Open First Entry", || {
                if let Some(entry) = ohpm_result_entries().first() {
                    ohpm_detail::open_entry(entry, None);
                }
            }))
    }

    #[test]
    fn stale_result_entries_stay_bound_to_their_origin_across_default_and_custom_switches()
    -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            RegistryBindingState,
        >()))
        .unwrap();
        app.wait_for("match=true entry=https://ohpm.openharmony.cn/ohpm/ detail= url=")?;

        // Default -> Custom B without re-searching marks results stale and still opens Default detail.
        app.press("Switch to Custom B")?;
        app.wait_for("match=false entry=https://ohpm.openharmony.cn/ohpm/ detail= url=")?;
        app.press("Open First Entry")?;
        app.wait_for(
            "match=false entry=https://ohpm.openharmony.cn/ohpm/ detail=https://ohpm.openharmony.cn/ohpm/ url=https://ohpm.openharmony.cn/#/cn/detail/%40ohos%2Fshared",
        )?;

        // Search Custom A -> switch to Custom B without re-searching -> still opens Custom A URL + ID.
        app.press("Search Custom A")?;
        app.wait_for("match=true entry=https://repo-a.example.test/ohpm/ detail= url=")?;
        app.press("Switch to Custom B")?;
        app.wait_for("match=false entry=https://repo-a.example.test/ohpm/ detail= url=")?;
        app.press("Open First Entry")?;
        app.wait_for(
            "match=false entry=https://repo-a.example.test/ohpm/ detail=https://repo-a.example.test/ohpm/ url=https://repo-a.example.test/ohpm/#/cn/detail/%40ohos%2Fshared?id=custom-a-42",
        )?;

        // Custom A -> Default without re-searching still opens Custom A detail + ID.
        app.press("Search Custom A")?;
        app.wait_for("match=true entry=https://repo-a.example.test/ohpm/ detail= url=")?;
        app.press("Switch to Default")?;
        app.wait_for("match=false entry=https://repo-a.example.test/ohpm/ detail= url=")?;
        app.press("Open First Entry")?;
        app.wait_for(
            "match=false entry=https://repo-a.example.test/ohpm/ detail=https://repo-a.example.test/ohpm/ url=https://repo-a.example.test/ohpm/#/cn/detail/%40ohos%2Fshared?id=custom-a-42",
        )?;
        Ok(())
    }

    #[test]
    fn resolve_result_install_source_preserves_origin_and_respects_ohpmrc_override() {
        assert_eq!(
            resolve_result_install_source(
                Some("https://repo-a.example.test/ohpm/".into()),
                Some("https://repo-a.example.test/ohpm".into()),
            ),
            Some("https://repo-a.example.test/ohpm/".into())
        );
        assert_eq!(
            resolve_result_install_source(None, Some("https://ohpm.openharmony.cn/ohpm/".into()),),
            Some(DEFAULT_OHPM_REGISTRY.into())
        );
        assert_eq!(
            resolve_result_install_source(None, None),
            Some(DEFAULT_OHPM_REGISTRY.into())
        );
        // Scoped or mirror .ohpmrc overrides leave host unset instead of enrolling a mismatched host.
        assert_eq!(
            resolve_result_install_source(
                Some("https://repo-a.example.test/ohpm/".into()),
                Some("https://mirror.example.test/ohpm/".into()),
            ),
            None
        );
        assert_eq!(
            resolve_result_install_source(None, Some("https://mirror.example.test/ohpm/".into())),
            None
        );
    }

    type RepoCheckCalls = Vec<(String, bool)>;
    type OhpmBuildCalls = Vec<(OhpmOperation, Option<String>)>;

    #[derive(Clone, Default)]
    struct ConfirmationHarnessServices {
        repos: std::sync::Arc<std::sync::Mutex<RepoCheckCalls>>,
        enrolled: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        builds: std::sync::Arc<std::sync::Mutex<OhpmBuildCalls>>,
        runs: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    struct RestoreStoreServices(open_deveco_core::AppServices);
    impl Drop for RestoreStoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    struct ConfirmProjectStub(ConfirmationHarnessServices);
    impl open_deveco_core::ProjectService for ConfirmProjectStub {
        fn name(&self) -> &'static str {
            "ohpm-confirm-project-stub"
        }
        fn detect_project(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "OHPM Confirm".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn list_project_files(
            &self,
            _: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &Path) -> open_deveco_core::CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(&self, _: &Path, _: &str) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(
            &self,
            _: &Path,
            _: &Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn index_resources(
            &self,
            _: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn ohpm_repository(
            &self,
            _: &Path,
            registry: &str,
            confirm: bool,
        ) -> open_deveco_core::CoreResult<bool> {
            self.0
                .repos
                .lock()
                .unwrap()
                .push((registry.to_owned(), confirm));
            let mut enrolled = self.0.enrolled.lock().unwrap();
            if enrolled
                .iter()
                .any(|existing| same_registry(existing, registry))
            {
                return Ok(true);
            }
            if confirm {
                enrolled.push(registry.to_owned());
                return Ok(true);
            }
            Ok(false)
        }
        fn list_ohpm_modules(&self, _: &Path) -> open_deveco_core::CoreResult<Vec<OhpmModuleDeps>> {
            let root = PathBuf::from(".");
            let dir = root.join("entry");
            Ok(vec![OhpmModuleDeps {
                module_name: "entry".into(),
                oh_package_path: dir.join("oh-package.json5"),
                package_dir: dir,
                ..Default::default()
            }])
        }
    }

    struct ConfirmBuildStub(ConfirmationHarnessServices);
    impl open_deveco_core::BuildService for ConfirmBuildStub {
        fn name(&self) -> &'static str {
            "ohpm-confirm-build-stub"
        }
        fn sync_project(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn build(
            &self,
            _: &Path,
            _: open_deveco_core::BuildTarget,
            _: bool,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildArtifact> {
            Err(open_deveco_core::CoreError::NotImplemented("build"))
        }
        fn run_ohpm_with_proxy(
            &self,
            _: &Path,
            operation: &OhpmOperation,
            registry: Option<&str>,
            _: Option<&str>,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildReport> {
            self.0
                .builds
                .lock()
                .unwrap()
                .push((operation.clone(), registry.map(ToOwned::to_owned)));
            self.0
                .runs
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(open_deveco_core::BuildReport::default())
        }
    }

    static MANUAL_CARD_RUNS: std::sync::OnceLock<std::sync::Arc<std::sync::atomic::AtomicUsize>> =
        std::sync::OnceLock::new();

    #[component]
    fn ManualVsCardInstallState() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            seed_ohpm_window(false);
            state().update(|s| {
                s.ohpm_use_custom_host = true;
                s.ohpm_custom_host = "https://repo-b.example.test/ohpm/".into();
                s.ohpm_result_source = Some("https://repo-a.example.test/ohpm/".into());
                s.ohpm_resolved_source = Some("https://repo-a.example.test/ohpm/".into());
                s.ohpm_results = vec![OhpmResultEntry::new(
                    package("@ohos/shared"),
                    Some("https://repo-a.example.test/ohpm/".into()),
                    Some("https://repo-a.example.test/ohpm/".into()),
                )];
            });
        });
        let _poll = set_interval(std::time::Duration::from_millis(15), poll_runtime_streams);
        let run_count = MANUAL_CARD_RUNS
            .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)))
            .clone();
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                let pending = pending_registry_details()
                    .map(|p| format!("{}:{}", p.package, p.source))
                    .unwrap_or_else(|| "none".into());
                format!(
                    "runs={} active={} pending={pending} busy={}",
                    run_count.load(std::sync::atomic::Ordering::SeqCst),
                    ohpm_active_registry_source(),
                    ohpm_busy()
                )
            }))
            .child(primary_button("Manual Shared", || {
                ohpm_install_or_update_scoped(
                    OhpmDepScope::Dependencies,
                    "@ohos/shared".into(),
                    "1.0.0".into(),
                );
            }))
            .child(primary_button("Card Shared", || {
                if let Some(entry) = ohpm_result_entries().first() {
                    ohpm_install_result(
                        OhpmDepScope::Dependencies,
                        entry.package.name.clone(),
                        "1.0.0".into(),
                        entry.requested_source.clone(),
                        Some(entry.resolved_source.clone()),
                    );
                }
            }))
            .child(primary_button("Approve Pending", || confirm_registry(true)))
    }

    #[test]
    fn manual_add_uses_active_registry_ignoring_same_named_search_result() -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreStoreServices(original.clone());
        let runs = MANUAL_CARD_RUNS
            .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)))
            .clone();
        runs.store(0, std::sync::atomic::Ordering::SeqCst);
        let stub = ConfirmationHarnessServices {
            runs,
            ..Default::default()
        };
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(ConfirmProjectStub(stub.clone())),
            build: std::sync::Arc::new(ConfirmBuildStub(stub.clone())),
            ..original
        });
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ManualVsCardInstallState,
        >()))
        .unwrap();
        app.wait_for("runs=0 active=https://repo-b.example.test/ohpm/ pending=none busy=false")?;

        app.press("Manual Shared")?;
        app.wait_for(
            "runs=0 active=https://repo-b.example.test/ohpm/ pending=@ohos/shared:https://repo-b.example.test/ohpm/ busy=false",
        )?;
        assert!(stub.builds.lock().unwrap().is_empty());

        app.press("Approve Pending")?;
        app.wait_for("runs=1 active=https://repo-b.example.test/ohpm/ pending=none busy=false")?;

        app.press("Card Shared")?;
        app.wait_for(
            "runs=1 active=https://repo-b.example.test/ohpm/ pending=@ohos/shared:https://repo-a.example.test/ohpm/ busy=false",
        )?;
        app.press("Approve Pending")?;
        app.wait_for("runs=2 active=https://repo-b.example.test/ohpm/ pending=none busy=false")?;

        let builds = stub.builds.lock().unwrap().clone();
        assert_eq!(
            builds,
            vec![
                (
                    OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "@ohos/shared".into(),
                        version: "1.0.0".into(),
                    },
                    Some("https://repo-b.example.test/ohpm/".into()),
                ),
                (
                    OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "@ohos/shared".into(),
                        version: "1.0.0".into(),
                    },
                    Some("https://repo-a.example.test/ohpm/".into()),
                ),
            ]
        );
        let repos = stub.repos.lock().unwrap().clone();
        assert_eq!(
            repos,
            vec![
                ("https://repo-b.example.test/ohpm/".into(), false),
                ("https://repo-b.example.test/ohpm/".into(), true),
                ("https://repo-a.example.test/ohpm/".into(), false),
                ("https://repo-a.example.test/ohpm/".into(), true),
            ]
        );
        Ok(())
    }

    static MANUAL_VERSION_STORE_RUNS: std::sync::OnceLock<
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
    > = std::sync::OnceLock::new();

    #[component]
    fn ManualVersionStoreState() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            seed_ohpm_window(false);
            state().update(|s| {
                s.ohpm_use_custom_host = false;
                s.ohpm_custom_host.clear();
            });
        });
        let _poll = set_interval(std::time::Duration::from_millis(15), poll_runtime_streams);
        let run_count = MANUAL_VERSION_STORE_RUNS
            .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)))
            .clone();
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                format!(
                    "ver-store-runs={} busy={}",
                    run_count.load(std::sync::atomic::Ordering::SeqCst),
                    ohpm_busy()
                )
            }))
            .child(primary_button("Add exact", || {
                ohpm_install_or_update_scoped(
                    OhpmDepScope::Dependencies,
                    "pkg-exact".into(),
                    " 1.2.3 ".into(),
                );
            }))
            .child(primary_button("Add caret", || {
                ohpm_install_or_update_scoped(
                    OhpmDepScope::Dependencies,
                    "pkg-caret".into(),
                    "^1.2.3".into(),
                );
            }))
            .child(primary_button("Add tilde", || {
                ohpm_install_or_update_scoped(
                    OhpmDepScope::Dependencies,
                    "pkg-tilde".into(),
                    "~1.2.3".into(),
                );
            }))
            .child(primary_button("Add range", || {
                ohpm_install_or_update_scoped(
                    OhpmDepScope::Dependencies,
                    "pkg-range".into(),
                    ">=1.2.0 <2.0.0".into(),
                );
            }))
            .child(primary_button("Add empty", || {
                ohpm_install_or_update_scoped(
                    OhpmDepScope::Dependencies,
                    "pkg-empty".into(),
                    "   ".into(),
                );
            }))
    }

    #[test]
    fn manual_install_preserves_exact_range_and_empty_versions() -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreStoreServices(original.clone());
        let runs = MANUAL_VERSION_STORE_RUNS
            .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)))
            .clone();
        runs.store(0, std::sync::atomic::Ordering::SeqCst);
        let stub = ConfirmationHarnessServices {
            runs,
            enrolled: std::sync::Arc::new(std::sync::Mutex::new(vec![
                DEFAULT_OHPM_REGISTRY.to_owned(),
            ])),
            ..Default::default()
        };
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(ConfirmProjectStub(stub.clone())),
            build: std::sync::Arc::new(ConfirmBuildStub(stub.clone())),
            ..original
        });
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ManualVersionStoreState,
        >()))
        .unwrap();
        app.wait_for("ver-store-runs=0 busy=false")?;

        for (index, label) in [
            "Add exact",
            "Add caret",
            "Add tilde",
            "Add range",
            "Add empty",
        ]
        .into_iter()
        .enumerate()
        {
            app.press(label)?;
            app.wait_for(&format!("ver-store-runs={} busy=false", index + 1))?;
        }

        let builds = stub.builds.lock().unwrap().clone();
        assert_eq!(
            builds,
            vec![
                (
                    OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "pkg-exact".into(),
                        version: "1.2.3".into(),
                    },
                    Some(DEFAULT_OHPM_REGISTRY.into()),
                ),
                (
                    OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "pkg-caret".into(),
                        version: "^1.2.3".into(),
                    },
                    Some(DEFAULT_OHPM_REGISTRY.into()),
                ),
                (
                    OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "pkg-tilde".into(),
                        version: "~1.2.3".into(),
                    },
                    Some(DEFAULT_OHPM_REGISTRY.into()),
                ),
                (
                    OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "pkg-range".into(),
                        version: ">=1.2.0 <2.0.0".into(),
                    },
                    Some(DEFAULT_OHPM_REGISTRY.into()),
                ),
                (
                    OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "pkg-empty".into(),
                        version: String::new(),
                    },
                    Some(DEFAULT_OHPM_REGISTRY.into()),
                ),
            ]
        );
        Ok(())
    }

    #[derive(Clone, Default)]
    struct LockGuardHarnessState {
        root: PathBuf,
        modules: Vec<OhpmModuleDeps>,
        runs: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        ops: std::sync::Arc<std::sync::Mutex<Vec<(PathBuf, OhpmOperation)>>>,
        pins: std::sync::Arc<std::sync::Mutex<Vec<(PathBuf, String, String)>>>,
        persisted_host: std::sync::Arc<std::sync::Mutex<Option<String>>>,
        save_host_error: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    }

    struct LockGuardProjectStub(LockGuardHarnessState);
    impl open_deveco_core::ProjectService for LockGuardProjectStub {
        fn name(&self) -> &'static str {
            "ohpm-lock-guard-project"
        }
        fn detect_project(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "LockGuard".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn list_project_files(
            &self,
            _: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, path: &Path) -> open_deveco_core::CoreResult<String> {
            std::fs::read_to_string(path)
                .map_err(|e| open_deveco_core::CoreError::ProcessFailed(e.to_string()))
        }
        fn write_project_file(&self, _: &Path, _: &str) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(
            &self,
            _: &Path,
            _: &Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn index_resources(
            &self,
            _: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn ohpm_repository(
            &self,
            _: &Path,
            _: &str,
            _: bool,
        ) -> open_deveco_core::CoreResult<bool> {
            Ok(true)
        }
        fn list_ohpm_modules(&self, _: &Path) -> open_deveco_core::CoreResult<Vec<OhpmModuleDeps>> {
            Ok(self.0.modules.clone())
        }
        fn pin_ohpm_version(
            &self,
            root: &Path,
            conflict: &open_deveco_core::OhpmVersionConflict,
            version: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.pins.lock().unwrap().push((
                root.to_path_buf(),
                conflict.name.clone(),
                version.to_owned(),
            ));
            let _ = std::fs::write(
                root.join("oh-package.json5"),
                format!(r#"{{"overrides":{{"{}":"{version}"}}}}"#, conflict.name),
            );
            Ok(())
        }
        fn load_ohpm_custom_host(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(self.0.persisted_host.lock().unwrap().clone())
        }
        fn save_ohpm_custom_host(&self, host: Option<&str>) -> open_deveco_core::CoreResult<()> {
            if let Some(msg) = self.0.save_host_error.lock().unwrap().clone() {
                return Err(open_deveco_core::CoreError::Internal(msg));
            }
            *self.0.persisted_host.lock().unwrap() = host
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .map(ToOwned::to_owned);
            Ok(())
        }
    }

    struct LockGuardBuildStub(LockGuardHarnessState);
    impl open_deveco_core::BuildService for LockGuardBuildStub {
        fn name(&self) -> &'static str {
            "ohpm-lock-guard-build"
        }
        fn sync_project(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn build(
            &self,
            _: &Path,
            _: open_deveco_core::BuildTarget,
            _: bool,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildArtifact> {
            Err(open_deveco_core::CoreError::NotImplemented("build"))
        }
        fn run_ohpm_with_proxy(
            &self,
            project_root: &Path,
            operation: &OhpmOperation,
            _: Option<&str>,
            _: Option<&str>,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildReport> {
            self.0
                .ops
                .lock()
                .unwrap()
                .push((project_root.to_path_buf(), operation.clone()));
            let count = self
                .0
                .runs
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            let _ = std::fs::write(
                project_root.join("oh-package-lock.json5"),
                format!(r#"{{"lockfileVersion":"3.0","run":{count}}}"#),
            );
            if matches!(operation, OhpmOperation::InstallAll) {
                for module in &self.0.modules {
                    let _ = std::fs::write(
                        module.package_dir.join("oh-package-lock.json5"),
                        format!(
                            r#"{{"lockfileVersion":"3.0","module":"{}","run":{count}}}"#,
                            module.module_name
                        ),
                    );
                }
            }
            Ok(open_deveco_core::BuildReport {
                success: true,
                ..Default::default()
            })
        }
    }

    static LOCK_GUARD_STATE: std::sync::OnceLock<LockGuardHarnessState> =
        std::sync::OnceLock::new();

    #[component]
    fn LockfileGuardStoreState() -> impl IntoElement {
        let shared = LOCK_GUARD_STATE.get().unwrap().clone();
        let entry_dir = shared.root.join("entry");
        let lib_dir = shared.root.join("lib");
        let root_lock = shared.root.join("oh-package-lock.json5");
        let entry_lock = entry_dir.join("oh-package-lock.json5");
        let lib_manifest = lib_dir.join("oh-package.json5");
        let lib_lock = lib_dir.join("oh-package-lock.json5");

        let init_root = shared.root.clone();
        let init_modules = shared.modules.clone();
        let init_root_lock = root_lock.clone();
        let init_entry_lock = entry_lock.clone();
        let init_lib_manifest = lib_manifest.clone();
        let init_lib_lock = lib_lock.clone();
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            seed_project_and_open_files_for_test(
                init_root,
                init_modules,
                1,
                vec![
                    (init_root_lock, "root-lock-unsaved", true),
                    (init_entry_lock, "entry-lock-v0", true),
                    (init_lib_manifest, "lib-manifest-unsaved", true),
                    (init_lib_lock, "lib-lock-unsaved", true),
                ],
            );
        });
        let _poll = set_interval(std::time::Duration::from_millis(15), poll_runtime_streams);

        let snap_entry_for_text = entry_lock.clone();
        let snap_lib_for_text = lib_lock.clone();
        let snap_root_for_text = root_lock.clone();
        let save_entry_lock = entry_lock.clone();
        let save_root_for_pin = root_lock.clone();
        let save_lib_manifest = lib_manifest.clone();
        let save_lib_lock = lib_lock.clone();

        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                format!(
                    "runs={} busy={}",
                    shared.runs.load(std::sync::atomic::Ordering::SeqCst),
                    ohpm_busy()
                )
            }))
            .child(text(move || ohpm_notice().unwrap_or_default()))
            .child(text(move || {
                let entry_buf = open_file_snapshot_for_test(&snap_entry_for_text)
                    .map(|(d, c)| format!("{d}:{}", c.unwrap_or_default()))
                    .unwrap_or_default();
                format!("entry={entry_buf}")
            }))
            .child(text(move || {
                let lib_buf = open_file_snapshot_for_test(&snap_lib_for_text)
                    .map(|(d, c)| format!("{d}:{}", c.unwrap_or_default()))
                    .unwrap_or_default();
                format!("lib={lib_buf}")
            }))
            .child(text(move || {
                let root_buf = open_file_snapshot_for_test(&snap_root_for_text)
                    .map(|(d, c)| format!("{d}:{}", c.unwrap_or_default()))
                    .unwrap_or_default();
                format!("root={root_buf}")
            }))
            .child(primary_button("Install Entry", ohpm_run_install_active))
            .child(primary_button("Update Entry", ohpm_update_active))
            .child(primary_button("Add Entry Dep", || {
                ohpm_install_or_update_scoped(
                    OhpmDepScope::Dependencies,
                    "@ohos/new".into(),
                    "1.0.0".into(),
                );
            }))
            .child(primary_button("Remove Entry Dep", || {
                ohpm_remove_dependency_scoped(OhpmDepScope::Dependencies, "@ohos/old".into());
            }))
            .child(primary_button("Save Entry Lock", move || {
                set_open_file_dirty_for_test(&save_entry_lock, false, Some("entry-lock-v0"));
            }))
            .child(primary_button("Pin Conflict", || {
                pin_ohpm_version(
                    open_deveco_core::OhpmVersionConflict {
                        name: "@ohos/shared".into(),
                        versions: vec!["1.0.0".into(), "2.0.0".into()],
                        modules: vec!["entry".into(), "lib".into()],
                        current_override: None,
                        can_override: true,
                    },
                    "2.0.0".into(),
                );
            }))
            .child(primary_button("Save Root Lock", move || {
                set_open_file_dirty_for_test(&save_root_for_pin, false, Some("root-lock-v0"));
            }))
            .child(primary_button("Save Lib Files", move || {
                set_open_file_dirty_for_test(&save_lib_manifest, false, Some("lib-manifest-v0"));
                set_open_file_dirty_for_test(&save_lib_lock, false, Some("lib-lock-v0"));
            }))
    }

    #[test]
    fn dirty_lockfile_blocks_single_module_operations_while_unrelated_module_runs_and_syncs()
    -> Result<(), String> {
        let root = std::env::temp_dir().join("open-deveco-ohpm-lockfile-guard-store-test");
        let _ = std::fs::remove_dir_all(&root);
        let entry_dir = root.join("entry");
        let lib_dir = root.join("lib");
        std::fs::create_dir_all(&entry_dir).unwrap();
        std::fs::create_dir_all(&lib_dir).unwrap();
        std::fs::write(root.join("oh-package.json5"), r#"{"name":"root"}"#).unwrap();
        std::fs::write(root.join("oh-package-lock.json5"), "root-lock-v0").unwrap();
        std::fs::write(entry_dir.join("oh-package.json5"), r#"{"name":"entry"}"#).unwrap();
        std::fs::write(entry_dir.join("oh-package-lock.json5"), "entry-lock-v0").unwrap();
        std::fs::write(lib_dir.join("oh-package.json5"), r#"{"name":"lib"}"#).unwrap();
        std::fs::write(lib_dir.join("oh-package-lock.json5"), "lib-lock-v0").unwrap();

        let modules = vec![
            OhpmModuleDeps {
                module_name: "root".into(),
                oh_package_path: root.join("oh-package.json5"),
                package_dir: root.clone(),
                ..Default::default()
            },
            OhpmModuleDeps {
                module_name: "entry".into(),
                oh_package_path: entry_dir.join("oh-package.json5"),
                package_dir: entry_dir.clone(),
                dependencies: vec![("@ohos/old".into(), "1.0.0".into())],
                ..Default::default()
            },
            OhpmModuleDeps {
                module_name: "lib".into(),
                oh_package_path: lib_dir.join("oh-package.json5"),
                package_dir: lib_dir.clone(),
                ..Default::default()
            },
        ];

        let state_handle = LockGuardHarnessState {
            root: root.clone(),
            modules,
            runs: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            ops: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            pins: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            ..Default::default()
        };
        let _ = LOCK_GUARD_STATE.set(state_handle);
        let shared = LOCK_GUARD_STATE.get().unwrap().clone();
        shared.runs.store(0, std::sync::atomic::Ordering::SeqCst);
        shared.ops.lock().unwrap().clear();
        shared.pins.lock().unwrap().clear();

        let original = crate::services::app_services();
        let _restore = RestoreStoreServices(original.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(LockGuardProjectStub(shared.clone())),
            build: std::sync::Arc::new(LockGuardBuildStub(shared.clone())),
            ..original
        });

        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            LockfileGuardStoreState,
        >()))
        .unwrap();
        app.wait_for("text:runs=0 busy=false")?;

        // All lockfile-mutating operations on `entry` must block when `entry/oh-package-lock.json5` is dirty.
        for label in [
            "Install Entry",
            "Update Entry",
            "Add Entry Dep",
            "Remove Entry Dep",
        ] {
            app.press(label)?;
            app.wait_for("text:Save oh-package-lock.json5 first.")?;
            assert_eq!(shared.runs.load(std::sync::atomic::Ordering::SeqCst), 0);
        }

        // Saving `entry/oh-package-lock.json5` unblocks `entry` even while `lib` and `root` lockfiles remain dirty.
        app.press("Save Entry Lock")?;
        app.wait_for("text:entry=false:entry-lock-v0")?;
        app.press("Install Entry")?;
        app.wait_for("text:runs=1 busy=false")?;
        app.wait_for(r#"text:entry=false:{"lockfileVersion":"3.0","run":1}"#)?;
        app.wait_for("text:lib=true:lib-lock-unsaved")?;
        app.wait_for("text:root=true:root-lock-unsaved")?;

        // Project-scoped `InstallAll` (`pin_ohpm_version`) must still block on dirty root/sibling files.
        app.press("Pin Conflict")?;
        app.wait_for("text:Save oh-package-lock.json5 first.")?;
        assert_eq!(shared.runs.load(std::sync::atomic::Ordering::SeqCst), 1);

        // Once root is saved, dirty child `lib/oh-package.json5` still blocks project-wide `InstallAll` cleanly.
        app.press("Save Root Lock")?;
        app.wait_for("text:root=false:root-lock-v0")?;
        app.press("Pin Conflict")?;
        app.wait_for("text:Save lib/oh-package.json5 first.")?;
        assert_eq!(shared.runs.load(std::sync::atomic::Ordering::SeqCst), 1);

        app.press("Save Lib Files")?;
        app.wait_for("text:lib=false:lib-lock-v0")?;
        app.press("Pin Conflict")?;
        app.wait_for("text:runs=2 busy=false")?;
        app.wait_for(r#"text:entry=false:{"lockfileVersion":"3.0","module":"entry","run":2}"#)?;
        app.wait_for(r#"text:lib=false:{"lockfileVersion":"3.0","module":"lib","run":2}"#)?;
        app.wait_for(r#"text:root=false:{"lockfileVersion":"3.0","module":"root","run":2}"#)?;

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn partner_target_re_matches_by_manifest_path_and_never_falls_back() {
        let make = |name: &str, path: &str| OhpmModuleDeps {
            module_name: name.into(),
            package_dir: PathBuf::from(path),
            oh_package_path: PathBuf::from(path).join("oh-package.json5"),
            local_dependency_roots: Vec::new(),
            dependencies: Vec::new(),
            dev_dependencies: Vec::new(),
            dynamic_dependencies: Vec::new(),
        };
        let root_dir = Path::new("/workspace/demo");
        let other_dir = Path::new("/workspace/other");
        let root_mod = make("root", "/workspace/demo");
        let mod_a = make("A", "/workspace/demo/A");
        let mod_b = make("B", "/workspace/demo/B");
        let target_a = mod_a.oh_package_path.clone();

        // Reordered [root, A, B] -> [root, B, A]: still resolves to A (index 2), never B (index 1).
        let reordered = vec![root_mod.clone(), mod_b.clone(), mod_a.clone()];
        let (mods, idx) =
            resolve_partner_target(root_dir, root_dir, &target_a, Ok(reordered)).unwrap();
        assert_eq!(idx, 2);
        assert_eq!(mods[idx].module_name, "A");
        assert_eq!(mods[idx].oh_package_path, target_a);

        // Module removed -> returns Err, never silently falls back to root or B.
        let without_a = vec![root_mod.clone(), mod_b.clone()];
        assert!(resolve_partner_target(root_dir, root_dir, &target_a, Ok(without_a)).is_err());

        // Listing failed -> returns Err, never falls back.
        assert!(resolve_partner_target(root_dir, root_dir, &target_a, Err("boom".into())).is_err());

        // Project switched -> returns Err, never writes to the new project.
        let same_list = vec![root_mod, mod_a, mod_b];
        assert!(resolve_partner_target(root_dir, other_dir, &target_a, Ok(same_list)).is_err());
    }

    static CUSTOM_HOST_PERSIST_STATE: std::sync::OnceLock<LockGuardHarnessState> =
        std::sync::OnceLock::new();

    #[component]
    fn CustomHostPersistStoreState() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            reload_ohpm_custom_host();
        });
        let shared = CUSTOM_HOST_PERSIST_STATE.get().unwrap().clone();
        let status = signal(String::from("ready"));
        view()
            .size_full()
            .flex_col()
            .child(text(move || status.get()))
            .child(text(move || {
                format!(
                    "state use={} host={} draft={} eff={} err={}",
                    ohpm_use_custom_host(),
                    ohpm_custom_host(),
                    ohpm_custom_host_draft(),
                    ohpm_active_registry_source(),
                    ohpm_custom_host_error().unwrap_or_default(),
                )
            }))
            .child(primary_button("Verify Failure Recovery", move || {
                const HOST_A: &str = "https://repo-a.example.test/ohpm/";
                const HOST_B: &str = "https://repo-b.example.test/ohpm/";
                assert!(ohpm_use_custom_host());
                assert_eq!(ohpm_custom_host(), HOST_A);
                assert_eq!(ohpm_custom_host_draft(), HOST_A);
                assert_eq!(ohpm_registry().as_deref(), Some(HOST_A));
                assert!(ohpm_custom_host_error().is_none());

                let loaded = IdeState::default();
                assert!(loaded.ohpm_use_custom_host);
                assert_eq!(loaded.ohpm_custom_host, HOST_A);
                assert_eq!(loaded.ohpm_custom_host_draft, HOST_A);

                // 1. Failing save on edit/submit to B keeps A active and preserves draft B.
                *shared.save_host_error.lock().unwrap() = Some("disk full".into());
                submit_ohpm_custom_host(HOST_B.into());
                assert!(!ohpm_busy());
                assert!(ohpm_use_custom_host());
                assert_eq!(ohpm_custom_host(), HOST_A);
                assert_eq!(ohpm_registry().as_deref(), Some(HOST_A));
                assert_eq!(ohpm_custom_host_draft(), HOST_B);
                assert_eq!(
                    ohpm_custom_host_pending(),
                    Some(PendingCustomHost::Host(HOST_B.into()))
                );
                assert!(ohpm_custom_host_error().is_some_and(|e| e.contains("disk full")));
                assert_eq!(
                    shared.persisted_host.lock().unwrap().as_deref(),
                    Some(HOST_A)
                );

                // Retry succeeds once error clears.
                *shared.save_host_error.lock().unwrap() = None;
                retry_ohpm_custom_host();
                assert!(ohpm_custom_host_error().is_none());
                assert!(ohpm_custom_host_pending().is_none());
                assert_eq!(ohpm_custom_host(), HOST_B);
                assert_eq!(ohpm_custom_host_draft(), HOST_B);
                assert_eq!(ohpm_registry().as_deref(), Some(HOST_B));
                assert_eq!(
                    shared.persisted_host.lock().unwrap().as_deref(),
                    Some(HOST_B)
                );

                // 2. Failing edit followed by discard restores draft back to effective B.
                *shared.save_host_error.lock().unwrap() = Some("read only".into());
                set_ohpm_custom_host(HOST_A.into());
                assert_eq!(ohpm_custom_host(), HOST_B);
                assert_eq!(ohpm_custom_host_draft(), HOST_A);
                discard_ohpm_custom_host_changes();
                assert!(ohpm_custom_host_error().is_none());
                assert!(ohpm_custom_host_pending().is_none());
                assert_eq!(ohpm_custom_host_draft(), HOST_B);
                assert_eq!(ohpm_custom_host(), HOST_B);

                // 3. Failing toggle-off keeps toggle ON and B active until retry succeeds.
                toggle_ohpm_custom_host();
                assert!(ohpm_use_custom_host());
                assert_eq!(ohpm_registry().as_deref(), Some(HOST_B));
                assert_eq!(
                    ohpm_custom_host_pending(),
                    Some(PendingCustomHost::Toggle {
                        enabled: false,
                        host: HOST_B.into(),
                    })
                );
                assert!(ohpm_custom_host_error().is_some_and(|e| e.contains("read only")));
                assert_eq!(
                    shared.persisted_host.lock().unwrap().as_deref(),
                    Some(HOST_B)
                );

                // Reloading before retry restores persisted B cleanly without phantom drift.
                reload_ohpm_custom_host();
                assert!(ohpm_use_custom_host());
                assert_eq!(ohpm_custom_host(), HOST_B);
                assert_eq!(ohpm_custom_host_draft(), HOST_B);
                assert!(ohpm_custom_host_error().is_none());

                // Fail toggle-off again, then recover on retry and confirm reload stays default.
                toggle_ohpm_custom_host();
                assert!(ohpm_use_custom_host());
                *shared.save_host_error.lock().unwrap() = None;
                retry_ohpm_custom_host();
                assert!(!ohpm_use_custom_host());
                assert!(ohpm_registry().is_none());
                assert_eq!(ohpm_active_registry_source(), DEFAULT_OHPM_REGISTRY);
                assert_eq!(*shared.persisted_host.lock().unwrap(), None);
                assert!(ohpm_custom_host_error().is_none());

                reload_ohpm_custom_host();
                assert!(!ohpm_use_custom_host());
                assert!(ohpm_custom_host().is_empty());
                assert!(ohpm_custom_host_draft().is_empty());
                let reloaded = IdeState::default();
                assert!(!reloaded.ohpm_use_custom_host);
                assert!(reloaded.ohpm_custom_host.is_empty());

                status.set("verified-330".into());
            }))
    }

    #[test]
    fn custom_host_save_failure_preserves_effective_registry_and_recovers_on_retry_and_reload()
    -> Result<(), String> {
        let shared = CUSTOM_HOST_PERSIST_STATE
            .get_or_init(LockGuardHarnessState::default)
            .clone();
        *shared.persisted_host.lock().unwrap() =
            Some("https://repo-a.example.test/ohpm/".to_owned());
        *shared.save_host_error.lock().unwrap() = None;

        let original = crate::services::app_services();
        let _restore = RestoreStoreServices(original.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(LockGuardProjectStub(shared.clone())),
            build: std::sync::Arc::new(LockGuardBuildStub(shared)),
            ..original
        });

        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            CustomHostPersistStoreState,
        >()))
        .unwrap();
        app.wait_for("text:ready")?;
        app.press("Verify Failure Recovery")?;
        app.wait_for("text:verified-330")?;
        Ok(())
    }

    #[test]
    fn verify_preserved_dependencies_checks_all_scopes_and_version_expressions() {
        let base = OhpmModuleDeps {
            module_name: "entry".into(),
            package_dir: PathBuf::from("/workspace/demo/entry"),
            oh_package_path: PathBuf::from("/workspace/demo/entry/oh-package.json5"),
            local_dependency_roots: Vec::new(),
            dependencies: vec![
                ("@ohos/axios".into(), "^2.2.0".into()),
                ("local-a".into(), "file:../lib_a".into()),
            ],
            dev_dependencies: vec![("@ohos/hypium".into(), "1.0.19".into())],
            dynamic_dependencies: vec![("dyn-mod".into(), ">=1.0.0 <2.0.0".into())],
        };

        for scope in OhpmDepScope::ALL {
            let mut after = base.clone();
            match scope {
                OhpmDepScope::Dependencies => {
                    after.dependencies.push(("added".into(), "1.0.0".into()))
                }
                OhpmDepScope::DevDependencies => after
                    .dev_dependencies
                    .push(("added".into(), "1.0.0".into())),
                OhpmDepScope::DynamicDependencies => after
                    .dynamic_dependencies
                    .push(("added".into(), "1.0.0".into())),
            }
            let op = OhpmOperation::Add {
                scope,
                name: "added".into(),
                version: "1.0.0".into(),
            };
            assert_eq!(verify_preserved_dependencies(&base, &after, &op), Ok(()));
        }

        // Lossy return: drops unrelated deps in devDependencies and dynamicDependencies
        // and mutates version expression in dependencies.
        let lossy = OhpmModuleDeps {
            dependencies: vec![
                ("@ohos/axios".into(), "2.2.0".into()),
                ("added".into(), "1.0.0".into()),
            ],
            dev_dependencies: Vec::new(),
            dynamic_dependencies: Vec::new(),
            ..base.clone()
        };
        let op = OhpmOperation::Add {
            scope: OhpmDepScope::Dependencies,
            name: "added".into(),
            version: "1.0.0".into(),
        };
        let err = verify_preserved_dependencies(&base, &lossy, &op).unwrap_err();
        assert_eq!(
            err,
            vec![
                "dependencies:@ohos/axios",
                "dependencies:local-a",
                "devDependencies:@ohos/hypium",
                "dynamicDependencies:dyn-mod",
            ]
        );
    }

    #[test]
    fn find_other_scope_detects_cross_scope_declarations_across_all_scopes() {
        let module = OhpmModuleDeps {
            module_name: "entry".into(),
            dependencies: vec![("prod-pkg".into(), "^1.0.0".into())],
            dev_dependencies: vec![("dev-pkg".into(), "2.0.0".into())],
            dynamic_dependencies: vec![("dyn-pkg".into(), "~3.0.0".into())],
            ..Default::default()
        };

        assert_eq!(
            find_other_scope(&module, OhpmDepScope::Dependencies, "prod-pkg"),
            None
        );
        assert_eq!(
            find_other_scope(&module, OhpmDepScope::DevDependencies, "prod-pkg"),
            Some((OhpmDepScope::Dependencies, "^1.0.0"))
        );
        assert_eq!(
            find_other_scope(&module, OhpmDepScope::DynamicDependencies, "dev-pkg"),
            Some((OhpmDepScope::DevDependencies, "2.0.0"))
        );
        assert_eq!(
            find_other_scope(&module, OhpmDepScope::Dependencies, "dyn-pkg"),
            Some((OhpmDepScope::DynamicDependencies, "~3.0.0"))
        );
        assert_eq!(
            find_other_scope(&module, OhpmDepScope::Dependencies, "brand-new"),
            None
        );
    }
}
