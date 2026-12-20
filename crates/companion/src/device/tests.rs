use super::*;

fn launch() -> LaunchConfig {
    LaunchConfig {
        device_id: "test-id".into(),
        bundle_name: "example.app".into(),
        ability_name: "EntryAbility".into(),
        module_name: Some("entry".into()),
        debug_mode: true,
        launch_args: vec!["-R".into()],
        ..Default::default()
    }
}

#[test]
fn device_requests_do_not_accept_commands_or_toolchain_overrides() {
    let mut value = serde_json::to_value(Request::Launch(launch())).unwrap();
    let Request::Launch(config) = serde_json::from_value(value.clone()).unwrap() else {
        panic!()
    };
    assert_eq!(config, launch());
    value["hdc_path"] = "/tmp/program".into();
    assert!(serde_json::from_value::<Request>(value).is_err());
    assert!(serde_json::from_str::<Request>(r#"{"action":"shell","command":"example"}"#).is_err());
    for id in ["", "-t", "one two", "id\n"] {
        assert!(target(id).is_err());
    }
    let mut config = launch();
    config.launch_args.push("bad\nvalue".into());
    assert!(validate_launch(&config).is_err());
}

#[cfg(feature = "server")]
mod node {
    use super::*;
    use open_deveco_core::{DeviceState, HiLogLevel};
    use serde_json::Value;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    };

    #[derive(Default)]
    struct Device {
        actions: Mutex<Vec<String>>,
        pid: AtomicU32,
    }

    impl Device {
        fn record(&self, action: &str) {
            self.actions.lock().unwrap().push(action.into());
        }
    }

    impl DeviceService for Device {
        fn name(&self) -> &'static str {
            "mock"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(vec![DeviceInfo {
                id: "test-id".into(),
                name: "Test".into(),
                is_emulator: true,
                state: DeviceState::Online,
            }])
        }
        fn install_package(&self, _: &str, path: &Path) -> CoreResult<()> {
            assert_eq!(std::fs::read(path).unwrap(), b"original");
            self.record("install");
            Ok(())
        }
        fn launch_ability(&self, config: &LaunchConfig) -> CoreResult<String> {
            assert_eq!(config, &launch());
            self.record("start");
            Ok("ok".into())
        }
        fn resolve_pid(&self, _: &str, _: &str) -> CoreResult<Option<u32>> {
            Ok(Some(self.pid.load(Ordering::Relaxed)))
        }
        fn force_stop_bundle(&self, _: &str, _: &str) -> CoreResult<()> {
            self.record("stop");
            Ok(())
        }
        fn start_hilog(&self, _: &str, filter: Option<&str>) -> CoreResult<()> {
            self.record(filter.unwrap_or("all"));
            Ok(())
        }
        fn drain_hilog(&self) -> Vec<HiLogEntry> {
            vec![HiLogEntry {
                timestamp: "12:34".into(),
                pid: 11,
                tid: 12,
                level: HiLogLevel::Warn,
                domain: "D".into(),
                tag: "Test".into(),
                message: "line".into(),
                raw: "full line".into(),
            }]
        }
        fn stop_hilog(&self) -> CoreResult<()> {
            self.record("log stop");
            Ok(())
        }
    }

    fn fixture<'a>(
        node: &'a NodeDevices,
        device: Arc<Device>,
        root: &'a Path,
    ) -> impl Fn(Request) -> CoreResult<Value> + 'a {
        let service: Arc<dyn DeviceService> = device;
        move |req| node.dispatch(&service, req, |path| crate::join(root, path))
    }

    #[test]
    fn install_verifies_scope_and_bytes_before_touching_a_device() {
        let root = tempfile::tempdir().unwrap();
        let node = NodeDevices::default();
        let device = Arc::new(Device::default());
        let send = fixture(&node, device.clone(), root.path());
        let path = root.path().join("entry.hap");
        std::fs::write(&path, b"original").unwrap();
        assert!(artifact(&path, true).is_err());
        let hash = artifact(&path, false).unwrap();
        let pkg = |name: &str| Package {
            path: name.into(),
            sha256: hash,
        };
        let install = |name| Request::Install {
            device: "test-id".into(),
            packages: vec![pkg(name)],
            replace: true,
            flags: vec![],
        };
        assert_eq!(
            send(Request::HasPackage {
                package: pkg("entry.hap"),
                patch: false
            })
            .unwrap(),
            true
        );
        assert!(send(install("../entry.hap")).is_err());
        send(install("entry.hap")).unwrap();
        std::fs::write(&path, b"modified").unwrap();
        assert_eq!(
            send(Request::HasPackage {
                package: pkg("entry.hap"),
                patch: false
            })
            .unwrap(),
            false
        );
        assert!(send(install("entry.hap")).is_err());
        assert_eq!(*device.actions.lock().unwrap(), ["install"]);
    }

    #[test]
    fn stop_only_targets_a_process_started_by_this_pair() {
        let node = NodeDevices::default();
        let device = Arc::new(Device::default());
        let send = fixture(&node, device.clone(), Path::new("/work"));
        let stop = || Request::Stop {
            device: "test-id".into(),
            bundle: "example.app".into(),
        };
        let pid = || Request::Pid {
            device: "test-id".into(),
            bundle: "example.app".into(),
        };
        device.pid.store(23, Ordering::Relaxed);
        assert_eq!(send(pid()).unwrap(), 23);
        assert!(send(stop()).is_err());
        send(Request::Launch(launch())).unwrap();
        assert_eq!(send(pid()).unwrap(), 23);
        device.pid.store(44, Ordering::Relaxed);
        assert_eq!(send(pid()).unwrap(), 44);
        assert!(send(stop()).is_err());
        // Even reuse of the original PID cannot revive a revoked launch.
        device.pid.store(23, Ordering::Relaxed);
        assert!(send(stop()).is_err());
        device.pid.store(44, Ordering::Relaxed);
        send(Request::Launch(launch())).unwrap();
        assert_eq!(send(pid()).unwrap(), 44);
        send(stop()).unwrap();
        assert!(send(stop()).is_err());
        assert_eq!(*device.actions.lock().unwrap(), ["start", "start", "stop"]);
    }

    #[test]
    fn replaced_stream_rejects_stale_poll_and_stop_then_closes_on_disconnect() {
        let device = Arc::new(Device::default());
        {
            let node = NodeDevices::default();
            let send = fixture(&node, device.clone(), Path::new("/work"));
            let start = |tag: &str| Request::StartLog {
                device: "test-id".into(),
                filter: Some(tag.into()),
            };
            let poll = |id| -> Batch {
                serde_json::from_value(send(Request::Poll { stream: Some(id) }).unwrap()).unwrap()
            };
            assert!(send(start("-bad")).is_err());
            let old = send(start("App")).unwrap().as_u64().unwrap();
            let current = send(start("Debug")).unwrap().as_u64().unwrap();
            assert!(poll(old).logs.is_empty());
            send(Request::StopLog { stream: old }).unwrap();
            let entries = poll(current).logs;
            assert_eq!(entries[0].raw, "full line");
            assert_eq!(entries[0].level, HiLogLevel::Warn);
        }
        assert_eq!(
            *device.actions.lock().unwrap(),
            ["App", "Debug", "log stop"]
        );
    }
}
