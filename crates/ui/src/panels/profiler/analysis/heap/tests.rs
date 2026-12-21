use super::*;
use nsh_engine::{EngineConfig, Points, Root, Size};
use open_deveco_core::{HeapClass, ProfileSampleKind};

// Both Cache and a second root refer to Node. Its immediate dominator is
// the root, while its shortest retaining path passes through Cache.
fn report() -> Arc<ProfileReport> {
    let heap = Heap {
        fields: open_deveco_core::HeapEdges {
            offsets: vec![0, 1, 2, 2],
            objects: vec![1, 2],
        }
        .into(),
        references: open_deveco_core::HeapEdges {
            offsets: vec![0, 0, 1, 2],
            objects: vec![0, 1],
        }
        .into(),
        compared: true,
        objects: 3,
        shallow_bytes: 192,
        dominators: vec![
            HeapDominator {
                object_id: 1,
                class_name: "Root".into(),
                children: vec![1, 2],
                retained_bytes: 192,
                ..Default::default()
            },
            HeapDominator {
                object_id: 3,
                class_name: "Cache".into(),
                retainer: Some(0),
                dominator: Some(0),
                distance: Some(1),
                shallow_bytes: 64,
                retained_bytes: 64,
                ..Default::default()
            },
            HeapDominator {
                object_id: 73,
                class_name: "Node".into(),
                retainer: Some(1),
                dominator: Some(0),
                distance: Some(2),
                shallow_bytes: 128,
                retained_bytes: 128,
                ..Default::default()
            },
        ]
        .into(),
        classes: vec![
            HeapClass {
                name: "Cache".into(),
                count: 1,
                shallow_bytes: 64,
                retained_bytes: 64,
                ..Default::default()
            },
            HeapClass {
                name: "Node".into(),
                count: 1,
                shallow_bytes: 128,
                retained_bytes: 128,
                retained_delta: 80,
                shallow_delta: 48,
                ..Default::default()
            },
            HeapClass {
                name: "Released".into(),
                count_delta: -1,
                retained_delta: -16,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    Arc::new(ProfileReport {
        kind: Some(ProfileSampleKind::Heap),
        heap: Some(heap),
        ..Default::default()
    })
}

#[component]
fn SnapshotHarness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    view()
        .size_full()
        .flex_col()
        .child(super::super::report(report(), ProfileSampleKind::Heap))
}

fn harness() -> nsh_testing::Headless {
    nsh_testing::Headless::start(EngineConfig {
        viewport: Size::new(Points(1450.), Points(550.)),
        ..EngineConfig::new(Root::of::<SnapshotHarness>())
    })
    .expect("snapshot harness")
}

#[test]
fn class_expansion_selects_a_real_instance_and_distinguishes_its_paths() -> Result<(), String> {
    let mut app = harness();
    app.wait_for("id:heap-class-1")?;
    let grid_height = |app: &nsh_testing::Headless| -> Result<Points, String> {
        Ok(app
            .screen()
            .layout("id:heap-grid")?
            .unwrap()
            .bounds
            .size
            .height)
    };
    assert!(grid_height(&app)? > px(450.));
    app.set_viewport(Size::new(px(1450.), px(330.)))?;
    assert!(grid_height(&app)? < px(300.));
    app.set_viewport(Size::new(px(1450.), px(550.)))?;
    assert!(!app.screen().matches("id:heap-class-2")?);
    app.press("id:heap-class-1")?;
    app.press("id:heap-object-2")?;
    app.wait_for("Node @73")?;
    app.press("id:heap_view.references")?;
    app.press("id:heap-edge-0")?;
    app.wait_for("Cache @3")?;
    app.press("id:heap_view.fields")?;
    app.press("id:heap-edge-0")?;
    app.wait_for("Node @73")?;
    app.press("id:heap_view.shortest_paths")?;
    app.wait_for("id:heap-path-1")?;
    app.wait_for("id:heap-path-0")?;
    app.press("id:heap_view.dominator_paths")?;
    app.wait_for("id:heap-path-0")?;
    assert!(!app.screen().matches("id:heap-path-1")?);
    app.press("id:heap_view.comparison")?;
    app.wait_for("+80 B")?;
    app.wait_for("-16 B")?;
    let details = app.screen().count("text:128 B")?;
    app.press("id:heap-class-1")?;
    assert_eq!(app.screen().count("text:128 B")?, details + 2);
    app.press("id:heap-object-2")?;
    app.press("id:heap-class-1")?;
    app.wait_for("id:heap-path-0")?;
    app.press("id:heap_view.leaks")?;
    app.wait_for("+80 B")?;
    app.press("id:heap-class-1")?;
    assert_eq!(app.screen().count("text:128 B")?, details + 2);
    assert!(!app.screen().matches("id:heap-class-2")?);
    app.set_viewport(Size::new(px(385.), px(620.)))?;
    assert!(grid_height(&app)? > px(500.));
    app.wait_for("id:heap-path-0")?;
    Ok(())
}

#[test]
fn graph_search_uses_snapshot_ids_and_supports_case_matching() -> Result<(), String> {
    let mut app = harness();
    app.wait_for("id:heap_view.graph")?;
    app.press("id:heap_view.graph")?;
    app.press("id:heap-object-0")?;
    assert!(!app.screen().matches("id:heap-object-2")?);
    app.type_text("id:heap-search", "@73")?;
    app.wait_for("id:heap-object-2")?;
    assert!(!app.screen().matches("id:heap-object-1")?);
    app.press("Clear search")?;
    app.type_text("id:heap-search", "node")?;
    app.wait_for("id:heap-object-2")?;
    app.press("id:heap-case")?;
    assert!(!app.screen().matches("id:heap-object-2")?);
    app.press("Clear search")?;
    app.type_text("id:heap-search", "Node")?;
    app.wait_for("id:heap-object-2")?;
    Ok(())
}
