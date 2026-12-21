use super::*;
use std::time::{Duration, Instant};

fn spec(image: &EmulatorImageInfo) -> EmulatorSpec {
    EmulatorSpec {
        host_audio: false,
        name: "Atlas".into(),
        provider: EmulatorBackend::OhosQemu,
        version: image.version.clone(),
        api_version: image.api_version,
        arch: image.arch.clone(),
        kind: image.kind.clone(),
        cpu: 4,
        memory_mb: 4096,
        storage_gb: 3,
        width: 800,
        height: 500,
        image: image.installed.clone().unwrap(),
    }
}

fn wait(manager: &Manager, id: &str, expected: EmulatorStatus, seconds: u64) {
    let start = Instant::now();
    loop {
        let d = manager.instance(id).unwrap();
        if d.status == expected {
            return;
        }
        if d.status == EmulatorStatus::Error || start.elapsed().as_secs() >= seconds {
            let log = manager.startup_log(id).unwrap();
            let last = log.lines().rev().take(9).collect::<Vec<_>>();
            panic!("{:?} {}: {last:?}", d.status, d.detail);
        }
        std::thread::sleep(Duration::from_millis(125));
    }
}

#[test]
#[ignore = "Needs an installed ohos-qemu image, QEMU and hdc. Starts an isolated test guest."]
fn local_boot_and_hdc() {
    exercise_local_guest(false);
}
#[test]
#[ignore = "Needs qemu-img, a same-architecture QEMU image, QEMU and hdc"]
fn local_checkpoint_boot() {
    exercise_local_guest(true);
}
fn exercise_local_guest(checkpoint: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let manager = Manager::new(tmp.path().into());
    manager
        .execute(EmulatorCommand::Refresh { online: false })
        .unwrap();
    let scan = manager.inventory();
    eprintln!(
        "{} images, {} external devices",
        scan.images.len(),
        scan.instances.len()
    );
    let prefix = std::env::var_os("OHOS_QEMU_PREFIX").map(PathBuf::from);
    let image = scan
        .images
        .iter()
        .find(|i| {
            i.installed
                .as_ref()
                .is_some_and(|p| prefix.as_ref().is_none_or(|dir| p.starts_with(dir)))
                && matches!(i.kind.as_str(), "phone" | "2in1")
                && i.arch
                    == if cfg!(target_arch = "aarch64") {
                        "arm64"
                    } else {
                        "x86_64"
                    }
        })
        .unwrap();
    let device = spec(image);
    manager
        .execute(EmulatorCommand::Create(device.clone()))
        .unwrap();
    let id = manager
        .inventory()
        .instances
        .into_iter()
        .find(|d| d.spec == device && !scan.instances.iter().any(|old| old.id == d.id))
        .expect("missing new isolated QEMU instance")
        .id;
    assert!(
        tmp.path()
            .join("devices")
            .join(&id)
            .join("device.json")
            .is_file()
    );
    let cold = Instant::now();
    manager
        .execute(EmulatorCommand::Start(id.clone(), true))
        .unwrap();
    wait(&manager, &id, EmulatorStatus::Running, 160);
    let elapsed = cold.elapsed();
    let d = manager.instance(&id).unwrap();
    let target = d.detail;
    assert!(
        crate::hdc::list_devices(&ToolchainSettings::default())
            .unwrap()
            .iter()
            .any(|d| d.id == target)
    );
    let version = runtime::output(
        std::process::Command::new(crate::hdc::resolve_hdc(&ToolchainSettings::default()).unwrap())
            .args([
                "-t",
                &target,
                "shell",
                "param",
                "get",
                "const.ohos.apiversion",
            ]),
    )
    .unwrap();
    eprintln!("Online {target} API {}", version.trim());
    assert_eq!(
        Some(version.trim().parse::<u32>().unwrap()),
        d.spec.api_version
    );
    if checkpoint {
        use open_deveco_core::{EmulatorControl::*, EmulatorSnapshot};
        let caps = manager.capabilities(&id).unwrap();
        eprintln!("Features: {caps:?}");
        assert_eq!(caps.snapshot, EmulatorSnapshot::Empty);
        let hdc = crate::hdc::resolve_hdc(&ToolchainSettings::default()).unwrap();
        let shell = |args: &[&str]| {
            runtime::output(
                std::process::Command::new(&hdc)
                    .args(["-t", &target, "shell"])
                    .args(args),
            )
            .unwrap()
        };
        let boot_id = shell(&["cat", "/proc/sys/kernel/random/boot_id"]);
        assert!(uuid::Uuid::parse_str(boot_id.trim()).is_ok());
        if caps.battery {
            manager.control(&id, SetBattery(67)).unwrap();
            if caps.charging {
                manager.control(&id, SetCharging(false)).unwrap();
                manager.control(&id, SetCharging(true)).unwrap();
            }
            let raw = shell(&["hidumper", "-s", "BatteryService", "-a", "-i"]);
            assert!(raw.lines().any(|s| s.trim() == "capacity: 67"), "{raw}");
        }
        assert!(manager.control(&id, SetBattery(101)).is_err());
        manager.control(&id, SaveSnapshot).unwrap();
        manager.control(&id, SetQuickBoot(true)).unwrap();
        manager.execute(EmulatorCommand::Stop(id.clone())).unwrap();
        let quick = Instant::now();
        manager
            .execute(EmulatorCommand::Start(id.clone(), false))
            .unwrap();
        wait(&manager, &id, EmulatorStatus::Running, 160);
        eprintln!("Cold boot {elapsed:?}, Quick Boot {:?}", quick.elapsed());
        assert_eq!(
            manager.capabilities(&id).unwrap().snapshot,
            EmulatorSnapshot::QuickBoot
        );
        let restored = manager.instance(&id).unwrap().detail;
        let read_boot_id = || {
            runtime::output(std::process::Command::new(&hdc).args([
                "-t",
                &restored,
                "shell",
                "cat",
                "/proc/sys/kernel/random/boot_id",
            ]))
            .unwrap()
        };
        assert_eq!(boot_id, read_boot_id());
        manager.control(&id, SetNetwork(false)).unwrap();
        manager.control(&id, SetNetwork(true)).unwrap();
        manager.control(&id, LoadSnapshot).unwrap();
        assert_eq!(boot_id, read_boot_id());
    }
    manager.shutdown();
    assert_eq!(
        manager.instance(&id).unwrap().status,
        EmulatorStatus::Stopped
    );
    assert!(
        !crate::hdc::list_devices(&ToolchainSettings::default())
            .unwrap()
            .iter()
            .any(|d| d.id == target && d.state == open_deveco_core::DeviceState::Online)
    );
    assert!(std::net::TcpListener::bind(&target).is_ok());
}

