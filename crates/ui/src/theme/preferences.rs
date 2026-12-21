//! The palette belongs to the application. A Settings preview is owned by
//! the project that opened the dialog and must not roll back another window.
use super::palette;
use crate::{plugins, projects, services::app_services, store};
use nsh_core::{
    file_dialog::{FileFilter, OpenDialog, SaveDialog},
    platform::Appearance,
    prelude::*,
};
use open_deveco_core::{ColorScheme, ThemeMode, ThemeSettings, ThemeUpdate, plugin::Catalog};
use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc, time::Duration};

#[derive(Clone)]
struct AppearanceState {
    saved: ThemeSettings,
    preview: Option<(String, ThemeSettings, Option<String>)>,
    file: Option<(PathBuf, Arc<ThemeUpdate>)>,
    saved_file: Option<(PathBuf, Arc<ThemeUpdate>)>,
    issue: String,
}
impl Default for AppearanceState {
    fn default() -> Self {
        let project = app_services().project;
        let mut issue = String::new();
        let saved = project.load_theme().unwrap_or_else(|e| {
            issue = e.to_string();
            Default::default()
        });
        let file = saved
            .custom
            .as_ref()
            .and_then(|path| match project.read_theme(path, None) {
                Ok(data) => data.map(|v| (path.clone(), Arc::new(v))),
                Err(e) => {
                    issue = e.to_string();
                    None
                }
            });
        Self {
            saved,
            preview: None,
            saved_file: file.clone(),
            file,
            issue,
        }
    }
}
impl AppearanceState {
    fn current(&self) -> &ThemeSettings {
        self.preview
            .as_ref()
            .map_or(&self.saved, |(_, prefs, _)| prefs)
    }
}

pub(crate) fn saved() -> ThemeSettings {
    global::<AppearanceState>().with(|s| s.saved.clone())
}
pub(super) fn issue() -> String {
    global::<AppearanceState>().with(|s| s.issue.clone())
}
#[cfg(feature = "terminal")]
pub(super) fn terminal_contrast() -> bool {
    global::<AppearanceState>().with(|s| {
        let prefs = s.current();
        prefs.terminal == ColorScheme::Inherit
            && prefs.editor == ColorScheme::Inherit
            && palette::high_contrast(prefs, nsh_core::element::dark())
    })
}
fn report(message: impl ToString) {
    let state = global::<AppearanceState>();
    let message = message.to_string();
    if state.with_untracked(|s| s.issue != message) {
        state.update(|s| s.issue = message)
    }
}
pub(super) fn name() -> String {
    global::<AppearanceState>().with(|s| {
        s.file
            .as_ref()
            .map(|(path, data)| {
                if data.document.name.is_empty() {
                    path.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                } else {
                    data.document.name.clone()
                }
            })
            .unwrap_or_default()
    })
}
// The parser worker's overlay belongs to the applied plugin. Do not draw it
// over a settings preview for a different plugin or a local document.
pub(crate) fn use_plugin_syntax(active: Option<&str>) -> bool {
    global::<AppearanceState>().with(|s| {
        let prefs = s.current();
        !palette::high_contrast(prefs, nsh_core::element::dark())
            && prefs.editor == ColorScheme::Inherit
            && prefs.custom.is_none()
            && s.preview
                .as_ref()
                .is_none_or(|(_, _, id)| id.as_deref() == active)
    })
}
pub(crate) fn apply_plugin_theme(catalog: &Catalog) {
    let state = global::<AppearanceState>();
    let (appearance, mut palette) = state.with_untracked(|s| {
        let prefs = s.current();
        let plugin = match &s.preview {
            Some((_, _, id)) => id
                .as_ref()
                .and_then(|id| catalog.themes.iter().find(|t| t.id == *id)),
            None => super::active_plugin_theme(catalog),
        };
        let custom = s
            .file
            .as_ref()
            .filter(|(file, _)| prefs.custom.as_ref() == Some(file))
            .map(|(_, d)| &d.document);
        let appearance = match prefs.mode {
            ThemeMode::Dark | ThemeMode::HighContrast => Appearance::Dark,
            ThemeMode::Light => Appearance::Light,
            ThemeMode::System => Appearance::System,
        };
        (appearance, palette::compose(prefs, custom, plugin))
    });
    super::display::apply_palette(&mut palette);
    set_tokens(palette);
    nsh_core::element::set_color_scheme(appearance);
}

