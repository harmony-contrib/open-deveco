//! The palette belongs to the application. A Settings preview is owned by
//! the project that opened the dialog and must not roll back another window.
use super::palette;
use crate::{plugins, projects, services::app_services, store};
use nsh_core::{
    file_dialog::{FileFilter, OpenDialog, SaveDialog},
    platform::Appearance,
    prelude::*,
};
use open_deveco_core::{
    ColorScheme, CoreResult, ThemeMode, ThemeSettings, ThemeUpdate, plugin::Catalog,
};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, SystemTime},
};

#[derive(Clone)]
struct AppearanceState {
    saved: ThemeSettings,
    preview: Option<(String, ThemeSettings, Option<String>)>,
    file: Option<(PathBuf, Arc<ThemeUpdate>)>,
    saved_file: Option<(PathBuf, Arc<ThemeUpdate>)>,
    startup_error: Option<String>,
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
            startup_error: (!issue.is_empty()).then_some(issue),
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

pub(crate) fn active_icon_theme() -> Option<String> {
    global::<AppearanceState>().with(|s| s.current().icon_theme.clone())
}
// Theme tokens are shared, but an import or export belongs to the window
// which opened the picker. Closing Settings also expires pending results.
#[derive(Clone, Default)]
struct Feedback {
    request: u64,
    message: String,
}

pub(super) fn issue() -> String {
    projects::local::<Feedback>().with(|s| s.message.clone())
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
    let state = projects::local::<Feedback>();
    let message = message.to_string();
    if state.with_untracked(|s| s.message != message) {
        state.update(|s| s.message = message)
    }
}

fn clear_feedback() {
    projects::local::<Feedback>().update(|s| {
        s.request += 1;
        s.message.clear();
    });
}

fn operation(settings: bool) -> impl Fn() -> bool {
    clear_feedback();
    let state = projects::local::<Feedback>();
    let request = state.with_untracked(|s| s.request);
    move || {
        state.with_untracked(|s| s.request == request)
            && (!settings || store::show_settings_modal())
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
        let prefs_high_contrast = match plugin.and_then(|t| t.appearance) {
            Some(open_deveco_core::plugin::ThemeAppearance::Light) => {
                palette::high_contrast(prefs, false)
            }
            Some(open_deveco_core::plugin::ThemeAppearance::Dark) => {
                palette::high_contrast(prefs, true)
            }
            None => false,
        };
        let appearance = if prefs_high_contrast {
            Appearance::Dark
        } else {
            match plugin.and_then(|t| t.appearance) {
                Some(open_deveco_core::plugin::ThemeAppearance::Light) => Appearance::Light,
                Some(open_deveco_core::plugin::ThemeAppearance::Dark) => Appearance::Dark,
                None => match prefs.mode {
                    ThemeMode::Dark | ThemeMode::HighContrast => Appearance::Dark,
                    ThemeMode::Light => Appearance::Light,
                    ThemeMode::System => Appearance::System,
                },
            }
        };
        (appearance, palette::compose(prefs, custom, plugin))
    });
    crate::highlighter::apply_editor_tints(&mut palette);
    super::display::apply_palette(&mut palette);
    set_tokens(palette);
    nsh_core::element::set_color_scheme(appearance);
}