fn image(home: &Path) -> PathBuf {
    let dir = home.join("images/v20010101/openharmony-qemu-arm64-arm64_virt-phone");
    fs::create_dir_all(dir.join("images")).unwrap();
    fs::write(
        dir.join("manifest.json"),
        r#"{"guest_arch":"arm64","device_type":"phone"}"#,
    )
    .unwrap();
    for name in [
        "Image",
        "ramdisk.img",
        "updater.img",
        "system.img",
        "vendor.img",
        "sys_prod.img",
        "chip_prod.img",
        "userdata.img",
    ] {
        fs::write(dir.join("images").join(name), "fixture").unwrap();
    }
    dir
}
fn create(manager: &Manager) -> String {
    let dir = image(&manager.root);
    manager
        .execute(EmulatorCommand::Refresh { online: false })
        .unwrap();
    let spec = spec(&images::local(&dir).unwrap());
    manager
        .execute(EmulatorCommand::Create(spec.clone()))
        .unwrap();
    assert!(manager.execute(EmulatorCommand::Create(spec)).is_err());
    manager.inventory().instances.last().unwrap().id.clone()
}

#[test]
fn save_edit_clone_wipe_delete_are_scoped_to_the_managed_instance() {
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::new(tmp.path().to_owned());
    let id = create(&m);
    let mut edited = m.instance(&id).unwrap().spec;
    edited.cpu = 8;
    edited.width = 1024;
    m.execute(EmulatorCommand::Edit(id.clone(), edited.clone()))
        .unwrap();
    m.execute(EmulatorCommand::Refresh { online: false })
        .unwrap();
    assert_eq!(m.instance(&id).unwrap().spec, edited);
    edited.storage_gb = 2;
    assert!(
        m.execute(EmulatorCommand::Edit(id.clone(), edited.clone()))
            .is_err()
    );
    let data = m.root.join("devices").join(&id).join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("app.db"), "private").unwrap();
    m.execute(EmulatorCommand::Clone(id.clone(), "Other".into()))
        .unwrap();
    let other = m.inventory().instances.last().unwrap().clone();
    assert_ne!(id, other.id);
    assert!(!m.root.join("devices").join(&other.id).join("data").exists());
    assert!(
        m.execute(EmulatorCommand::Delete("../images".into()))
            .is_err()
    );
    m.execute(EmulatorCommand::Wipe(id.clone())).unwrap();
    assert!(!data.exists());
    m.execute(EmulatorCommand::Delete(id.clone())).unwrap();
    assert!(m.instance(&id).is_err());
    assert!(other.spec.image.exists());
    assert!(m.instance(&other.id).is_ok());
}

