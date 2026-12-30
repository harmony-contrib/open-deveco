use std::sync::Arc;

use nsh_core::prelude::*;
use open_deveco_core::plugin::{Catalog, PluginService, host::PluginUiEvent};

use super::contributions::Workbench;
use crate::{services::app_services, store, theme};

/// A single owner for async work. A menu item is disposed as soon as it
/// dispatches its action, before the Wasm result can be delivered.
#[derive(Clone)]
struct Host {
    owner: Owner,
    service: Arc<dyn PluginService>,
    catalog: Arc<Catalog>,
    workbench: Arc<Workbench>,
}

impl Default for Host {
    fn default() -> Self {
        let service = app_services().plugins;
        let catalog = service.catalog();
        Self {
            owner: Owner::current(),
            workbench: Arc::new(Workbench::collect(&catalog)),
            catalog,
            service,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(super) enum Page {
    Palette,
    Everywhere {
        scope: super::search::Scope,
    },
    Picker {
        provider: String,
        title: String,
        commands: Vec<String>,
    },
    Panel {
        provider: String,
        id: String,
        content: serde_json::Value,
    },
}

#[derive(Clone, Default)]
pub(super) struct UiState {
    pub page: Option<Page>,
    pub active_tab: usize,
    pub revision: u64,
    pub running: bool,
    pub panel_dirty: bool,
    pub panel_close_confirm: bool,
    pub panel_error: Option<String>,
    pub error: Option<String>,
    pub busy: bool,
    pub releases: Option<Vec<open_deveco_core::plugin::Release>>,
}

pub(super) fn ui_state() -> Signal<UiState> {
    crate::projects::local::<UiState>()
}

pub(crate) fn initialize() {
    // Initialize in App's scope, never from a short-lived menu item.
    let owner = Owner::current();
    crate::projects::local::<Host>().update(|host| host.owner = owner);
    super::project_view::reset();
    theme::apply_plugin_theme(&catalog());
    let initial = catalog();
    super::dock_tools::sync_catalog(&initial);
    super::status_widgets::sync_catalog(&initial);
    super::banners::sync_catalog(&initial);
    super::status_widgets::watch();
    super::events::watch();
    super::annotations::watch();
    super::marketplace::start();
}

pub(super) fn service() -> Arc<dyn PluginService> {
    crate::projects::local::<Host>().with_untracked(|h| h.service.clone())
}

pub(crate) fn catalog() -> Arc<Catalog> {
    if nsh_core::element::try_os().is_none() {
        return Arc::new(Catalog::default());
    }
    crate::projects::local::<Host>().with(|host| host.catalog.clone())
}

pub(super) fn source_status() -> open_deveco_core::plugin::PluginSourceStatus {
    service().source_status()
}

/// A service can publish a revoke or reload on a worker before its UI
/// callback has had a chance to refresh the displayed catalog.
pub(super) fn generation_is_current(generation: u64) -> bool {
    crate::projects::local::<Host>().with_untracked(|host| {
        host.catalog.generation == generation && host.service.catalog().generation == generation
    })
}

pub(super) fn workbench() -> Arc<Workbench> {
    crate::projects::local::<Host>().with(|host| host.workbench.clone())
}

/// Rebuild an open plugin page against a new catalog. Tool windows stay open
/// across hot reloads; their declarative content is refreshed while `show`
/// preserves the active tab by ID, and form state survives when content is
/// unchanged. Only a removed/disabled plugin closes its own page.
fn refreshed_page(page: &Page, next: &Catalog) -> Option<Page> {
    match page {
        Page::Palette | Page::Everywhere { .. } => Some(page.clone()),
        Page::Picker {
            provider,
            title,
            commands,
        } => {
            if !next
                .plugins
                .iter()
                .any(|plugin| plugin.id == *provider && plugin.enabled)
            {
                return None;
            }
            let commands = next
                .commands
                .iter()
                .filter(|command| command.plugin_id == *provider && commands.contains(&command.id))
                .map(|command| command.id.clone())
                .collect::<Vec<_>>();
            if commands.is_empty() {
                None
            } else {
                Some(Page::Picker {
                    provider: provider.clone(),
                    title: title.clone(),
                    commands,
                })
            }
        }
        Page::Panel {
            provider,
            id,
            content,
        } => {
            if !next
                .plugins
                .iter()
                .any(|plugin| plugin.id == *provider && plugin.enabled)
            {
                return None;
            }
            let refreshed = next.extensions.iter().find(|extension| {
                extension.id == *id
                    && extension.plugin_id == *provider
                    && extension.point == "ui.toolWindow"
                    && extension.version == 1
            });
            match refreshed {
                Some(extension) if &extension.config != content => Some(Page::Panel {
                    provider: provider.clone(),
                    id: id.clone(),
                    content: extension.config.clone(),
                }),
                _ => Some(page.clone()),
            }
        }
    }
}

pub(crate) fn refresh_catalog() -> Arc<Catalog> {
    let next = crate::projects::local::<Host>().with_untracked(|host| host.service.catalog());
    if catalog().generation == next.generation {
        return next;
    }
    ui_state().update(|s| s.releases = None);
    let current = ui_state().with_untracked(|s| s.page.clone());
    if let Some(page) = current {
        let refreshed = refreshed_page(&page, &next);
        if refreshed.as_ref() != Some(&page) {
            show(refreshed);
        }
    }
    crate::projects::local::<Host>().update(|host| {
        host.workbench = Arc::new(Workbench::collect(&next));
        host.catalog = next.clone();
    });
    super::dock_tools::sync_catalog(&next);
    super::status_widgets::sync_catalog(&next);
    super::banners::sync_catalog(&next);
    theme::apply_plugin_theme(&next);
    // Theme changes advance the same catalog generation as grammar reloads.
    crate::highlighter::register_plugin_languages(&next);
    next
}

/// Project changes are already rebinding editor buffers. Do not write the
/// IDE store recursively here. Retire panels belonging to the previous grant.
pub(crate) fn workspace_changed() {
    show(None);
    super::project_view::clear();
    super::dock_tools::retire_all();
    super::status_widgets::retire_all();
    super::banners::retire_all();
    refresh_catalog();
    store::tasks::clear_plugin_tasks();
}

/// Drain host progress and notifications on the UI thread. Host calls enqueue
/// these into a bounded queue; UI state is only mutated here.
pub(crate) fn poll_host_events() {
    let changed = service().take_catalog_change();
    let events = service().drain_ui_events();
    for event in events {
        match event {
            PluginUiEvent::Task(update) => store::tasks::plugin_update(update),
            PluginUiEvent::Notification(notification) => store::notices::post_plugin(notification),
            PluginUiEvent::StatusBarWidget(update) => {
                super::status_widgets::apply_live_update(update)
            }
            PluginUiEvent::ToolWindow(update) => super::dock_tools::apply_live_update(update),
            PluginUiEvent::EditorBanner(update) => super::banners::apply_live_update(update),
        }
    }
    if changed.is_some() {
        let previous = catalog().generation;
        if refresh_catalog().generation != previous {
            store::refresh_plugin_languages();
        }
    }
}

pub(crate) fn cancel_task(plugin_id: &str, task_id: &str) -> bool {
    service().cancel_task(plugin_id, task_id)
}

pub(crate) fn open_manager() {
    ui_state().update(|state| state.error = None);
    store::open_plugin_settings();
}

pub(super) fn show(page: Option<Page>) {
    if super::everywhere_open() {
        crate::store::close_workspace_symbol_modal();
    }
    ui_state().update(|state| {
        state.revision += 1;
        state.running = false;
        state.panel_dirty = false;
        state.panel_close_confirm = false;
        state.panel_error = None;
        state.active_tab = match (&state.page, &page) {
            (
                Some(Page::Panel {
                    provider: old,
                    id: old_id,
                    content: old_content,
                }),
                Some(Page::Panel {
                    provider,
                    id,
                    content,
                }),
            ) if old == provider && old_id == id => {
                let selected = &old_content["tabs"][state.active_tab]["id"];
                content["tabs"]
                    .as_array()
                    .and_then(|tabs| tabs.iter().position(|t| &t["id"] == selected))
                    .unwrap_or_default()
            }
            _ => 0,
        };
        state.page = page;
    });
}

pub(super) fn report_error(message: String) {
    store::set_status_custom(format!("{} · {message}", nsh_core::t!("plugins.title")));
}

pub(super) fn management_error(message: String) {
    report_error(message.clone());
    ui_state().update(|state| state.error = Some(message));
}

pub(crate) fn app_owner() -> Owner {
    crate::projects::local::<Host>().with_untracked(|h| h.owner)
}

pub(crate) fn background_task<T: Send + 'static>(
    task: impl FnOnce(&dyn PluginService) -> Result<T, String> + Send + 'static,
    finish: impl FnOnce(Result<T, String>) + 'static,
) {
    let (owner, service) =
        crate::projects::local::<Host>().with_untracked(|h| (h.owner, h.service.clone()));
    owner.run(|| {
        spawn(async move {
            let result = blocking(move || task(service.as_ref()))
                .await
                .map_err(|err| err.to_string())
                .and_then(|result| result);
            finish(result);
        });
    });
}

pub(super) fn mutate(
    operation: impl FnOnce(&dyn PluginService) -> Result<(), String> + Send + 'static,
) {
    mutate_then(operation, || {});
}

pub(super) fn mutate_then(
    operation: impl FnOnce(&dyn PluginService) -> Result<(), String> + Send + 'static,
    committed: impl FnOnce() + 'static,
) {
    if ui_state().with_untracked(|w| w.busy) {
        return;
    }
    ui_state().update(|window| {
        window.error = None;
        window.busy = true;
    });
    background_task(operation, move |result| {
        if result.is_ok() {
            committed();
        }
        let previous = catalog().generation;
        if refresh_catalog().generation != previous {
            store::refresh_plugin_languages();
        }
        ui_state().update(|w| w.busy = false);
        if let Err(error) = result {
            management_error(error);
        }
    });
}

#[cfg(test)]
pub(crate) fn set_test_service(service: Arc<dyn PluginService>) {
    let owner = Owner::current();
    let catalog = service.catalog();
    crate::projects::local::<Host>().update(|host| {
        host.owner = owner;
        host.service = service;
        host.catalog = catalog.clone();
    });
    super::dock_tools::sync_catalog(&catalog);
    super::status_widgets::sync_catalog(&catalog);
    super::banners::sync_catalog(&catalog);
}

#[cfg(test)]
mod tests;
