//! Only Welcome can apply a reviewed, portable subset of shared preferences.
use super::*;
use open_deveco_core::PortableIdeSettings;
use std::cell::Cell;

fn review_current(expected: &PortableIdeSettings) -> bool {
    let blocked = Cell::new(show_settings_modal());
    crate::projects::other_windows(|| blocked.set(blocked.get() || show_settings_modal()));
    current_screen() == AppScreen::Welcome
        && !blocked.get()
        && PortableIdeSettings::from(&preferences()) == *expected
}

pub(crate) fn apply_settings(
    expected: &PortableIdeSettings,
    selected: &PortableIdeSettings,
) -> Result<(), String> {
    if !review_current(expected) {
        return Err(nsh_core::t!("ide_maintenance.stale"));
    }
    // Re-read the persisted preferences as the base. This preserves private
    // fields that were changed outside the preview, e.g. project bindings, and
    // refuses to overwrite a configuration that failed to load at startup.
    let project = app_services().project;
    let mut saved = project.load_preferences().map_err(|err| err.to_string())?;
    if PortableIdeSettings::from(&saved) != *expected {
        return Err(nsh_core::t!("ide_maintenance.stale"));
    }
    selected.apply_to(&mut saved);
    if PortableIdeSettings::from(&saved) == *expected {
        return Ok(());
    }
    project
        .save_preferences(&saved)
        .map_err(|err| err.to_string())?;
    state().update(|s| {
        selected.apply_to(&mut s.pref_draft);
        selected.apply_to(&mut s.preferences);
    });
    sync_settings();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn StaleReview() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        let before = PortableIdeSettings::from(&preferences());
        assert!(review_current(&before));
        select_settings_page(SettingsPage::Editor);
        assert!(apply_settings(&before, &before).is_err());
        close_settings_modal();
        state().update(|s| s.preferences.wrap = !s.preferences.wrap);
        assert!(apply_settings(&before, &before).is_err());
        let current = PortableIdeSettings::from(&preferences());
        seed_plugin_editor();
        assert!(apply_settings(&current, &before).is_err());
        text("Review rejected")
    }

    #[test]
    fn stale_import_cannot_overwrite_newer_changes_an_open_draft_or_a_project() -> Result<(), String>
    {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<StaleReview>(),
        ))
        .expect("settings review");
        ui.wait_for("Review rejected")?;
        Ok(())
    }
}
