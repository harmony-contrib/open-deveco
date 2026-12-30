//! IDE-wide Power Save Mode for automatic background analysis.
//!
//! Automatic document analysis, editor decorations, workspace indexing, test
//! discovery and Git status refreshes are coalesced and deferred while the
//! preference is enabled. Explicit builds, searches, inspections, saves and
//! dirty-file conflict checks stay on their normal paths. Emulator power
//! settings are independent of this IDE preference.

use super::{requests, state};
use nsh_core::prelude::Signal;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct PowerSaveFlag(bool);

fn flag() -> Signal<PowerSaveFlag> {
    crate::projects::local::<PowerSaveFlag>()
}

fn set_flag(value: bool) {
    // Pure model tests and initial state construction can run without NSH.
    if nsh_core::prelude::try_global::<()>().is_none() {
        return;
    }
    let slot = flag();
    if slot.with_untracked(|current| current.0) != value {
        slot.set(PowerSaveFlag(value));
    }
}

/// Seed the per-window runtime flag when a window loads its preferences.
pub(super) fn seed_from_preferences(value: bool) {
    set_flag(value);
}

/// Keep the runtime flag in sync after any state update, including direct
/// preference edits made by settings import or tests.
pub(super) fn sync_from_preferences(value: bool) {
    set_flag(value);
}

/// Whether Power Save Mode is enabled for this IDE window. This is read from
/// the scheduler path too, so it never borrows the main IdeState signal.
pub(crate) fn enabled() -> bool {
    if nsh_core::prelude::try_global::<()>().is_none() {
        return false;
    }
    flag().with_untracked(|flag| flag.0)
}

/// Reactive accessor for menu items, status widgets and other UI bindings.
pub(crate) fn power_save_mode() -> bool {
    if nsh_core::prelude::try_global::<()>().is_none() {
        return false;
    }
    flag().with(|flag| flag.0)
}

/// Toggle the IDE-wide preference and apply the gate in every open window.
pub(crate) fn set_power_save_mode(value: bool) {
    if enabled() == value {
        return;
    }
    if let Err(error) = super::settings::try_quick_preference(|prefs| {
        prefs.power_save_mode = value;
    }) {
        super::welcome_error(error.to_string());
        return;
    }
    let actual = state().with_untracked(|s| s.preferences.power_save_mode);
    apply_preference(actual);
}

pub(crate) fn toggle_power_save_mode() {
    set_power_save_mode(!enabled());
}

