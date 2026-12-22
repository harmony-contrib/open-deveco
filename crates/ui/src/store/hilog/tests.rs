use super::*;
use crate::services::set_app_services;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, CoreError, CoreResult, DeviceInfo, DeviceProcessInfo, DeviceService,
};
use std::time::Duration;

fn record(pid: u32, msg: &str) -> HiLogRecord {
    HiLogEntry {
        raw: msg.to_owned(),
        message: msg.to_owned(),
        tag: "JSApp".into(),
        domain: "A03d00".into(),
        pid,
        tid: 9,
        timestamp: String::new(),
        level: HiLogLevel::Info,
    }
    .into()
}
fn process(pid: u32, name: &str) -> DeviceProcessInfo {
    DeviceProcessInfo {
        pid,
        bundle_name: name.into(),
        user: "test".into(),
    }
}

#[test]
fn bookmarks_and_regex_stay_on_source_rows_when_a_large_buffer_rotates() {
    let mut rows = Rows::default();
    let mut f = Filters::default();
    rows.push(
        (1..=50_000).map(|id| record(id, &format!("event{id}"))),
        50_000,
        &f,
    );
    assert_eq!(rows.len(), 50_000);
    let seq = rows.at(49_998).unwrap().seq;
    rows.bookmark(seq, &f);
    rows.push([record(50_001, "tail")], 50_000, &f);
    assert_eq!(rows.at(0).unwrap().record.entry.pid, 2);
    assert!(rows.at(49_997).unwrap().marked);
    f.marked = true;
    f.criteria.regex = true;
    f.criteria.query = "event[0-9]+".into();
    f.criteria.tag = "Other, jsAPP".into();
    f.criteria.domain = "A03D00".into();
    f.criteria.highlight = "EVENT".into();
    f.compile();
    rows.refresh(&f);
    assert_eq!(rows.len(), 1);
    assert_eq!(f.hit(&rows.at(0).unwrap().display()), Some(4..9));
    rows.bookmark(seq, &f);
    assert_eq!(rows.len(), 0);
    f.criteria.query = "[".into();
    f.compile();
    assert!(f.invalid());
    rows.clear();
    rows.push([record(2, "another")], 1, &Filters::default());
    rows.bookmark(seq, &Filters::default());
    assert!(!rows.at(0).unwrap().marked);
}

#[test]
fn pid_reuse_preserves_exited_process_and_applies_exclusions_per_tab() {
    let mut hub = Hub::default();
    let first = hub.current_mut();
    first.select_device("phone");
    first
        .rows
        .processes(vec![process(42, "com.sample:ability")], &first.filters);
    first
        .rows
        .push([record(42, "before")], 5000, &first.filters);
    first.rows.processes(vec![], &first.filters);
    first
        .rows
        .processes(vec![process(42, "hdcd")], &first.filters);
    first.rows.push([record(42, "after")], 5000, &first.filters);
    let previous = Process::Pid(42, "com.sample:ability".into());
    assert!(first.rows.choices().contains(&(previous.clone(), true)));
    first.filters.process = previous;
    first.rows.refresh(&first.filters);
    assert_eq!(first.rows.len(), 1);
    assert_eq!(first.rows.at(0).unwrap().record.entry.message, "before");
    first.filters.process = Process::Package("com.sample".into());
    first.filters.criteria.query = "before -tag:Other,Verbose".into();
    first.filters.compile();
    first.rows.refresh(&first.filters);
    assert_eq!(first.rows.len(), 1);
    first.filters.criteria.query = "before -tag:jsapp".into();
    first.filters.compile();
    first.rows.refresh(&first.filters);
    assert_eq!(first.rows.len(), 0);
    let second = hub.add(HiLogOptions::default());
    second.select_device("tablet");
    second
        .rows
        .push([record(42, "before")], 5000, &second.filters);
    assert_eq!(second.rows.len(), 1);
    let id = second.id;
    let generation = second.generation;
    second.select_device("other");
    assert!(hub.find(id, generation).is_none());
    hub.remove(id);
    assert_eq!(hub.current().device.as_deref(), Some("phone"));
    assert_eq!(hub.current().rows.len(), 0);
    assert!(hub.find(id, generation + 1).is_none());
}

#[test]
fn json_and_stack_actions_never_rewrite_original_lines_or_mix_processes() {
    let mut rows = Rows::default();
    let f = Filters::default();
    let raw = r#"{"count":2}"#;
    rows.push(
        [
            record(7, raw),
            record(7, "at render (src/App.ets:5:1)"),
            record(8, "at start (Main.ts:3:4)"),
        ],
        10,
        &f,
    );
    let seq = rows.at(0).unwrap().seq;
    rows.json(seq);
    assert!(rows.at(0).unwrap().display().contains('\n'));
    assert_eq!(rows.at(0).unwrap().record.entry.raw, raw);
    assert!(rows.stack(seq).contains("src/App.ets:5:1"));
    assert!(!rows.stack(seq).contains("Main.ts"));
    rows.json(seq);
    assert_eq!(rows.at(0).unwrap().display().as_str(), raw);
}