#[test]
fn deveco_discovery_uses_the_local_config_and_prevents_external_wipes() {
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::new(tmp.path().join("local"));
    let dir = tmp.path().join("Phone");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("config.ini"),"name=Test Device\ndeviceType=phone\nhw.cpu.arch=arm64\nhw.lcd.single.width=1260\nos.apiVersion=26\n").unwrap();
    providers::discover_in(tmp.path(), &mut lock(&m.state));
    let d = m.inventory().instances.pop().unwrap();
    assert_eq!(d.spec.provider, EmulatorBackend::LocalDevEco);
    assert_eq!(d.spec.width, 1260);
    assert_eq!(d.spec.version, "API 26");
    assert!(m.execute(EmulatorCommand::Wipe(d.id.clone())).is_err());
    assert!(m.execute(EmulatorCommand::Delete(d.id)).is_err());
    assert!(dir.join("config.ini").is_file());
}

#[test]
fn both_architectures_forward_only_loopback_and_isolate_the_product_disks() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = spec(&images::local(&image(tmp.path())).unwrap());
    for (arch, accel, kernel, system_disk) in [
        ("arm64", "hvf", "Image", "vde"),
        ("x86_64", "kvm", "bzImage", "vdb"),
    ] {
        s.arch = arch.into();
        let cmd = providers::qemu_command(
            Path::new("qemu"),
            &s,
            10200,
            &tmp.path().join("user, data"),
            accel,
            true,
            false,
        );
        let args = cmd
            .get_args()
            .map(|s| s.to_string_lossy())
            .collect::<Vec<_>>();
        assert!(args.iter().any(|v| v.ends_with(kernel)));
        assert!(
            args.iter()
                .any(|v| v.contains(&format!("system=/dev/block/{system_disk}@")))
        );
        assert!(
            args.iter()
                .any(|v| v.contains("hostfwd=tcp:127.0.0.1:10200-:5555"))
        );
        assert!(
            args.iter()
                .any(|v| v.contains("user,, data") && v.contains("userdata.img"))
        );
        assert_eq!(args.iter().filter(|v| v.contains("snapshot=on")).count(), 3);
    }
}

