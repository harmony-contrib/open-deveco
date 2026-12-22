//! The library and selected layout are application settings. Applying a
//! snapshot only changes the dock in the window issuing the command.
use super::{app_services, dock, notices, settings, state};
use nsh_core::prelude::*;
use open_deveco_core::{
    LayoutDeleteError, LayoutNameError, LayoutRenameError, LayoutSettings, WorkspaceDock,
};

#[derive(Default)]
struct Library(Option<Result<LayoutSettings, String>>);

fn capture() -> WorkspaceDock {
    state().with_untracked(|s| {
        let mut dock = s.dock.snapshot();
        // A named snapshot must not inherit later changes to legacy preferences.
        dock.pins
            .get_or_insert_with(|| settings::inherited_pins(&s.preferences));
        dock
    })
}

pub(crate) fn report(message: String) {
    notices::post(notices::Level::Error, message, None);
}

fn load() -> Result<LayoutSettings, String> {
    app_services()
        .project
        .load_layouts()
        .map(|saved| {
            saved.unwrap_or_else(|| LayoutSettings::new(nsh_core::t!("layouts.custom"), capture()))
        })
        .map_err(|error| format!("{} · {error}", nsh_core::t!("layouts.load_failed")))
}

fn read<T>(get: impl FnOnce(&LayoutSettings) -> T) -> Result<T, String> {
    let library = global::<Library>();
    if library.with_untracked(|s| s.0.is_none()) {
        // Capture the initial Custom in the first project's context. Loading
        // the catalog never replaces a dock restored from a project session.
        let loaded = load();
        if let Err(message) = &loaded {
            report(message.clone());
        }
        library.set(Library(Some(loaded)));
    }
    library.with(
        |s| match s.0.as_ref().expect("initialized layout library") {
            Ok(settings) => Ok(get(settings)),
            Err(message) => Err(message.clone()),
        },
    )
}

#[derive(Default)]
pub(crate) struct Entries {
    pub active: Option<u64>,
    pub names: Vec<(u64, String)>,
}

pub(crate) fn entries() -> Entries {
    read(|s| Entries {
        active: Some(s.active),
        names: s
            .layouts
            .iter()
            .map(|layout| (layout.id, layout.name.clone()))
            .collect(),
    })
    .unwrap_or_default()
}

fn publish(draft: &LayoutSettings) -> Result<(), String> {
    let saved = app_services()
        .project
        .save_layouts(draft)
        .map_err(|error| format!("{} · {error}", nsh_core::t!("layouts.save_failed")))?;
    let library = global::<Library>();
    let Some(saved) = saved else {
        // Another process committed first. Refresh the menu without
        // applying a stale selection or replaying the user's command.
        library.set(Library(Some(Ok(load()?))));
        return Err(nsh_core::t!("layouts.conflict"));
    };
    library.set(Library(Some(Ok(saved))));
    Ok(())
}

pub(crate) fn save_as(name: &str) -> Result<(), String> {
    // Read on submit, not when opening the dialog. Another project window
    // could have added a layout in the meantime.
    let mut draft = read(Clone::clone)?;
    draft.add(name, capture()).map_err(|e| match e {
        LayoutNameError::Empty => nsh_core::t!("layouts.empty"),
        LayoutNameError::Duplicate => nsh_core::t!("layouts.duplicate"),
    })?;
    publish(&draft)
}

fn delete_error(error: LayoutDeleteError) -> String {
    match error {
        LayoutDeleteError::Active => nsh_core::t!("layouts.delete_active"),
        LayoutDeleteError::NotFound => nsh_core::t!("layouts.missing"),
    }
}

pub(crate) fn deletion_name(id: u64) -> Result<String, String> {
    read(|s| s.deletion_target(id).map(|layout| layout.name.clone()))?.map_err(delete_error)
}

pub(crate) fn delete(id: u64, expected: &str) -> Result<(), String> {
    // A dialog can remain open while another project updates the library.
    let mut draft = read(Clone::clone)?;
    if draft.deletion_target(id).map_err(delete_error)?.name != expected {
        return Err(nsh_core::t!("layouts.conflict"));
    }
    draft.delete(id).map_err(delete_error)?;
    publish(&draft)
}

