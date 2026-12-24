use super::*;
use crate::controls::secondary_button;
use crate::services::set_app_services;
use nsh_testing::Headless;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Project(Mutex<Vec<(PathBuf, String)>>);

impl ProjectService for Project {
    fn name(&self) -> &'static str {
        "capture-writes"
    }
    fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
        Ok(ProjectInfo {
            arkui_x: None,
            name: "open-deveco".into(),
            root: root.to_path_buf(),
            bundle_name: Some("com.opendeveco.sample".into()),
            modules: Vec::new(),
            products: Vec::new(),
            build_modes: Vec::new(),
        })
    }
    fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
        Ok(Vec::new())
    }
    fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
        Ok(())
    }
    fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
        Ok(Vec::new())
    }
    fn read_project_file(&self, _: &Path) -> CoreResult<String> {
        Ok(String::new())
    }
    fn write_project_file(&self, path: &Path, content: &str) -> CoreResult<()> {
        self.0
            .lock()
            .unwrap()
            .push((path.to_owned(), content.to_owned()));
        Ok(())
    }
    fn editorconfig_for_file(&self, _: &Path, _: &Path) -> EditorConfigOptions {
        EditorConfigOptions {
            indent_size: Some(6),
            ..Default::default()
        }
    }
    fn read_manifest(&self, _: ManifestKind, source: &str) -> CoreResult<serde_json::Value> {
        serde_json::from_str(source).map_err(|e| CoreError::ProcessFailed(e.to_string()))
    }
    fn patch_manifest(
        &self,
        _: ManifestKind,
        _: &str,
        data: &serde_json::Value,
    ) -> CoreResult<String> {
        Ok(data.to_string())
    }
    fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
        Ok(())
    }
    fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
        Ok(Vec::new())
    }
    fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
        Ok(Vec::new())
    }
    fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        Ok(ToolchainSettings::default())
    }
    fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
        Ok(())
    }
    fn load_ui_locale(&self) -> CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
        Ok(())
    }
    fn load_log_level(&self) -> CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
        Ok(())
    }
    fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        Ok(ToolchainSettings::default())
    }
    fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn take_workspace_changed(&self) -> bool {
        false
    }
    fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
        Ok(None)
    }
}

struct Formatter;
impl LspService for Formatter {
    fn name(&self) -> &'static str {
        "split-test"
    }
    fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
        Ok(())
    }
    fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
        Ok(Vec::new())
    }
    fn organize_imports(&self, _: &Path, text: &str) -> CoreResult<String> {
        Ok(text.replace("unused ", ""))
    }
    fn format_document(&self, _: &Path, _: &str) -> CoreResult<String> {
        panic!("Save must pass the project's editorconfig")
    }
    fn format_document_with_options(
        &self,
        _: &Path,
        text: &str,
        options: &EditorConfigOptions,
    ) -> CoreResult<String> {
        Ok(format!("doc{} {text}", options.indent_size.unwrap()))
    }
    fn format_snapshot_with_options(
        &self,
        _: &Path,
        text: &str,
        options: &EditorConfigOptions,
    ) -> CoreResult<String> {
        Ok(format!("snapshot{} {text}", options.indent_size.unwrap()))
    }
}

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

#[component]
fn SplitSave() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    crate::store::seed_plugin_editor_arkts("primary");
    crate::workbench::apply_keymap(Default::default());
    crate::workbench::bind(false);
    state().update(|s| {
        s.project.root = "test".into();
        s.preferences.save_actions.insert(
            s.project.root.clone(),
            SaveActions {
                optimize_imports: true,
                reformat: true,
                ..Default::default()
            },
        );
        s.files[1].content = Some("unused right".into());
        s.files[1].dirty = true;
    });
    view()
        .size_full()
        .flex_col()
        .child(text(|| {
            state().with(|s| {
                format!(
                    "{} / {} dirty {} split {}",
                    s.files[0].content.as_deref().unwrap(),
                    s.files[1].content.as_deref().unwrap(),
                    s.files[1].dirty,
                    !s.groups.focused.is_primary()
                )
            })
        }))
        .child(text(|| format!("Status {}", status_message())))
        .child(
            view()
                .flex_row()
                .child(secondary_button("Split", || {
                    split_tab(1, SplitDirection::Right)
                }))
                .child(secondary_button("Optimize", optimize_imports))
                .child(secondary_button("Save and edit", || {
                    update_active_content("save only this".into());
                    save_active_file();
                    update_active_content("still editing".into());
                }))
                .child(secondary_button("Save and switch", || {
                    save_active_file();
                    select_file(0);
                })),
        )
        .child(crate::editor::editor_pane())
}

