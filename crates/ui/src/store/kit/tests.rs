use super::*;
use crate::{controls::primary_button, store};
use nsh_testing::Headless;
use open_deveco_core::{FileEdit, TextRange};

#[component]
fn Screen() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    state().update(|s| {
        s.project.root = "workspace".into();
        s.files.push(s.files[1].clone());
        s.open_tabs.push(2);
        for (file, name) in s
            .files
            .iter_mut()
            .zip(["Index.ets", "module.json5", "string.json"])
        {
            file.path = name.into();
            file.display_name = name.into();
            file.full_path = s.project.root.join(name);
        }
    });
    let target = target("Nearby stops".into()).unwrap();
    let mut plan = KitPlan::default();
    let mut files = vec![];
    for (path, content) in &target.open {
        plan.originals.insert(path.clone(), content.clone());
        plan.edit.file_edits.push(FileEdit {
            file: path.clone(),
            edits: vec![TextEdit {
                range: TextRange::default(),
                new_text: "X".into(),
            }],
        });
        files.push((path.display().to_string(), format!("X{content}")));
    }
    let generation = app_services().plugins.catalog().generation;
    state().update(|s| {
        s.kit.pending = Some(Arc::new(Preview {
            plan,
            target,
            files,
            generation,
            name: "Location".into(),
        }))
    });
    view()
        .size_full()
        .flex_col()
        .child(text(|| {
            state().with(|s| {
                let values = s
                    .files
                    .iter()
                    .map(|f| f.content.as_deref().unwrap())
                    .collect::<Vec<_>>()
                    .join(" ");
                format!(
                    "Buffers {values} / {} dirty",
                    s.files.iter().filter(|f| f.dirty).count()
                )
            })
        }))
        .child(text(|| notice().unwrap_or_default()))
        .child(text(store::status_message))
        .child(text(|| format!("Preview open {}", preview().is_some())))
        .child(primary_button("Insert", apply))
        .child(crate::panels::kit::undo_button())
        .child(primary_button("Inspect resource", || {
            state().update(|s| s.active_file_index = Some(2));
            assert!(store::editor_history_available(false));
        }))
        .child(primary_button("Edit resource", || {
            state().update(|s| s.files[2].content = Some("changed".into()))
        }))
}

#[test]
fn preview_and_undo_cover_all_three_buffers() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        Screen,
    >()))
    .unwrap();
    ui.wait_for("Buffers abc abc abc / 0 dirty")?;
    ui.wait_for("Preview open true")?;
    ui.press("Insert")?;
    ui.wait_for("Buffers Xabc Xabc Xabc / 3 dirty")?;
    ui.wait_for("Snippet inserted. Review and save the changed files.")?;
    ui.wait_for("Preview open false")?;
    ui.press("Inspect resource")?;
    ui.press("id:kit-undo")?;
    ui.wait_for("Workspace edit undone")?;
    ui.wait_for("Preview open false")?;
    ui.wait_for("Buffers abc abc abc / 0 dirty")
}

#[test]
fn changing_one_preview_buffer_rejects_the_whole_edit() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        Screen,
    >()))
    .unwrap();
    ui.wait_for("Buffers abc abc abc / 0 dirty")?;
    ui.press("Edit resource")?;
    ui.press("Insert")?;
    ui.wait_for("Files or project changed. Preview again.")?;
    ui.wait_for("Buffers abc abc changed / 0 dirty")
}

#[component]
fn ProjectActions() -> impl IntoElement {
    crate::projects::test_scope();
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    view()
        .size_full()
        .flex_col()
        .child(primary_button("Search", crate::plugins::open_everywhere))
        .child(dynamic(|| {
            if busy() {
                return vec![text("Waiting for preview").into_element()];
            }
            if let Some(message) = notice() {
                return vec![text(SharedString::from(message)).into_element()];
            }
            vec![
                primary_button("Prepare", || prepare(KitSnippet::default(), String::new()))
                    .into_element(),
            ]
        }))
        .child(primary_button("Open SDK", open_partners))
        .child(when(partners, || {
            primary_button("Select dependency", || {
                store::add_partner(&PartnerSdk {
                    name: "Maps".into(),
                    publisher: "Example".into(),
                    package: "@example/maps".into(),
                    version: "1.0.0".into(),
                    registry: Some("https://packages.example.org/ohpm/".into()),
                    category: String::new(),
                    description: String::new(),
                    guide: String::new(),
                    permissions: vec![],
                    compatibility: String::new(),
                    api: String::new(),
                })
            })
        }))
        .child(text(|| {
            format!("OHPM {} / SDK {}", store::show_ohpm_window(), partners())
        }))
        .child(crate::plugins::plugin_window())
}

fn start_project() -> Headless {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ProjectActions>());
    config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
    Headless::start(config).unwrap()
}

#[test]
fn preview_completion_survives_disposal_of_the_snippet_row() -> Result<(), String> {
    let mut ui = start_project();
    ui.wait_for("Prepare")?;
    ui.press("Prepare")?;
    // Fallback services do not plan snippets. An error replaces the spinner.
    ui.wait_for("feature not implemented: Kit applicability")
}

#[test]
fn search_everywhere_opens_the_partner_picker_in_its_project() -> Result<(), String> {
    let mut ui = start_project();
    ui.wait_for("Search")?;
    ui.press("Search")?;
    ui.wait_for("id:workbench.query")?;
    ui.type_text("id:workbench.query", "/partner sdk")?;
    ui.wait_for("Partner SDK")?;
    ui.press("id:workbench.result-0")?;
    ui.wait_for("OHPM false / SDK true")
}

#[test]
fn partner_selection_routes_to_ohpm_after_the_picker_closes() -> Result<(), String> {
    let mut ui = start_project();
    ui.wait_for("Open SDK")?;
    ui.press("Open SDK")?;
    ui.wait_for("Select dependency")?;
    ui.press("Select dependency")?;
    ui.wait_for("OHPM true / SDK false")
}
