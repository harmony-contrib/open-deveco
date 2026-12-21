use super::*;
use nsh_engine::{EngineConfig, Points, Root, Size};
use open_deveco_core::{NetworkPhase, NetworkPhaseKind};

fn request() -> Entry {
    Entry {
        request_id: Some(13),
        method: "POST".into(),
        url: "https://example.test/submit".into(),
        request_headers: "Authorization: •••".into(),
        request_body: "input example".into(),
        ..Entry::default()
    }
}

fn response() -> Entry {
    Entry {
        duration_ms: 18,
        complete: true,
        status: 200,
        response_body: "output example".into(),
        phases: vec![
            NetworkPhase {
                kind: NetworkPhaseKind::Send,
                offset_ms: 0,
                duration_ms: 3,
            },
            NetworkPhase {
                kind: NetworkPhaseKind::Wait,
                offset_ms: 3,
                duration_ms: 15,
            },
        ],
        ..request()
    }
}

#[test]
fn incremental_updates_replace_the_selected_capture_and_clear_wins_over_late_bodies() {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut s = Session {
        cancel: Some(cancel.clone()),
        busy: true,
        ..Default::default()
    };
    s.append(vec![request()]);
    assert!(!failed(&s.events[0]));
    s.selected = Some(s.events[0].clone());
    s.append(vec![response()]);
    assert_eq!(s.events.len(), 1);
    assert!(Arc::ptr_eq(&s.events[0], s.selected.as_ref().unwrap()));
    assert_eq!(s.selected.as_ref().unwrap().status, 200);
    s.clear();
    s.append(vec![response()]);
    assert!(s.events.is_empty());
    s.stop();
    assert!(cancel.load(Ordering::Acquire));
    assert!(!s.busy);
}

#[component]
fn RequestsHarness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::ZhCn);
    super::super::select_kind(super::super::Kind::Network);
    observe_target();
    view()
        .size_full()
        .flex_col()
        .child(
            button()
                .test_id("start-event")
                .on_press(|| session().update(|s| s.append(vec![request()])))
                .child(text("begin")),
        )
        .child(
            button()
                .test_id("finish-event")
                .on_press(|| session().update(|s| s.append(vec![response()])))
                .child(text("finish")),
        )
        .child(
            button()
                .test_id("switch-scene")
                .on_press(|| {
                    use super::super::{Kind, profiler_kind, select_kind};
                    select_kind(if profiler_kind() == Kind::Network {
                        Kind::Frame
                    } else {
                        Kind::Network
                    });
                })
                .child(text("switch")),
        )
        .child(
            when(
                || super::super::profiler_kind() == super::super::Kind::Network,
                body,
            )
            .otherwise(|| {
                use super::super::{Kind, charts};
                use open_deveco_core::{ProfilePoint, ProfileReport};
                let data = ProfileReport {
                    duration_ms: 1000,
                    timeline: vec![
                        ProfilePoint {
                            time_ms: 0.,
                            value: 10.,
                        },
                        ProfilePoint {
                            time_ms: 500.,
                            value: 20.,
                        },
                    ],
                    ..Default::default()
                };
                charts::report(Arc::new(data), Kind::Frame)
            }),
        )
}
#[test]
fn network_source_switch_and_live_request_tabs_track_one_selected_row() -> Result<(), String> {
    let mut app = nsh_testing::Headless::start(EngineConfig {
        viewport: Size::new(Points(920.), Points(540.)),
        ..EngineConfig::new(Root::of::<RequestsHarness>())
    })
    .expect("network panel");
    app.wait_for("id:network-record")?;
    assert!(
        app.screen()
            .accessibility(Some("id:network-record"))?
            .unwrap()
            .disabled
    );
    app.press("id:net_capture.hilog")?;
    app.press("id:net_capture.inspector")?;
    app.press("id:start-event")?;
    app.press("id:network-row-0")?;
    app.wait_for("id:network-tab-1")?;
    app.press("id:network-tab-1")?;
    app.wait_for("input example")?;
    app.press("id:network-tab-2")?;
    app.wait_for("暂无预览")?;
    app.press("id:finish-event")?;
    app.wait_for("output example")?;
    assert!(!app.screen().matches("id:network-row-1")?);
    app.press("id:switch-scene")?;
    app.wait_for("id:profile-timeline-canvas")?;
    app.drag(
        "id:profile-timeline-canvas",
        nsh_core::geometry::point(px(90.), px(0.)),
        Default::default(),
    )?;
    app.wait_for("id:profiler.clear-window")?;
    app.press("id:switch-scene")?;
    app.wait_for("id:network-row-0")?;
    app.wait_for("output example")?;
    app.press("id:network-tab-3")?;
    app.wait_for("等待响应")?;
    app.wait_for("15 ms")?;
    app.set_viewport(Size::new(px(360.), px(630.)))?;
    app.wait_for("发送请求")?;
    Ok(())
}