#[test]
fn save_guard_recognizes_short_and_empty_revisions_and_retired_documents() {
    for original in [
        SharedString::default(),
        String::new().into(),
        "x".into(),
        String::from("x").into(),
    ] {
        let mut s = IdeState {
            screen: AppScreen::Workspace,
            ..Default::default()
        };
        s.open_tabs.push(0);
        s.files.push(FileEntry {
            full_path: "right.ets".into(),
            path: "right.ets".into(),
            display_name: "right.ets".into(),
            content: Some(original.clone()),
            dirty: true,
            pinned: false,
            language: LanguageId::ArkTs,
        });
        let revision = Revision {
            root: s.project.root.clone(),
            index: 0,
            path: "right.ets".into(),
            text: original,
        };
        assert_eq!(revision.unchanged(&s, true), Some(true));
        s.files[0].content = Some("next".into());
        assert_eq!(revision.unchanged(&s, true), Some(false));
        s.files[0].dirty = false;
        assert_eq!(revision.unchanged(&s, true), None);
        s.files[0].dirty = true;
        s.open_tabs.clear();
        assert_eq!(revision.unchanged(&s, true), None);
        s.open_tabs.push(0);
        s.project.root = s.project.root.join("other");
        assert_eq!(revision.unchanged(&s, true), None);
    }
}

fn capture_writes() -> (Restore, Arc<Project>) {
    let original = app_services();
    let project = Arc::new(Project::default());
    set_app_services(AppServices {
        project: project.clone(),
        lsp: Arc::new(Formatter),
        ..original.clone()
    });
    (Restore(original), project)
}

#[test]
fn split_save_and_optimize_preserve_the_other_file_and_edits_after_save() -> Result<(), String> {
    let (_restore, project) = capture_writes();
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SplitSave>());
    config.viewport = nsh_engine::Size::new(px(1140.), px(680.));
    config.environment.os = nsh_core::platform::Os::Linux;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:workspace-editor")?;
    app.press("Split")?;
    app.wait_for("primary / unused right dirty true split true")?;
    app.press_key("ctrl+s")?;
    app.wait_for("primary / snapshot6 right dirty false split true")?;
    app.press_key("ctrl+z")?;
    app.wait_for("primary / unused right dirty true split true")?;
    app.press("Optimize")?;
    app.wait_for("primary / right dirty true split true")?;
    app.press("Save and edit")?;
    app.wait_for("Status Saved file: inactive.rs")?;
    app.wait_for("primary / still editing dirty true split true")?;
    app.press("Save and switch")?;
    app.wait_for("primary / doc6 still editing dirty false split true")?;
    let writes = project.0.lock().unwrap();
    assert_eq!(
        *writes,
        ["snapshot6 right", "save only this", "doc6 still editing"]
            .map(|text| (PathBuf::from("inactive.rs"), text.to_owned()))
    );
    Ok(())
}

#[component]
fn SplitManifest() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    crate::store::seed_plugin_editor();
    crate::workbench::apply_keymap(Default::default());
    crate::workbench::bind(false);
    state().update(|s| {
        let app = &mut s.files[0];
        app.path = "app.json5".into();
        app.full_path = "app.json5".into();
        app.display_name = app.path.clone();
        app.language = LanguageId::Json5;
        app.content = Some(r#"{"app":{}}"#.into());
    });
    view()
        .size_full()
        .flex_col()
        .child(text(|| {
            format!(
                "Active {:?} source {}",
                EditorTarget::active(),
                crate::plugins::source_open()
            )
        }))
        .child(text(|| {
            format!("Buffers {} / {}", pane_content(false), pane_content(true))
        }))
        .child(secondary_button("Split", || {
            split_tab(1, SplitDirection::Right)
        }))
        .child(crate::editor::editor_pane())
}

#[test]
fn split_save_preserves_an_unapplied_manifest_and_never_searches_hidden_text() -> Result<(), String>
{
    let (_restore, project) = capture_writes();
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SplitManifest>());
    config.viewport = nsh_engine::Size::new(px(1200.), px(780.));
    config.environment.os = nsh_core::platform::Os::Linux;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:manifest-form")?;
    app.press("id:manifest-form")?;
    app.wait_for("Active Primary source false")?;
    app.type_text("id:manifest/app/vendor", "draft")?;
    app.press_key("ctrl+f")?;
    app.wait_for_gone("id:find.query", std::time::Duration::from_secs(1))?;
    app.press("Split")?;
    app.wait_for("Active Split source true")?;
    app.press_key("ctrl+s")?;
    app.wait_for("id:manifest-apply")?;
    app.wait_for(r#"Buffers {"app":{}} / abc"#)?;
    assert_eq!(
        *project.0.lock().unwrap(),
        [(PathBuf::from("inactive.rs"), "abc".to_owned())]
    );
    app.press("id:manifest-apply")?;
    app.wait_for("Active Primary source true")?;
    app.wait_for(r#"Buffers {"app":{"vendor":"draft"}} / abc"#)
}