#[cfg(unix)]
#[test]
fn process_is_reaped_on_stop_and_unexpected_exit_is_reported() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::new(tmp.path().to_owned());
    let id = create(&m);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hdc = tmp.path().join("hdc");
    fs::write(
        &hdc,
        format!(
            "#!/bin/sh\nif [ \"$1\" = list ]; then echo '127.0.0.1:{port} TCP Connected'; fi\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&hdc, fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = Command::new("sleep");
    command.arg("30");
    let job = runtime::supervise(
        tmp.path(),
        &id,
        port,
        hdc.clone(),
        command,
        None,
        m.state.clone(),
    )
    .unwrap();
    lock(&m.jobs).insert(id.clone(), job);
    wait(&m, &id, EmulatorStatus::Running, 5);
    assert!(m.execute(EmulatorCommand::Wipe(id.clone())).is_err());
    m.execute(EmulatorCommand::Stop(id.clone())).unwrap();
    assert!(m.instance(&id).unwrap().pid.is_none());
    let mut command = Command::new("sh");
    command.args(["-c", "echo failed-boot >&2; exit 13"]);
    let _job =
        runtime::supervise(tmp.path(), &id, port, hdc, command, None, m.state.clone()).unwrap();
    wait(&m, &id, EmulatorStatus::Error, 5);
    assert!(m.startup_log(&id).unwrap().contains("failed-boot"));
}

#[test]
fn range_resume_verifies_the_download_before_publishing() {
    use sha2::{Digest, Sha256};
    use std::net::TcpListener;
    let tmp = tempfile::tempdir().unwrap();
    let image_dir = image(tmp.path());
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    tar.append_dir_all("package", &image_dir).unwrap();
    let data = tar.into_inner().unwrap().finish().unwrap();
    let mut img = images::local(&image_dir).unwrap();
    img.id = "v20261213/openharmony-qemu-arm64-arm64_virt-phone".into();
    img.bytes = data.len() as u64;
    img.sha256 = format!("{:x}", Sha256::digest(&data));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    img.url = format!("http://{}/archive", listener.local_addr().unwrap());
    let downloads = tmp.path().join("downloads");
    fs::create_dir_all(&downloads).unwrap();
    let part = downloads.join(format!("{}.part", img.sha256));
    fs::write(&part, &data[..13]).unwrap();
    let cancel = AtomicBool::new(true);
    assert!(images::download(tmp.path(), &img, &cancel, |_| {}).is_err());
    cancel.store(false, Ordering::Release);
    let server = std::thread::spawn(move || {
        use std::io::BufRead;
        let (mut conn, _) = listener.accept().unwrap();
        let header = std::io::BufReader::new(&conn)
            .lines()
            .map(Result::unwrap)
            .take_while(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(header.to_lowercase().contains("range: bytes=13-"));
        write!(conn,"HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes 13-{}/{}\r\nConnection: close\r\n\r\n",data.len()-13,data.len()-1,data.len()).unwrap();
        conn.write_all(&data[13..]).unwrap();
    });
    images::download(tmp.path(), &img, &cancel, |_| {}).unwrap();
    server.join().unwrap();
    assert!(
        tmp.path()
            .join("images")
            .join(&img.id)
            .join("images/system.img")
            .is_file()
    );
    assert!(!part.exists());
    fs::write(&part, vec![0; img.bytes as usize]).unwrap();
    let error = images::download(tmp.path(), &img, &cancel, |_| {}).unwrap_err();
    assert!(error.to_string().contains("SHA-256"));
    assert!(!part.exists());
}

#[test]
#[ignore = "Requires network access to the public release checksums"]
fn published_catalog_has_digests() {
    let items = images::bundled().unwrap();
    let url = format!(
        "https://github.com/harmony-contrib/ohos-qemu/releases/download/{}/SHA256SUMS",
        items[0].version
    );
    let sums = ureq::get(&url)
        .config()
        .timeout_global(Some(Duration::from_secs(25)))
        .build()
        .call()
        .unwrap()
        .body_mut()
        .read_to_string()
        .unwrap();
    for item in &items {
        let file = item.url.rsplit('/').next().unwrap();
        assert!(
            sums.lines()
                .any(|line| line.split_whitespace().eq([item.sha256.as_str(), file]))
        );
    }
    assert!(items.iter().any(|i| i.arch == "arm64" && i.kind == "phone"));
    assert!(items.iter().all(|i| i.sha256.len() == 64));
}

#[test]
fn location_is_persistent_and_an_image_in_use_cannot_be_removed() {
    use EmulatorCommand::*;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let managed = tmp.path().join("custom");
    fs::create_dir(&managed).unwrap();
    let managed = managed.canonicalize().unwrap();
    let m = Manager::new(home.clone());
    let old_id = create(&m);
    m.execute(SetDirectory(managed.clone())).unwrap();
    assert!(m.instance(&old_id).is_err());
    assert!(
        home.join("devices")
            .join(&old_id)
            .join("device.json")
            .is_file()
    );
    let dir = image(&managed);
    let info = images::local(&dir).unwrap();
    m.execute(Refresh { online: false }).unwrap();
    assert!(m.execute(RemoveImage(info.id.clone())).is_err());
    fs::write(dir.join(".open-deveco-image"), "").unwrap();
    m.execute(Refresh { online: false }).unwrap();
    m.execute(Create(spec(&info))).unwrap();
    let id = m.inventory().instances.last().unwrap().id.clone();
    assert!(m.execute(RemoveImage(info.id.clone())).is_err());
    let reopened = Manager::new(home.clone());
    assert_eq!(reopened.inventory().directory, managed);
    reopened.execute(Refresh { online: false }).unwrap();
    assert!(reopened.instance(&id).is_ok());
    reopened.execute(Delete(id)).unwrap();
    reopened.execute(RemoveImage(info.id)).unwrap();
    assert!(!dir.exists());
    reopened.execute(SetDirectory(home)).unwrap();
    assert!(reopened.instance(&old_id).is_ok());
}