struct FakeStream(Mutex<Vec<HiLogRecord>>);
impl HiLogSession for FakeStream {
    fn drain(&self) -> CoreResult<Vec<HiLogRecord>> {
        Ok(std::mem::take(&mut *self.0.lock().unwrap()))
    }
}
#[derive(Default)]
struct Device {
    captured: Mutex<Vec<String>>,
    cleared: Mutex<Vec<String>>,
}
impl DeviceService for Device {
    fn name(&self) -> &'static str {
        "test_hilog"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(["a", "b"]
            .map(|id| DeviceInfo {
                id: id.into(),
                name: "Phone".into(),
                state: DeviceState::Online,
                is_emulator: false,
            })
            .to_vec())
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        unreachable!()
    }
    fn supports_hilog_sessions(&self) -> bool {
        true
    }
    fn open_hilog(&self, device: &str, _: HiLogOptions) -> CoreResult<Box<dyn HiLogSession>> {
        self.captured.lock().unwrap().push(device.into());
        Ok(Box::new(FakeStream(Mutex::new(vec![
            record(1, &format!("output-{device}")),
            record(2, "system"),
        ]))))
    }
    fn list_hilog_processes(&self, _: &str) -> CoreResult<Vec<DeviceProcessInfo>> {
        Ok(vec![process(1, "com.harmony.sample"), process(2, "hdcd")])
    }
    fn clear_device_hilog(&self, device: &str) -> CoreResult<()> {
        self.cleared.lock().unwrap().push(device.into());
        Err(CoreError::ProcessFailed("Permission denied".into()))
    }
}

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

#[component]
fn Harness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::LanguageOption::En);
    crate::plugins::initialize();
    let devices = app_services().device.list_devices().unwrap();
    state().update(|s| {
        s.devices = devices;
        s.selected_device_id = Some("a".into());
    });
    let _poll = set_interval(Duration::from_millis(25), poll_streams);
    view()
        .size_full()
        .flex_col()
        .child(crate::panels::hilog::tabs(signal(true)))
        .child(crate::panels::hilog::hilog_panel())
}

#[test]
fn two_device_tabs_keep_independent_output_and_confirm_before_device_clear() -> Result<(), String> {
    let mut services = app_services();
    let _restore = Restore(services.clone());
    let device = Arc::new(Device::default());
    services.device = device.clone();
    set_app_services(services);
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1100.), px(560.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Start HiLog")?;
    app.press("Start HiLog")?;
    app.wait_for("output-a")?;
    app.press("id:hilog.process")?;
    app.wait_for("id:hilog.process.search")?;
    app.type_text("id:hilog.process.search", "hdcd")?;
    app.wait_for("hdcd [2]")?;
    app.press("hdcd [2]")?;
    app.wait_for("system")?;
    app.wait_for_gone("output-a", Duration::from_secs(1))?;
    app.press("id:hilog.add")?;
    app.press("Phone [a]")?;
    app.wait_for("Phone [b]")?;
    app.press("Phone [b]")?;
    // The picker and the toolbar briefly share the selected device label.
    // Wait for the menu-only action to leave before pressing the toolbar.
    app.wait_for_gone("Refresh Devices", Duration::from_secs(1))?;
    app.wait_for("Phone [b]")?;
    app.press("Start HiLog")?;
    app.wait_for("output-b")?;
    app.press("id:hilog.device.clear")?;
    app.wait_for("id:hilog.device.cancel")?;
    app.press("id:hilog.device.cancel")?;
    assert!(device.cleared.lock().unwrap().is_empty());
    app.press("id:hilog.device.clear")?;
    app.press("id:hilog.device.confirm")?;
    app.wait_for(
        &open_deveco_core::CoreError::ProcessFailed("Permission denied".into()).to_string(),
    )?;
    assert_eq!(&*device.cleared.lock().unwrap(), &["b"]);
    app.wait_for("output-b")?;
    app.press("id:hilog.close.2")?;
    app.wait_for("hdcd [2]")?;
    app.wait_for("system")?;
    app.wait_for("Stop HiLog")?;
    assert_eq!(&*device.captured.lock().unwrap(), &["a", "b"]);
    Ok(())
}

#[test]
fn structured_source_link_omits_hilog_columns_and_keeps_multiline_stack_context() {
    let mut tab = Tab::new(1);
    tab.filters.process = Process::Package("com.demo".into());
    let mut head = record(58, "entry/页面.ets:9:3");
    head.entry.timestamp = "01-01 00:00:00.001".into();
    head.process = Some("ProcessName".into());
    head.bundle = Some("com.demo".into());
    tab.rows.push(
        [head, record(0, "at build (Page.ets:12:4)")],
        10,
        &tab.filters,
    );
    assert_eq!(tab.rows.len(), 2);
    let row = tab.rows.at(0).unwrap();
    let rendered = row.display();
    assert_eq!(
        rendered.as_str(),
        "01-01 00:00:00.001 58-9 A03d00/ProcessName/JSApp com.demo I entry/页面.ets:9:3"
    );
    let (span, link) = row.location(&rendered).unwrap();
    assert_eq!(&rendered[span], "entry/页面.ets:9:3");
    assert_eq!(link, Link("entry/页面.ets".into(), 9, 3));
    assert!(tab.rows.stack(row.seq).contains("at build"));
}