pub(crate) fn preview(prefs: ThemeSettings, plugin: Option<String>) {
    let owner = projects::child_id("appearance");
    global::<AppearanceState>().update(|s| {
        s.preview = Some((owner, prefs, plugin));
        s.issue.clear()
    });
    apply_plugin_theme(&plugins::catalog())
}
pub(crate) fn restore() {
    let owner = projects::child_id("appearance");
    let state = global::<AppearanceState>();
    if state.with_untracked(|s| s.preview.as_ref().is_some_and(|(id, ..)| id == &owner)) {
        state.update(|s| {
            s.preview = None;
            s.file = s.saved_file.clone();
            s.issue.clear()
        });
        apply_plugin_theme(&plugins::catalog())
    }
}
fn commit(prefs: ThemeSettings) {
    global::<AppearanceState>().update(|s| {
        s.preview = None;
        s.saved = prefs;
        s.file = s
            .file
            .take()
            .filter(|(path, _)| s.saved.custom.as_ref() == Some(path));
        s.saved_file = s.file.clone();
        s.issue.clear();
    });
    apply_plugin_theme(&plugins::catalog())
}
fn reload(loading: &Rc<Cell<bool>>) {
    let state = global::<AppearanceState>();
    let Some((path, revision)) = state.with_untracked(|s| {
        if loading.get() {
            return None;
        }
        let path = s.current().custom.clone()?;
        let revision = s
            .file
            .as_ref()
            .filter(|(p, _)| *p == path)
            .map(|(_, v)| v.revision);
        Some((path, revision))
    }) else {
        return;
    };
    let loading = loading.clone();
    loading.set(true);
    let project = app_services().project;
    spawn(async move {
        let source = path.clone();
        let update = blocking(move || project.read_theme(&source, revision)).await;
        loading.set(false);
        // An import may have replaced the same file while the read ran.
        if !state.with_untracked(|s| {
            s.current().custom.as_ref() == Some(&path)
                && s.file
                    .as_ref()
                    .filter(|(p, _)| p == &path)
                    .map(|(_, v)| v.revision)
                    == revision
        }) {
            return;
        }
        match update {
            Ok(Ok(Some(value))) => {
                state.update(|s| {
                    s.file = Some((path.clone(), Arc::new(value)));
                    if s.saved.custom.as_ref() == Some(&path) {
                        s.saved_file = s.file.clone()
                    }
                    s.issue.clear()
                });
                apply_plugin_theme(&plugins::catalog())
            }
            Ok(Ok(None)) => {}
            Ok(Err(err)) => report(err),
            Err(err) => report(err),
        }
    });
}
pub(crate) fn initialize() {
    // Project windows share the same filesystem poll and ambient tokens.
    let loading = Rc::new(Cell::new(false));
    let _poll = set_interval(Duration::from_secs(1), move || {
        if projects::active() {
            reload(&loading)
        }
    });
}

pub(super) fn choose(settings: bool, prefs: ThemeSettings, id: Option<String>) {
    if settings {
        store::choose_appearance(prefs, id);
        return;
    }
    if let Err(err) = persist(Some(prefs), id) {
        let state = global::<AppearanceState>();
        state.update(|s| s.file = s.saved_file.clone());
        report(err);
    }
}

/// Keep the plugin and SQLite settings consistent even if the write fails.
pub(crate) fn persist(
    prefs: Option<ThemeSettings>,
    id: Option<String>,
) -> open_deveco_core::CoreResult<()> {
    let services = app_services();
    let old = plugins::catalog().active_theme.clone();
    let changed = old != id;
    if changed {
        services
            .plugins
            .set_theme(id.as_deref())
            .map_err(open_deveco_core::CoreError::InvalidInput)?;
    }
    if let Some(settings) = &prefs
        && let Err(e) = services.project.save_theme(settings)
    {
        if changed {
            if let Err(restore) = services.plugins.set_theme(old.as_deref()) {
                log::warn!("Restoring theme: {restore}")
            }
            // Rolling back the selection still invalidates both generations.
            plugins::refresh_catalog();
            projects::other_windows(|| {
                plugins::refresh_catalog();
            });
        }
        return Err(e);
    }
    if changed {
        plugins::refresh_catalog();
    }
    commit(prefs.unwrap_or_else(saved));
    if changed {
        sync_plugins(id.as_deref());
    }
    Ok(())
}
fn sync_plugins(id: Option<&str>) {
    projects::other_windows(|| {
        // Windows can share a service. Calling set_theme twice on that
        // service would advance the generation again behind the first window.
        let plugins = app_services().plugins;
        if plugins.catalog().active_theme.as_deref() != id
            && let Err(e) = plugins.set_theme(id)
        {
            log::warn!("Theme: {e}");
            return;
        }
        plugins::refresh_catalog();
    });
}
pub(super) fn import(settings: bool) {
    let project = app_services().project;
    plugins::app_owner().run(|| {
        spawn(async move {
            let dialog = OpenDialog::files()
                .title(nsh_core::t!("appearance.import"))
                .filter(FileFilter::new("JSON", ["json"]));
            let path = match pick_paths(dialog).await {
                Ok(Some(files)) => files.into_iter().next(),
                Ok(None) => None,
                Err(e) => {
                    report(e);
                    return;
                }
            };
            let Some(path) = path else { return };
            let source = path.clone();
            let result = blocking(move || project.read_theme(&source, None)).await;
            if settings && !store::show_settings_modal() {
                return;
            }
            match result {
                Ok(Ok(Some(data))) => {
                    global::<AppearanceState>()
                        .update(|s| s.file = Some((path.clone(), Arc::new(data))));
                    let prefs = ThemeSettings {
                        custom: Some(path),
                        mode: super::controls::current(settings).mode,
                        ..Default::default()
                    };
                    choose(settings, prefs, None)
                }
                Ok(Ok(None)) => {}
                Ok(Err(e)) => report(e),
                Err(e) => report(e),
            }
        })
    });
}
pub(super) fn export() {
    let project = app_services().project;
    let document = palette::export("Open-DevEco".into());
    plugins::app_owner().run(|| {
        spawn(async move {
            let dialog = SaveDialog::new()
                .title(nsh_core::t!("appearance.export"))
                .file_name("Open-DevEco.json");
            match pick_save_path(dialog).await {
                Ok(Some(path)) => {
                    match blocking(move || project.export_theme(&path, &document)).await {
                        Ok(Ok(())) => report(""),
                        Ok(Err(e)) => report(e),
                        Err(e) => report(e),
                    }
                }
                Ok(None) => {}
                Err(e) => report(e),
            }
        })
    });
}
