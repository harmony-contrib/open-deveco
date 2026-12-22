use super::*;
use crate::services::set_app_services;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, DEBUG_FILES_ROOT as ROOT, DebugFiles, DeviceInfo, ProjectInfo,
};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

#[derive(Default, Clone)]
struct Fixture(Arc<Mutex<Vec<String>>>);
impl Fixture {
    fn record(&self, text: String) {
        self.0.lock().unwrap().push(text);
    }
}
impl DeviceService for Fixture {
    fn name(&self) -> &'static str {
        "file-fixture"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(vec![DeviceInfo {
            id: "usb-1".into(),
            name: "Phone".into(),
            is_emulator: false,
            state: DeviceState::Online,
        }])
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        unreachable!()
    }
    fn list_device_files(&self, id: &str, path: &str) -> CoreResult<Vec<Entry>> {
        assert_eq!((id, path), ("usb-1", "/"));
        self.record("normal".into());
        Ok(vec![entry("public", true)])
    }
    fn prepare_device_download(
        &self,
        id: &str,
        bundle: Option<&str>,
        _: &[Entry],
        _: &Path,
        _: &open_deveco_core::TaskContext,
    ) -> CoreResult<Arc<dyn DeviceDownload>> {
        assert_eq!(id, "usb-1");
        Ok(Arc::new(Pending {
            fixture: self.clone(),
            paths: vec!["saved/info.txt".into()],
            can_replace: bundle == Some("org.test"),
        }))
    }
    fn open_debug_files(
        &self,
        id: &str,
        bundle: &str,
        _: &open_deveco_core::TaskContext,
    ) -> CoreResult<Arc<dyn DebugFiles>> {
        assert_eq!((id, bundle), ("usb-1", "org.test"));
        Ok(Arc::new(self.clone()))
    }
}

struct Pending {
    fixture: Fixture,
    paths: Vec<PathBuf>,
    can_replace: bool,
}
impl DeviceDownload for Pending {
    fn conflicts(&self) -> &[PathBuf] {
        &self.paths
    }
    fn can_replace(&self) -> bool {
        self.can_replace
    }
    fn save(&self, choice: DownloadChoice) -> CoreResult<open_deveco_core::DownloadResult> {
        self.fixture.record(format!("download {choice:?}"));
        Ok(Default::default())
    }
}

fn entry(path: &str, dir: bool) -> Entry {
    Entry {
        name: path.rsplit('/').next().unwrap().into(),
        path: format!("/{path}"),
        is_dir: dir,
        size: 4,
        modified: "2026-01-01 00:01".into(),
        permissions: if dir { "drwxr-xr-x" } else { "-rw-r--r--" }.into(),
    }
}

impl DebugFiles for Fixture {
    fn list(&self, dir: &str) -> CoreResult<Vec<Entry>> {
        if dir == ROOT {
            let log = self.0.lock().unwrap();
            let mut entries = vec![entry("data/storage/el2/base/info.txt", false)];
            if !log.iter().any(|s| s == "deleted") {
                entries.push(entry("data/storage/el2/base/cache", true));
            }
            Ok(entries)
        } else {
            assert_eq!(dir, format!("{ROOT}/cache"));
            Ok(vec![entry("data/storage/el2/base/cache/a.txt", false)])
        }
    }
    fn preview(&self, path: &str) -> CoreResult<Preview> {
        assert_eq!(path, format!("{ROOT}/info.txt"));
        Ok(Preview::Text("test".into()))
    }
    fn save(&self, path: &str, original: &str, text: &str) -> CoreResult<()> {
        assert_eq!(path, format!("{ROOT}/info.txt"));
        assert_eq!(original, "test");
        self.record(format!("save {text}"));
        Ok(())
    }
    fn chmod(&self, _: &str, mode: u16) -> CoreResult<()> {
        self.record(format!("chmod {mode:o}"));
        Ok(())
    }
    fn delete(&self, path: &str, recursive: bool) -> CoreResult<()> {
        assert_eq!(path, format!("{ROOT}/cache"));
        assert!(recursive);
        self.record("deleted".into());
        Ok(())
    }
    fn version(&self, _: &str) -> CoreResult<Option<String>> {
        Ok(Some("current".into()))
    }
    fn upload(&self, _: &Path, _: &str, replace: Option<&str>) -> CoreResult<()> {
        assert_eq!(replace, Some("current"));
        self.record("replaced".into());
        Ok(())
    }
    fn mkdir(&self, _: &str) -> CoreResult<()> {
        unreachable!()
    }
    fn download(&self, _: &str, _: &Path, _: bool) -> CoreResult<()> {
        unreachable!()
    }
    fn rename(&self, _: &str, _: &str) -> CoreResult<()> {
        unreachable!()
    }
}

