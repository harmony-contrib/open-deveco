use super::*;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{
    ModuleInfo, ModuleKind, ProjectInfo,
    transfer::{ProjectTransfer, TransferConflict, TransferReview},
};
use std::{sync::Arc, time::Duration};

fn start(mode: Mode) {
    let project = ProjectInfo {
        root: "/workspace".into(),
        name: "Workspace".into(),
        bundle_name: None,
        arkui_x: None,
        products: vec![],
        build_modes: vec![],
        modules: vec![ModuleInfo {
            name: "entry".into(),
            root: "/workspace/entry".into(),
            kind: ModuleKind::Entry,
            targets: vec![],
            abilities: vec![],
            device_types: vec![],
        }],
    };
    draft().update(|d| {
        d.context = Some(project);
        d.mode = mode;
        match mode {
            Mode::Module => {
                assert!(!d.show_review_window());
                d.paths.push("/tmp/module.zip".into());
                assert!(d.show_review_window());
            }
            Mode::Scope => {
                let source = std::path::PathBuf::from("/other/AppScope");
                let file = std::path::PathBuf::from("/workspace/AppScope/app.json5");
                d.paths.push(source.clone());
                d.choices = vec![None];
                d.review = Some(Arc::new(TransferReview {
                    request: ProjectTransfer::ImportAppScope { source },
                    revision: String::new(),
                    files: vec![file.clone()],
                    conflicts: vec![TransferConflict {
                        file,
                        key: "/app/bundleName".into(),
                        current: "com.example.old".into(),
                        incoming: "com.example.new".into(),
                    }],
                    capabilities: vec![],
                    archived_outputs: vec![],
                    backup: None,
                    install_dependencies: false,
                    module_name: None,
                }));
            }
            _ => {}
        }
    });
}

#[component]
fn Harness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    view()
        .flex_col()
        .child(primary_button("Open module", || start(Mode::Module)))
        .child(primary_button("Open scope", || start(Mode::Scope)))
        .child(primary_button("Open PCID", || start(Mode::Pcid)))
        .child(text(|| {
            draft().with(|d| format!("Ready {} / {} / {}", d.ready(), d.modules.len(), d.rename))
        }))
        .child(window())
        .child(conflict_window())
}
fn start_harness() -> Headless {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    cfg.viewport = Size::new(px(1120.), px(850.));
    Headless::start(cfg).unwrap()
}
#[test]
fn module_confirmation_is_dismissible_without_side_effects() -> Result<(), String> {
    let mut app = start_harness();
    app.wait_for("Open module")?;
    app.press("Open module")?;
    app.wait_for("id:transfer-module-name")?;
    app.type_text("id:transfer-module-name", "library")?;
    app.wait_for("Ready true / 0 / library")?;
    app.press("No")?;
    app.wait_for_gone("id:transfer-module-name", Duration::from_secs(1))?;
    app.wait_for("Ready false / 0 / ")
}

#[test]
fn product_ids_require_both_modules_and_sources() -> Result<(), String> {
    let mut app = start_harness();
    app.wait_for("Open PCID")?;
    app.press("Open PCID")?;
    app.wait_for("Product Compatibility ID List")?;
    app.wait_for("System Capability List")?;
    app.wait_for("Upload Product Compatibility ID")?;
    app.press("id:transfer-pcid-modules")?;
    app.wait_for("entry")?;
    app.press("All")?;
    app.wait_for("Ready false / 1 / ")?;
    app.press_key("escape")?;
    app.press_key("escape")?;
    app.wait_for_gone("Product Compatibility ID List", Duration::from_secs(1))
}

#[test]
fn unresolved_scope_fields_block_apply_until_a_side_is_chosen() -> Result<(), String> {
    let mut app = start_harness();
    app.wait_for("Open scope")?;
    app.press("Open scope")?;
    app.wait_for("Merge Conflicts")?;
    app.wait_for("Ready false / 0 / ")?;
    app.press("Apply Right Change")?;
    app.wait_for("Ready true / 0 / ")?;
    app.press_key("escape")?;
    app.wait_for_gone("Merge Conflicts", Duration::from_secs(1))
}
