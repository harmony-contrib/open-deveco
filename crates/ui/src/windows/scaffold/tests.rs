use super::*;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{ModuleInfo, ModuleTargetInfo, ProductInfo};
use std::time::Duration;

fn project() -> ProjectInfo {
    ProjectInfo {
        name: "demo".into(),
        root: "/project".into(),
        bundle_name: None,
        products: ["free", "pro"]
            .into_iter()
            .map(|name| ProductInfo {
                name: name.into(),
                ..Default::default()
            })
            .collect(),
        build_modes: vec![],
        modules: vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: "/project/entry".into(),
            targets: vec![ModuleTargetInfo {
                name: "default".into(),
                apply_to_products: vec![],
            }],
            abilities: vec![],
            device_types: vec![],
        }],
    }
}

fn start(kind: Kind) {
    draft().set(Draft::start(
        kind,
        project(),
        Path::new("/project/entry/src/main/ets/shop"),
        "entry",
        true,
    ));
}

#[component]
fn Harness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::ZhCn);
    view()
        .flex_col()
        .child(primary_button("Module", || start(Kind::Module)))
        .child(primary_button("Page", || start(Kind::Page)))
        .child(primary_button("Widget", || start(Kind::DynamicWidget)))
        .child(module_window())
        .child(source_window())
}

fn start_harness() -> Headless {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1080.), px(760.));
    Headless::start(config).unwrap()
}

#[test]
fn module_wizard_keeps_edits_between_steps_and_supports_har_search() -> Result<(), String> {
    let mut app = start_harness();
    app.wait_for("Module")?;
    app.press("Module")?;
    app.wait_for("id:scaffold-search")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("id:scaffold.module_name")?;
    app.clear("id:scaffold.module_name")?;
    app.type_text("id:scaffold.module_name", "entry")?;
    app.wait_for("同名模块已存在。")?;
    app.clear("id:scaffold.module_name")?;
    app.type_text("id:scaffold.module_name", "shop")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("ShopAbility")?;
    app.press("上一步")?;
    app.wait_for("shop")?;
    app.press("上一步")?;
    app.type_text("id:scaffold-search", "HAR")?;
    app.wait_for("id:scaffold.static")?;
    app.wait_for_gone("id:scaffold.shared", Duration::from_secs(1))?;
    app.press("id:scaffold-advance")?;
    app.wait_for("完成")?;
    app.wait_for("library")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:scaffold.module_name", Duration::from_secs(1))
}

#[test]
fn source_wizard_previews_tree_directory_and_cancels_cleanly() -> Result<(), String> {
    let mut app = start_harness();
    app.wait_for("Page")?;
    app.press("Page")?;
    app.wait_for("id:run_config.name")?;
    app.type_text("id:run_config.name", "Cart")?;
    app.wait_for("entry/src/main/ets/shop/Cart.ets")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:run_config.name", Duration::from_secs(1))
}

#[test]
fn module_request_keeps_entry_type_product_filter_and_export_choice() {
    let mut d = Draft::start(
        Kind::Module,
        project(),
        Path::new("/project/libs"),
        "entry",
        true,
    );
    assert!(!d.entry);
    d.products.remove(0);
    d.exported = false;
    let Request::Module(c) = d.request() else {
        panic!()
    };
    assert_eq!(c.template, ModuleTemplate::FeatureAbility);
    assert_eq!(c.products, ["pro"]);
    assert_eq!(c.directory, Path::new("libs"));
    assert!(!c.exported);
}

#[test]
fn widget_wizard_filters_templates_and_keeps_sizes_between_steps() -> Result<(), String> {
    let mut app = start_harness();
    app.wait_for("Widget")?;
    app.press("Widget")?;
    app.wait_for("id:widget.hello")?;
    app.type_text("id:scaffold-search", "list")?;
    app.wait_for_gone("id:widget.hello", Duration::from_secs(1))?;
    app.press("id:widget.list")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("id:widget.name")?;
    app.press("2*4")?;
    app.press("2*2")?;
    app.press("上一步")?;
    app.wait_for("id:widget.list")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("id:widget-default")?;
    app.press("取消")?;
    app.wait_for_gone("id:widget.name", Duration::from_secs(1))
}

#[test]
fn widget_configuration_tracks_a_supported_default_and_module_provider() {
    let mut d = Draft {
        kind: Kind::StaticWidget,
        module: "entry".into(),
        ..Default::default()
    };
    d.init_widget("Daily news".to_owned());
    d.step = Step::Source;
    d.dimension("2*2", false);
    assert_eq!(d.error_key(), Some("widget.need_size"));
    d.dimension("6*4", true);
    let Request::Widget(c) = d.request() else {
        panic!("Expected widget")
    };
    assert_eq!(c.ability, "EntryFormAbility");
    assert_eq!(c.default_dimension, "6*4");
    assert_eq!(c.dimensions, ["6*4"]);
    assert!(!c.dynamic);
}