pub(crate) fn preview(prefs: ThemeSettings, plugin: Option<String>) {
    let owner = projects::child_id("appearance");
    clear_feedback();
    global::<AppearanceState>().update(|s| {
        s.preview = Some((owner, prefs, plugin));
    });
    apply_plugin_theme(&plugins::catalog())
}
pub(crate) fn restore() {
    clear_feedback();
    let owner = projects::child_id("appearance");
    let state = global::<AppearanceState>();
    if state.with_untracked(|s| s.preview.as_ref().is_some_and(|(id, ..)| id == &owner)) {
        state.update(|s| {
            s.preview = None;
            s.file = s.saved_file.clone();
        });
        apply_plugin_theme(&plugins::catalog())
    }
}
fn commit(prefs: ThemeSettings) {
    clear_feedback();
    global::<AppearanceState>().update(|s| {
        s.preview = None;
        s.saved = prefs;
        s.file = s
            .file
            .take()
            .filter(|(path, _)| s.saved.custom.as_ref() == Some(path));
        s.saved_file = s.file.clone();
    });
    apply_plugin_theme(&plugins::catalog())
}
// An import may have replaced the same file while the read ran.
fn still_current(path: &Path, revision: Option<(SystemTime, u64)>) -> bool {
    global::<AppearanceState>().with_untracked(|s| {
        s.current().custom.as_deref() == Some(path)
            && s.file
                .as_ref()
                .filter(|(p, _)| p == path)
                .map(|(_, v)| v.revision)
                == revision
    })
}
fn finish_reload(
    path: PathBuf,
    revision: Option<(SystemTime, u64)>,
    update: CoreResult<Option<ThemeUpdate>>,
) {
    if !still_current(&path, revision) {
        return;
    }
    let state = global::<AppearanceState>();
    match update {
        Ok(Some(value)) => {
            state.update(|s| {
                s.file = Some((path.clone(), Arc::new(value)));
                if s.saved.custom.as_ref() == Some(&path) {
                    s.saved_file = s.file.clone()
                }
            });
            report("");
            apply_plugin_theme(&plugins::catalog())
        }
        Ok(None) => {}
        Err(err) => report(err),
    }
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
        match update {
            Ok(update) => finish_reload(path, revision, update),
            Err(err) => {
                if still_current(&path, revision) {
                    report(err);
                }
            }
        }
    });
}
pub(crate) fn initialize() {
    let state = global::<AppearanceState>();
    if state.with_untracked(|s| s.startup_error.is_some()) {
        state.update(|s| {
            if let Some(error) = s.startup_error.take() {
                report(error);
            }
        });
    }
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
fn apply_import(settings: bool, path: PathBuf, data: ThemeUpdate) {
    global::<AppearanceState>().update(|s| s.file = Some((path.clone(), Arc::new(data))));
    let prefs = super::select_external(super::controls::current(settings), Some(path));
    choose(settings, prefs, None)
}
fn finish_import(settings: bool, path: PathBuf, result: CoreResult<Option<ThemeUpdate>>) {
    match result {
        Ok(Some(data)) => apply_import(settings, path, data),
        Ok(None) => {}
        Err(err) => report(err),
    }
}

pub(super) fn import(settings: bool) {
    let project = app_services().project;
    let current = operation(settings);
    plugins::app_owner().run(|| {
        spawn(async move {
            let dialog = OpenDialog::files()
                .title(nsh_core::t!("appearance.import"))
                .filter(FileFilter::new("JSON", ["json"]));
            let response = pick_paths(dialog).await;
            if !current() {
                return;
            }
            let path = match response {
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
            if !current() {
                return;
            }
            match result {
                Ok(update) => finish_import(settings, path, update),
                Err(err) => report(err),
            }
        })
    });
}
pub(super) fn export(settings: bool) {
    let current = operation(settings);
    let project = app_services().project;
    let document = palette::export("Open-DevEco".into());
    plugins::app_owner().run(|| {
        spawn(async move {
            let dialog = SaveDialog::new()
                .title(nsh_core::t!("appearance.export"))
                .file_name("Open-DevEco.json");
            let response = pick_save_path(dialog).await;
            if !current() {
                return;
            }
            match response {
                Ok(Some(path)) => {
                    let result = blocking(move || project.export_theme(&path, &document)).await;
                    if !current() {
                        return;
                    }
                    match result {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::secondary_button;
    use nsh_testing::Headless;

    #[component]
    fn Import() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        plugins::initialize();
        store::open_preferences();
        store::choose_appearance(
            ThemeSettings {
                mode: ThemeMode::HighContrast,
                editor: ColorScheme::Light,
                terminal: ColorScheme::Dark,
                contrast_at_night: true,
                ..Default::default()
            },
            None,
        );
        view()
            .w_full()
            .flex_col()
            .child(super::super::selector(true))
            .child(text(|| {
                let prefs = store::draft_appearance();
                format!(
                    "Palette {} {:?} {:?} {:?} {}",
                    color(palette::role("background")).to_hex(),
                    prefs.mode,
                    prefs.editor,
                    prefs.terminal,
                    prefs.contrast_at_night
                )
            }))
            .child(secondary_button("Preview document", || {
                let mut document = open_deveco_core::ThemeDocument {
                    name: "Marina".into(),
                    ..Default::default()
                };
                document
                    .colors
                    .dark
                    .insert("background".into(), "#133A55".into());
                apply_import(
                    true,
                    "ocean.json".into(),
                    ThemeUpdate {
                        revision: (std::time::SystemTime::UNIX_EPOCH, 42),
                        document,
                    },
                );
            }))
            .child(secondary_button("Cancel", store::close_settings_modal))
    }

    #[test]
    fn imported_theme_exits_contrast_but_preserves_explicit_schemes_and_cancel()
    -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Import>());
        cfg.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Palette #000000 HighContrast Light Dark true")?;
        app.press("Preview document")?;
        app.wait_for("Palette #133A55 Dark Light Dark true")?;
        app.wait_for("label:Theme: Marina")?;
        app.press("Cancel")?;
        app.wait_for("Palette #FFFFFF System Inherit Inherit false")
    }

    #[component]
    fn Failure() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        plugins::initialize();
        store::open_preferences();
        let pending = operation(true);
        report("Export failed");
        view()
            .w_full()
            .flex_col()
            .child(super::super::selector(true))
            .child(dynamic(|| {
                projects::test_scope();
                text(|| format!("Other project empty {}", issue().is_empty()))
            }))
            .child(secondary_button("Dismiss", move || {
                store::close_settings_modal();
                store::open_preferences();
                if pending() {
                    report("Stale result");
                }
            }))
            .child(text(|| format!("Error cleared {}", issue().is_empty())))
    }

    #[test]
    fn file_dialog_errors_stay_local_and_cancel_expires_unfinished_requests() -> Result<(), String>
    {
        let cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Failure>());
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Export failed")?;
        app.wait_for("Other project empty true")?;
        app.press("Dismiss")?;
        app.wait_for("Error cleared true")
    }

    #[component]
    fn Preservation() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        plugins::initialize();
        store::open_preferences();
        view()
            .w_full()
            .flex_col()
            .child(super::super::selector(true))
            .child(text(|| {
                format!(
                    "State|{}|{}|{}",
                    name(),
                    color(palette::role("background")).to_hex(),
                    issue()
                )
            }))
            .child(secondary_button("Import valid", || {
                let mut document = open_deveco_core::ThemeDocument {
                    name: "Marina".into(),
                    ..Default::default()
                };
                document
                    .colors
                    .light
                    .insert("background".into(), "#133A55".into());
                apply_import(
                    true,
                    "ocean.json".into(),
                    ThemeUpdate {
                        revision: (SystemTime::UNIX_EPOCH, 42),
                        document,
                    },
                );
            }))
            .child(secondary_button("Reject import", || {
                finish_import(
                    true,
                    "typo.json".into(),
                    Err(open_deveco_core::CoreError::InvalidInput(
                        "Theme contains no recognized color roles, syntax rules, or ANSI colors; unknown color roles: backgroud".into(),
                    )),
                );
            }))
            .child(secondary_button("Reject reload", || {
                finish_reload(
                    "ocean.json".into(),
                    Some((SystemTime::UNIX_EPOCH, 42)),
                    Err(open_deveco_core::CoreError::InvalidInput(
                        "Theme ANSI palette must contain 16 or 256 #RRGGBB entries".into(),
                    )),
                );
            }))
            .child(secondary_button("Reload valid", || {
                let mut document = open_deveco_core::ThemeDocument {
                    name: "Amber".into(),
                    ..Default::default()
                };
                document
                    .colors
                    .light
                    .insert("background".into(), "#553311".into());
                finish_reload(
                    "ocean.json".into(),
                    Some((SystemTime::UNIX_EPOCH, 42)),
                    Ok(Some(ThemeUpdate {
                        revision: (SystemTime::UNIX_EPOCH, 43),
                        document,
                    })),
                );
            }))
    }

    #[test]
    fn failed_import_and_reload_keep_the_last_valid_theme_and_show_the_diagnostic()
    -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Preservation>());
        cfg.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("State||#FFFFFF|")?;
        app.press("Import valid")?;
        app.wait_for("State|Marina|#133A55|")?;
        app.press("Reject import")?;
        app.wait_for(
            "State|Marina|#133A55|invalid input: Theme contains no recognized color roles, syntax rules, or ANSI colors; unknown color roles: backgroud",
        )?;
        app.press("Reject reload")?;
        app.wait_for(
            "State|Marina|#133A55|invalid input: Theme ANSI palette must contain 16 or 256 #RRGGBB entries",
        )?;
        app.press("Reload valid")?;
        app.wait_for("State|Amber|#553311|")?;
        Ok(())
    }
}