/// Apply a preference change to the current window. Called for the window
/// that wrote the preference and for other windows during settings sync.
pub(crate) fn apply_preference(enabled: bool) {
    set_flag(enabled);
    if enabled {
        requests::suspend_background();
        return;
    }
    crate::plugins::annotations::refresh_all();
    super::lsp::resume_after_power_save();
    super::testing::resume_after_power_save();
    super::tree_view::resume_after_power_save();
    super::project::resume_after_power_save();
    super::native::resume_after_power_save();
    requests::resume_background();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{app_services, set_app_services};
    use crate::store;
    use nsh_base::button;
    use nsh_core::prelude::*;
    use nsh_testing::Headless;
    use open_deveco_core::{AppServices, CoreResult, Diagnostic, LanguageId, LspService};
    use std::{
        path::Path,
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    struct CountingLsp {
        lints: Arc<AtomicUsize>,
        last: Arc<Mutex<String>>,
    }

    impl LspService for CountingLsp {
        fn name(&self) -> &'static str {
            "power-save-counting-lsp"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.to_owned())
        }
        fn lint_document(&self, _: &Path, text: &str) -> CoreResult<Vec<Diagnostic>> {
            self.lints.fetch_add(1, Ordering::SeqCst);
            *self.last.lock().unwrap() = text.to_owned();
            Ok(Vec::new())
        }
    }

    #[component]
    fn PowerSaveTaskHarness() -> impl IntoElement {
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let lints = Arc::new(AtomicUsize::new(0));
        let last = Arc::new(Mutex::new(String::new()));
        let explicit = signal(0usize);
        let original = app_services();
        set_app_services(AppServices {
            lsp: Arc::new(CountingLsp {
                lints: lints.clone(),
                last: last.clone(),
            }),
            ..original.clone()
        });
        let restore = Restore(original);
        nsh_core::element::cleanup(move || drop(restore));

        store::set_power_save_mode(false);
        store::seed_plugin_editor();
        store::state().update(|s| s.preferences.spell_enabled = false);

        let edit = |value: &'static str| move || store::update_active_content(value.into());
        let explicit_for_query = explicit;
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("power.edit-a")
                    .on_press(edit("version-a"))
                    .child(text("Edit A")),
            )
            .child(
                button()
                    .test_id("power.edit-b")
                    .on_press(edit("version-b"))
                    .child(text("Edit B")),
            )
            .child(
                button()
                    .test_id("power.edit-c")
                    .on_press(edit("version-c"))
                    .child(text("Edit C")),
            )
            .child(
                button()
                    .test_id("power.on")
                    .on_press(|| store::set_power_save_mode(true))
                    .child(text("Enable Power Save")),
            )
            .child(
                button()
                    .test_id("power.off")
                    .on_press(|| store::set_power_save_mode(false))
                    .child(text("Disable Power Save")),
            )
            .child(
                button()
                    .test_id("power.explicit")
                    .on_press(move || {
                        requests::Query::SearchText.schedule(
                            move |_, _| Ok(()),
                            move |_| explicit_for_query.update(|count| *count += 1),
                        );
                    })
                    .child(text("Run Explicit Query")),
            )
            .child(text(move || {
                // Read the store so analysis finish and buffer edits repaint
                // this probe alongside the worker-side counters.
                let diagnostics = store::state().with(|s| s.diagnostics.len());
                format!(
                    "lints={} last={} diagnostics={} explicit={} save={}",
                    lints.load(Ordering::SeqCst),
                    last.lock().unwrap(),
                    diagnostics,
                    explicit.get(),
                    store::power_save_mode()
                )
            }))
    }

    #[test]
    fn defers_automatic_analysis_coalesces_latest_document_and_keeps_explicit_queries()
    -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            PowerSaveTaskHarness,
        >()))
        .expect("power save tasks");
        ui.wait_for("lints=0 last= diagnostics=0 explicit=0 save=false")?;

        ui.press("id:power.edit-a")?;
        ui.wait_until("first analysis", Duration::from_secs(5), |screen| {
            screen
                .matches("text:/lints=1 last=version-a diagnostics=0 explicit=0 save=false/")
                .unwrap_or(false)
        })?;

        ui.press("id:power.on")?;
        ui.wait_until("power save enabled", Duration::from_secs(5), |screen| {
            screen.matches("text:/save=true/").unwrap_or(false)
        })?;
        ui.press("id:power.edit-b")?;
        ui.press("id:power.edit-c")?;
        // Explicit searches stay on the immediate path in Power Save Mode.
        ui.press("id:power.explicit")?;
        ui.wait_until("explicit search", Duration::from_secs(5), |screen| {
            screen
                .matches("text:/lints=1 last=version-a diagnostics=0 explicit=1 save=true/")
                .unwrap_or(false)
        })?;
        // Automatic analysis must stay coalesced and deferred while enabled.
        ui.wait(Duration::from_millis(250))?;
        assert!(
            ui.screen()
                .matches("text:/lints=1 last=version-a diagnostics=0 explicit=1 save=true/")
                .unwrap_or(false)
        );

        ui.press("id:power.off")?;
        ui.wait_until(
            "latest document refresh",
            Duration::from_secs(5),
            |screen| {
                screen
                    .matches("text:/lints=2 last=version-c diagnostics=0 explicit=1 save=false/")
                    .unwrap_or(false)
            },
        )?;
        // Only one refresh for the latest document, not one per edit.
        ui.wait(Duration::from_millis(250))?;
        assert!(
            ui.screen()
                .matches("text:/lints=2 last=version-c diagnostics=0 explicit=1 save=false/")
                .unwrap_or(false)
        );
        Ok(())
    }
}