fn rename_error(error: LayoutRenameError) -> String {
    match error {
        LayoutRenameError::Empty => nsh_core::t!("layouts.empty"),
        LayoutRenameError::Duplicate => nsh_core::t!("layouts.duplicate"),
        LayoutRenameError::NotFound => nsh_core::t!("layouts.missing"),
    }
}

pub(crate) fn rename_target(id: u64) -> Result<String, String> {
    read(|s| {
        s.layouts
            .iter()
            .find(|layout| layout.id == id)
            .map(|layout| layout.name.clone())
    })?
    .ok_or_else(|| nsh_core::t!("layouts.missing"))
}

pub(crate) fn rename(id: u64, expected: &str, name: &str) -> Result<(), String> {
    let mut draft = read(Clone::clone)?;
    let current = draft
        .layouts
        .iter()
        .find(|layout| layout.id == id)
        .map(|layout| layout.name.clone())
        .ok_or_else(|| nsh_core::t!("layouts.missing"))?;
    if current != expected {
        return Err(nsh_core::t!("layouts.conflict"));
    }
    let before = draft.clone();
    draft.rename(id, name).map_err(rename_error)?;
    if draft == before {
        return Ok(());
    }
    publish(&draft)
}

/// Overwrite the active named layout's snapshot with the current dock.
pub(crate) fn save_changes() -> Result<(), String> {
    let mut draft = read(Clone::clone)?;
    let dock = capture();
    let active = draft.active;
    let layout = draft
        .layouts
        .iter_mut()
        .find(|layout| layout.id == active)
        .ok_or_else(|| nsh_core::t!("layouts.missing"))?;
    layout.dock = dock;
    publish(&draft)
}

pub(crate) fn save_active() {
    if let Err(error) = save_changes() {
        report(error);
    }
}

fn select(id: Option<u64>) -> Result<(), String> {
    let mut draft = read(Clone::clone)?;
    let previous = draft.active;
    draft.active = id.unwrap_or(previous);
    let dock = if draft.active == 0 {
        let mut dock = dock::Layout::default().snapshot();
        dock.pins = Some(settings::default_stripe_pins().map(str::to_owned).collect());
        dock
    } else {
        draft
            .active_layout()
            .ok_or_else(|| nsh_core::t!("layouts.load_failed"))?
            .dock
            .clone()
    };
    if draft.active != previous {
        publish(&draft)?;
    }
    state().update(|s| s.apply_dock(dock));
    Ok(())
}

pub(crate) fn apply(id: u64) {
    if let Err(error) = select(Some(id)) {
        report(error);
    }
}

pub(crate) fn restore() {
    if let Err(error) = select(None) {
        report(error);
    }
}

