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
        .child(body())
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
    app.press("id:network-tab-3")?;
    app.wait_for("等待响应")?;
    app.wait_for("15 ms")?;
    app.set_viewport(Size::new(px(360.), px(630.)))?;
    app.wait_for("发送请求")?;
    Ok(())
}