struct Devices;

impl open_deveco_core::DeviceService for Devices {
    fn name(&self) -> &'static str {
        "profiler-fixture"
    }
    fn list_devices(&self) -> open_deveco_core::CoreResult<Vec<open_deveco_core::DeviceInfo>> {
        use open_deveco_core::{DeviceInfo, DeviceState};
        Ok(["a", "b"]
            .map(|id| DeviceInfo {
                id: id.into(),
                name: id.into(),
                state: DeviceState::Online,
                is_emulator: false,
            })
            .into())
    }
    fn install_package(&self, _: &str, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
        panic!("target changes must not install packages")
    }
}

#[component]
fn NetworkTargetHarness() -> impl IntoElement {
    use open_deveco_core::{DeviceProcessInfo, ProductSigning, SigningSettings};
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::configurations::apply_signing(&SigningSettings {
        products: vec![ProductSigning {
            name: store::configurations::active_product(),
            bundle: "org.product".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    store::discover_devices(Arc::new(Devices), false);
    super::super::select_kind(super::super::Kind::Network);
    view()
        .size_full()
        .flex_col()
        .child(text(|| match target() {
            Some((id, bundle, pid)) => format!("{id}/{bundle}/{}", pid.unwrap_or_default()),
            None => "offline".into(),
        }))
        .child(
            button()
                .test_id("pick")
                .on_press(|| {
                    state().update(|s| {
                        s.bundle = "org.other".into();
                        s.selected = Some((
                            "a".into(),
                            DeviceProcessInfo {
                                pid: 32,
                                bundle_name: s.bundle.clone(),
                                user: "test".into(),
                            },
                        ));
                    })
                })
                .child(text("pick")),
        )
        .child(
            button()
                .test_id("append")
                .on_press(|| session().update(|s| s.append(vec![request()])))
                .child(text("append")),
        )
        .child(
            button()
                .test_id("switch")
                .on_press(|| store::set_run_targets(vec!["b".into()]))
                .child(text("switch")),
        )
        .child(
            button()
                .test_id("disconnect")
                .on_press(|| store::select_device("missing".into()))
                .child(text("disconnect")),
        )
        .child(super::super::body(signal(false)))
}

#[test]
fn switching_devices_releases_the_pid_and_restores_the_current_product() -> Result<(), String> {
    let mut app = nsh_testing::Headless::start(EngineConfig {
        viewport: Size::new(px(1210.), px(740.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<NetworkTargetHarness>())
    })
    .unwrap();
    app.wait_for("a/org.product/0")?;
    app.press("id:pick")?;
    app.wait_for("a/org.other/32")?;
    app.press("id:append")?;
    app.wait_for("id:network-row-0")?;
    app.press("id:switch")?;
    app.wait_for("b/org.product/0")?;
    assert!(!app.screen().matches("id:network-row-0")?);
    for id in ["id:network-record", "id:profiler.create"] {
        assert!(!app.screen().accessibility(Some(id))?.unwrap().disabled);
    }
    app.press("id:disconnect")?;
    app.wait_for("offline")?;
    assert!(
        app.screen()
            .accessibility(Some("id:network-record"))?
            .unwrap()
            .disabled
    );
    Ok(())
}