fn bundle(name: &str) {
    store::refresh_structure(ProjectInfo {
        name: "Fixture".into(),
        root: store::current_project_root(),
        bundle_name: Some(name.into()),
        arkui_x: None,
        products: vec![],
        modules: vec![],
        build_modes: vec![],
    });
}

#[component]
fn FileHarness() -> impl IntoElement {
    crate::projects::test_scope();
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    bundle("org.test");
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(crate::modals::tests::shortcut_probe())
        .child(
            row()
                .child(primary_button("Switch bundle", || bundle("org.other")))
                .child(primary_button("Simulate download", || {
                    scoped::prepare_download(
                        vec![entry("info.txt", false)],
                        "saved/info.txt".into(),
                    );
                }))
                .child(primary_button("Simulate upload", || {
                    scoped::upload(
                        vec![("info.txt".into(), format!("{ROOT}/info.txt"), false)],
                        ROOT.into(),
                    )
                }))
                .child(text(|| if Files::busy() { "Pending" } else { "Ready" })),
        )
        .child(super::super::files_panel())
}

#[test]
fn scoped_editor_and_file_confirmations_stay_in_the_selected_bundle() -> Result<(), String> {
    let old = app_services();
    let _restore = Restore(old.clone());
    let fixture = Fixture::default();
    set_app_services(AppServices {
        device: Arc::new(fixture.clone()),
        ..old
    });
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<FileHarness>());
    config.viewport = Size::new(px(950.), px(720.));
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.environment.os = nsh_core::platform::Os::MacOs;
    let mut app = Headless::start(config).unwrap();
    let item = "id:files.item-/data/storage/el2/base/info.txt";
    let folder = "id:files.item-/data/storage/el2/base/cache";
    let tick = Duration::from_secs(2);
    app.wait_for("id:files.item-/public")?;
    app.press("Simulate download")?;
    app.wait_for("id:files.skip")?;
    assert!(
        app.screen()
            .accessibility(Some("id:files.apply"))?
            .unwrap()
            .disabled
    );
    app.press_key("escape")?;
    app.wait_for_gone("id:files.apply", tick)?;
    for button in ["id:files.skip", "id:files.keep-both"] {
        app.press("Simulate download")?;
        app.wait_for(button)?;
        app.press(button)?;
        app.wait_for_gone(button, tick)?;
        app.wait_for("Ready")?;
    }
    assert_eq!(
        fixture.0.lock().unwrap().as_slice(),
        ["normal", "download Skip", "download KeepBoth"]
    );
    app.press("id:files.sandbox")?;
    app.wait_for(item)?;
    assert!(
        app.screen()
            .accessibility(Some("id:files.up"))?
            .unwrap()
            .disabled
    );
    app.press("Simulate download")?;
    app.wait_for("id:files.apply")?;
    app.press("id:files.apply")?;
    app.wait_for_gone("id:files.apply", tick)?;
    app.wait_for("Ready")?;
    app.right_click(item)?;
    app.press("Open")?;
    app.wait_for("id:files.editor")?;
    app.clear("id:files.editor")?;
    app.type_text("id:files.editor", "change")?;
    app.press_key("escape")?;
    app.wait_for("id:files.discard")?;
    app.press("id:files.keep")?;
    app.press("id:files.write")?;
    app.wait_for_gone("id:files.editor", tick)?;
    app.wait_for("Ready")?;
    app.press("id:files.chmod")?;
    app.wait_for("id:files.input")?;
    app.clear("id:files.input")?;
    app.type_text("id:files.input", "888")?;
    assert!(
        app.screen()
            .accessibility(Some("id:files.apply"))?
            .unwrap()
            .disabled
    );
    app.clear("id:files.input")?;
    app.type_text("id:files.input", "640")?;
    app.press("id:files.apply")?;
    app.wait_for("Ready")?;
    app.press("Simulate upload")?;
    app.wait_for("Replace these files on the device?")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:files.apply", tick)?;
    app.press("Simulate upload")?;
    app.wait_for("id:files.apply")?;
    app.press("id:files.apply")?;
    app.wait_for("Ready")?;
    app.press(folder)?;
    app.wait_for("id:files.item-/data/storage/el2/base/cache/a.txt")?;
    app.press("id:device_tools.delete")?;
    app.wait_for("Delete the selected items and all folder contents?")?;
    app.press("id:files.apply")?;
    app.wait_for_gone(folder, tick)?;
    app.press("Switch bundle")?;
    app.wait_for_gone(item, tick)?;
    assert_eq!(
        fixture.0.lock().unwrap().as_slice(),
        [
            "normal",
            "download Skip",
            "download KeepBoth",
            "download Replace",
            "save change",
            "chmod 640",
            "replaced",
            "deleted"
        ]
    );
    Ok(())
}
