use super::*;
use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Points, Root, Size};
use open_deveco_core::{BuildTarget, NewProjectConfig, ProjectTemplateKind, ToolchainSettings};
use std::{path::PathBuf, sync::OnceLock};

static FILES: OnceLock<PathBuf> = OnceLock::new();

#[component]
fn Surface() -> impl IntoElement {
    open_deveco_ui::embedded_app(assemble_services(FILES.get().unwrap()))
}

#[test]
fn embedded_surface_opens_a_sandbox_project_and_uses_local_services() -> Result<(), String> {
    let temp = tempfile::tempdir().unwrap();
    let files = temp.path().canonicalize().unwrap();
    FILES.set(files.clone()).unwrap();
    assert!(assemble_services(Path::new("relative")).is_err());
    let services = assemble_services(&files).unwrap();
    let home = services.project.project_directory().unwrap().to_path_buf();
    assert!(home.starts_with(&files));
    assert!(
        services
            .project
            .child_directories(Path::new("relative"))
            .is_err()
    );
    let project = services
        .project
        .create_project(&NewProjectConfig {
            parent_dir: home.clone(),
            project_name: "Atlas".into(),
            bundle_name: "org.example.atlas".into(),
            template: ProjectTemplateKind::EmptyAbility,
            options: Default::default(),
        })
        .unwrap();
    assert_eq!(
        services.project.child_directories(&home).unwrap(),
        vec![project.root.clone()]
    );
    assert!(services.log.log_dir().starts_with(&files));
    let page = project.root.join("entry/src/main/ets/pages/Index.ets");
    let source = "@Entry\n@Component\nstruct Index {\n build() { Column() { Text('Atlas') } }\n}\n";
    services.project.write_project_file(&page, source).unwrap();
    assert_eq!(services.project.read_project_file(&page).unwrap(), source);
    let sdk = files.join("sdk");
    let previewers = sdk.join("tools/previewer");
    std::fs::create_dir_all(&previewers).unwrap();
    std::fs::write(previewers.join("rich_previewer"), b"unavailable").unwrap();
    let settings = ToolchainSettings {
        sdk_path: Some(sdk.to_string_lossy().into_owned()),
        ..Default::default()
    };
    services.lsp.configure_workspace(&project.root, &settings);
    services
        .lsp
        .open_document(&page, LanguageId::ArkTs, source)
        .unwrap();
    assert!(
        !services
            .syntax
            .highlight("arkts", source)
            .unwrap()
            .is_empty()
    );
    assert!(
        !services
            .lsp
            .lint_document(&page, "const broken = ;")
            .unwrap()
            .is_empty()
    );
    let snapshot = services
        .preview
        .render_snapshot(&page, Some(source), &settings)
        .unwrap();
    assert!(snapshot.rich_previewer_path.is_none());
    assert_eq!(snapshot.component_name, "Index");
    assert!(!snapshot.nodes.is_empty());
    assert!(matches!(
        services.build.build(&project.root, BuildTarget::Hap, false),
        Err(CoreError::NotImplemented(_))
    ));
    assert!(matches!(
        services.sdk.scan_installed_versions(&sdk),
        Err(CoreError::NotImplemented(_))
    ));
    assert!(services.device.list_devices().unwrap().is_empty());
    assert!(matches!(
        services.terminal.open_session(&project.root, None, 80, 24),
        Err(CoreError::NotImplemented(_))
    ));

    let mut config = EngineConfig::new(Root::of::<Surface>());
    config.viewport = Size::new(Points(1280.), Points(800.));
    let mut ui = nsh_testing::Headless::start(config).unwrap();
    ui.wait_for("新建项目")?;
    ui.press("新建项目")?;
    ui.wait_for("Empty Ability (ArkTS)")?;
    ui.press("取消")?;
    ui.wait_for("打开项目")?;
    ui.press("打开项目")?;
    ui.wait_for("id:folder-select:Atlas")?;
    ui.press("id:folder-select:Atlas")?;
    ui.press("id:folder-confirm")?;
    ui.wait_for("id:project-node:")?;
    ui.wait_for("Index.ets")?;
    assert_eq!(
        services.project.list_recent_projects().unwrap()[0].root,
        project.root
    );
    Ok(())
}
