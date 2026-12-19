//! End-to-end NativeCpp template editing. Only the native build needs an SDK.
use open_deveco_core::{
    LanguageBuildRequest, LanguageId, LanguageToolchainService, LspService, NewProjectConfig,
    ProjectService, ProjectTemplateKind, TextEdit, TextPosition, ToolchainSettings,
    cpp::{CppAssistant, CppClassTemplate, CppLanguage, Document, FileKind, Generate},
};
use open_deveco_cpp::CppNdkManager;
use open_deveco_lsp::LspManager;
use open_deveco_project::ProjectManager;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn generate(root: &Path) -> PathBuf {
    let project = ProjectManager::with_db_path(root.join("project.db"))
        .create_project(&NewProjectConfig {
            parent_dir: root.into(),
            project_name: "Quartz".into(),
            bundle_name: "com.example.quartz".into(),
            template: ProjectTemplateKind::NativeCpp,
            options: Default::default(),
        })
        .unwrap();
    let dir = project.root.join("entry/src/main/cpp");
    let targets = CppNdkManager.targets(&project.root, &dir).unwrap();
    assert_eq!(targets.len(), 1);
    CppNdkManager
        .create(
            &project.root,
            &CppClassTemplate {
                directory: dir.clone(),
                name: "Point".into(),
                namespace: "math::geometry".into(),
                kind: FileKind::Class,
                source: "cpp".into(),
                header: "h".into(),
                header_only: false,
                pragma_once: false,
                targets,
            },
        )
        .unwrap();
    assert!(
        fs::read_to_string(dir.join("CMakeLists.txt"))
            .unwrap()
            .contains("napi_init.cpp Point.cpp")
    );
    let h = dir.join("Point.h");
    let cpp = dir.join("Point.cpp");
    let mut header = fs::read_to_string(&h).unwrap().replace(
        "class Point {",
        "class Point {\n    double x;\n    double y;",
    );
    let mut source = fs::read_to_string(&cpp).unwrap();
    let lsp = LspManager::new();
    for action in [Generate::Constructor, Generate::GetterSetter] {
        let edits = lsp
            .generate(
                Document {
                    path: &h,
                    text: &header,
                },
                Some(Document {
                    path: &cpp,
                    text: &source,
                }),
                TextPosition::default(),
                action,
                &["x".into(), "y".into()],
            )
            .unwrap();
        header = TextEdit::apply_all(&header, &edits.file_edits[0].edits).unwrap();
        source = TextEdit::apply_all(&source, &edits.file_edits[1].edits).unwrap();
    }
    fs::write(&h, &header).unwrap();
    fs::write(&cpp, &source).unwrap();
    let files = [cpp.clone(), h.clone()];
    assert_eq!(
        lsp.counterpart(&dir, &h, &files, &[]).unwrap(),
        Some(cpp.clone())
    );
    assert_eq!(
        lsp.counterpart(&dir, &cpp, &files, &[]).unwrap(),
        Some(h.clone())
    );
    assert_eq!(
        lsp.include_hierarchy(&dir, &h, &files, &[], true)
            .unwrap()
            .children[0]
            .path,
        cpp
    );
    dir
}

#[test]
fn cpp_template_workflow() {
    let tmp = tempfile::tempdir().unwrap();
    generate(&tmp.path().canonicalize().unwrap());
}

#[test]
#[ignore = "requires OHOS_SDK_ROOT with the native SDK"]
fn cpp_template_build_and_refresh() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = generate(&tmp.path().canonicalize().unwrap());
    let settings = ToolchainSettings {
        sdk_path: Some(std::env::var("OHOS_SDK_ROOT").unwrap()),
        ..Default::default()
    };
    let mut job = LanguageBuildRequest {
        root: &dir,
        toolchain: &settings,
        cancel: &Default::default(),
        output: &mut |line| eprintln!("{line}"),
    };
    assert!(CppNdkManager.refresh(&mut job).unwrap().success);
    let database = dir.join("build/ohos-cpp/compile_commands.json");
    assert!(fs::read_to_string(database).unwrap().contains("Point.cpp"));
    let build = CppNdkManager.run_build(&mut job).unwrap();
    assert!(build.success);
    assert!(build.artifacts.iter().any(|p| p.ends_with("libentry.so")));
    let lsp = LspManager::new();
    let h = dir.join("Point.h");
    let cpp = dir.join("Point.cpp");
    lsp.configure_workspace(&dir, &settings);
    lsp.open_document(&h, LanguageId::Cpp, &fs::read_to_string(&h).unwrap())
        .unwrap();
    lsp.prepare_native(&dir, &[LanguageId::Cpp], true);
    assert_eq!(
        lsp.counterpart(&dir, &h, &[h.clone(), cpp.clone()], &[])
            .unwrap(),
        Some(cpp)
    );
    lsp.close_document(&h).unwrap();
}