pub(crate) fn reset() {
    apply(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{
        self, BottomTab, LeftToolTab, RightPanelTab, SplitDirection,
        dock::{Mode, Slot, Tool},
    };

    #[component]
    fn Conflict() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        store::seed_plugin_editor();
        let mut external = read(Clone::clone).unwrap();
        external.add("External", WorkspaceDock::default()).unwrap();
        let project = app_services().project;
        let saved = project.save_layouts(&external).unwrap().unwrap();
        let dock = capture();
        assert_eq!(
            save_as("Local").unwrap_err(),
            nsh_core::t!("layouts.conflict")
        );
        assert_eq!(capture(), dock);
        assert_eq!(read(Clone::clone).unwrap(), saved);
        assert_eq!(project.load_layouts().unwrap(), Some(saved.clone()));

        // A selection conflict must not move the current workspace either.
        let mut next = saved;
        next.active = 0;
        project.save_layouts(&next).unwrap().unwrap();
        store::toggle_left_sidebar();
        let dock = capture();
        assert_eq!(
            select(Some(1)).unwrap_err(),
            nsh_core::t!("layouts.conflict")
        );
        assert_eq!(capture(), dock);
        assert_eq!(entries().active, Some(0));
        save_as("Local").unwrap();
        let committed = project.load_layouts().unwrap().unwrap();
        assert_eq!(committed.layouts.len(), 3);
        assert_eq!(committed.layouts[1].name, "External");
        assert_eq!(committed.layouts[2].name, "Local");
        assert_eq!(read(Clone::clone).unwrap(), committed);
        text("Layouts refreshed")
    }

    #[test]
    fn named_layouts_conflict_refreshes_the_menu_and_preserves_the_dock() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Conflict>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Layouts refreshed")
    }

    #[component]
    fn Snapshots() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        store::seed_plugin_editor_arkts("draft");
        state().update(|s| {
            s.files[0].dirty = true;
            s.cursor_column = 3;
            s.split_mode = Some(SplitDirection::Right);
            s.split_file_index = Some(1);
            s.split_ratio = Some(0.6);
            s.preferences.pinned_stripe_tools = Some(Default::default());
        });
        let project = Tool::Left(LeftToolTab::Project);
        let preview = Tool::Right(RightPanelTab::Previewer);
        let original = capture();
        assert_eq!(entries().active, Some(1));
        assert!(!store::stripe_tool_pinned(project.key()));
        project.move_to(Slot::RightBottom);
        dock::resize(Slot::RightTop, 390.);
        preview.set_mode(Mode::Float);
        Tool::Bottom(BottomTab::Debug).move_to(Slot::BottomLeft);
        Tool::Bottom(BottomTab::HiLog).move_to(Slot::BottomRight);
        dock::set_split(Slot::BottomLeft, 0.65);
        dock::resize(Slot::BottomLeft, 285.);
        store::toggle_stripe_pin(project.key());
        let saved = capture();
        save_as(" QA ").unwrap();
        assert_eq!(entries().active, Some(2));
        assert!(save_as("QA").is_err());
        assert!(save_as("   ").is_err());
        assert_eq!(entries().names.len(), 2);
        let revision = read(Clone::clone).unwrap().revision;
        assert_eq!(rename_target(2), Ok("QA".into()));
        assert_eq!(rename_target(0), Err(nsh_core::t!("layouts.missing")));
        assert_eq!(
            rename(2, "Old", "Renamed").unwrap_err(),
            nsh_core::t!("layouts.conflict")
        );
        assert_eq!(
            rename(2, "QA", "  ").unwrap_err(),
            nsh_core::t!("layouts.empty")
        );
        assert_eq!(
            rename(2, "QA", "Custom").unwrap_err(),
            nsh_core::t!("layouts.duplicate")
        );
        assert_eq!(rename(2, "QA", " QA ").unwrap(), ());
        assert_eq!(read(Clone::clone).unwrap().revision, revision);
        rename(2, "QA", " Review ").unwrap();
        assert_eq!(
            entries().names,
            [(1, "Custom".into()), (2, "Review".into())]
        );
        assert_eq!(entries().active, Some(2));
        assert_eq!(capture(), saved);
        let committed = app_services().project.load_layouts().unwrap().unwrap();
        assert_eq!(committed.layouts[1].id, 2);
        assert_eq!(committed.layouts[1].name, "Review");
        assert_eq!(committed.layouts[1].dock, saved);
        assert_eq!(committed.active, 2);
        state().update(|s| s.preferences.pinned_stripe_tools = None);
        apply(1);
        assert_eq!(capture(), original);
        assert!(!store::stripe_tool_pinned(project.key()));
        reset();
        assert_eq!(entries().active, Some(0));
        assert!(store::stripe_tool_pinned(project.key()));
        assert_eq!(dock::at(Slot::LeftTop), Some(project));
        apply(2);
        assert_eq!(capture(), saved);
        assert_eq!(preview.mode(), Mode::Float);
        assert_eq!(store::active_bottom_tab(), BottomTab::HiLog);
        assert_eq!(dock::size(Slot::BottomLeft), Some(285.));
        assert_eq!(dock::split(Slot::BottomLeft), 0.65);
        assert_eq!(dock::size(Slot::RightTop), Some(390.));
        project.toggle();
        restore();
        assert_eq!(capture(), saved);
        state().with_untracked(|s| {
            assert_eq!(s.open_tabs, [0, 1]);
            assert_eq!(s.active_file_index, Some(0));
            assert_eq!(s.files[0].content.as_deref(), Some("draft"));
            assert!(s.files[0].dirty);
            assert_eq!(s.cursor_column, 3);
            assert_eq!(s.split_mode, Some(SplitDirection::Right));
            assert_eq!(s.split_file_index, Some(1));
            assert_eq!(s.split_ratio, Some(0.6));
        });

        // The service rejects a malformed candidate before publication.
        let mut invalid = read(Clone::clone).unwrap();
        invalid.active = 99;
        assert!(publish(&invalid).is_err());
        assert_eq!(entries().active, Some(2));
        assert_eq!(capture(), saved);
        // A user-named "Default" remains independent from the built-in action.
        save_as("Default").unwrap();
        assert_ne!(entries().active, Some(0));
        reset();
        assert_eq!(entries().names.len(), 3);
        assert_eq!(entries().active, Some(0));

        // Active layouts cannot be deleted; deleting inactive ones keeps the rest.
        assert_eq!(
            delete(0, "Default").unwrap_err(),
            nsh_core::t!("layouts.missing")
        );
        assert_eq!(deletion_name(3), Ok("Default".into()));
        assert_eq!(
            delete(3, "Old name").unwrap_err(),
            nsh_core::t!("layouts.conflict")
        );
        delete(3, "Default").unwrap();
        assert_eq!(entries().names.len(), 2);
        assert_eq!(entries().active, Some(0));
        apply(2);
        assert_eq!(deletion_name(2), Err(nsh_core::t!("layouts.delete_active")));
        assert_eq!(
            delete(2, "Review").unwrap_err(),
            nsh_core::t!("layouts.delete_active")
        );
        assert_eq!(capture(), saved);
        assert_eq!(entries().names.len(), 2);

        // Concurrent activation in another process rejects stale deletion.
        let mut external = read(Clone::clone).unwrap();
        external.active = 1;
        project_save_external(&external);
        assert_eq!(
            delete(1, "Custom").unwrap_err(),
            nsh_core::t!("layouts.conflict")
        );
        assert_eq!(entries().active, Some(1));
        assert_eq!(
            delete(1, "Custom").unwrap_err(),
            nsh_core::t!("layouts.delete_active")
        );

        // Concurrent renames reject stale drafts, refresh the library and keep the dock.
        let mut external = read(Clone::clone).unwrap();
        external.layouts[0].name = "External".into();
        project_save_external(&external);
        assert_eq!(
            rename(1, "Custom", "Local").unwrap_err(),
            nsh_core::t!("layouts.conflict")
        );
        assert_eq!(entries().names[0], (1, "External".into()));
        assert_eq!(capture(), saved);
        rename(1, "External", "Local").unwrap();
        assert_eq!(entries().names[0], (1, "Local".into()));
        assert_eq!(capture(), saved);
        text("Layouts restored")
    }

    fn project_save_external(settings: &LayoutSettings) {
        app_services()
            .project
            .save_layouts(settings)
            .unwrap()
            .unwrap();
    }

    #[component]
    fn SaveActiveLayout() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        store::seed_plugin_editor_arkts("draft");
        let original = capture();
        save_as("Review").unwrap();
        let project = Tool::Left(LeftToolTab::Project);
        project.move_to(Slot::RightBottom);
        dock::resize(Slot::RightTop, 390.);
        let modified = capture();
        assert_ne!(modified, original);
        save_changes().unwrap();
        assert_eq!(entries().active, Some(2));
        apply(1);
        assert_eq!(capture(), original);
        apply(2);
        assert_eq!(capture(), modified);
        assert_eq!(dock::size(Slot::RightTop), Some(390.));

        // Another process changes the saved snapshot after this window read
        // the library. Saving again reports the conflict, reloads the saved
        // layouts and preserves the dock showing the unsaved change.
        let mut external = read(Clone::clone).unwrap();
        external.layouts[1].dock = original.clone();
        project_save_external(&external);
        state().update(|s| s.preferences.pinned_stripe_tools = Some(Default::default()));
        dock::resize(Slot::RightTop, 455.);
        let attempt = capture();
        assert_ne!(attempt, modified);
        assert_eq!(
            save_changes().unwrap_err(),
            nsh_core::t!("layouts.conflict")
        );
        assert_eq!(entries().active, Some(2));
        assert_eq!(capture(), attempt);
        let refreshed = read(Clone::clone).unwrap();
        assert_eq!(refreshed.layouts[1].dock, original);
        apply(2);
        assert_eq!(capture(), original);
        reset();
        assert_eq!(save_changes().unwrap_err(), nsh_core::t!("layouts.missing"));
        text("Changes saved")
    }

    #[test]
    fn save_changes_updates_active_layout_and_reports_conflicts() -> Result<(), String> {
        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SaveActiveLayout>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Changes saved")
    }

    #[test]
    fn named_layouts_restore_only_the_tool_windows_and_effective_pins() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Snapshots>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Layouts restored")
    }
}
