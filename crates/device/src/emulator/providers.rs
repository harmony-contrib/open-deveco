use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::read::DeflateDecoder;
use sha2::{Digest, Sha256};
use std::process::Command;

pub(super) trait EmulatorProvider {
    fn start(
        &self,
        device: &EmulatorInstance,
        port: u16,
        cold: bool,
    ) -> CoreResult<(Command, Option<snapshots::Store>)>;
    fn stop(&self, _device: &EmulatorInstance) -> Option<Command> {
        None
    }
}

pub(crate) fn executable(name: &str, extra: &[PathBuf]) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    extra
        .iter()
        .cloned()
        .chain(std::env::split_paths(&path))
        .chain(
            [
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/usr/bin",
                r"C:\Program Files\qemu",
            ]
            .map(PathBuf::from),
        )
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&file))
        .find(|p| p.is_file())
}

pub(super) struct DevEco {
    pub(super) executable: PathBuf,
}

impl DevEco {
    pub(super) fn locate(tools: &ToolchainSettings) -> CoreResult<Self> {
        let mut paths = Vec::new();
        for path in [tools.sdk_path.as_deref(), tools.hdc_path.as_deref()]
            .into_iter()
            .flatten()
            .map(PathBuf::from)
            .chain(
                ["OHOS_SDK_HOME", "DEVECO_SDK_HOME", "DEVECO_HOME"]
                    .into_iter()
                    .filter_map(std::env::var_os)
                    .map(PathBuf::from),
            )
        {
            for ancestor in path.ancestors().take(6) {
                paths.push(ancestor.join("tools/emulator"));
                paths.push(ancestor.join("Contents/tools/emulator"));
            }
        }
        paths.extend(
            [
                "/Applications/DevEco-Studio.app/Contents/tools/emulator",
                "/opt/DevEco-Studio/tools/emulator",
                r"C:\Program Files\Huawei\DevEco Studio\tools\emulator",
            ]
            .map(PathBuf::from),
        );
        let executable = executable("Emulator", &paths)
            .ok_or_else(|| failed("DevEco Emulator not found. Configure the SDK path."))?;
        Ok(Self { executable })
    }
}
impl EmulatorProvider for DevEco {
    fn start(
        &self,
        device: &EmulatorInstance,
        port: u16,
        cold: bool,
    ) -> CoreResult<(Command, Option<snapshots::Store>)> {
        let mut cmd = Command::new(&self.executable);
        let root = device
            .spec
            .image
            .parent()
            .ok_or_else(|| invalid("Missing DevEco instance path"))?;
        cmd.args(["-start", &device.spec.name, "-instancePath"])
            .arg(root)
            .args([
                "-hdcPort",
                &port.to_string(),
                "-bootMode",
                if cold { "coldboot" } else { "snapshot" },
            ]);
        Ok((cmd, None))
    }
    fn stop(&self, device: &EmulatorInstance) -> Option<Command> {
        let mut cmd = Command::new(&self.executable);
        cmd.args(["-stop", &device.spec.name]);
        Some(cmd)
    }
}

pub(super) fn discover_deveco(scan: &mut EmulatorInventory) {
    let mut dirs = Vec::new();
    if let Some(home) = dirs::home_dir() {
        for vendor in [
            home.join(".Huawei"),
            home.join("Library/Huawei"),
            home.join("Library/Application Support/Huawei"),
            home.join("AppData/Local/Huawei"),
        ] {
            for engine in ["Emulator", "HarmonyOSEmulator"] {
                dirs.push(vendor.join(engine).join("deployed"));
            }
        }
    }
    if let Some(custom) = std::env::var_os("DEVECO_EMULATOR_HOME") {
        dirs.push(custom.into());
    }
    for dir in dirs {
        discover_in(&dir, scan);
    }
}

pub(super) fn discover_in(root: &Path, scan: &mut EmulatorInventory) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if dir.is_symlink() || !dir.join("config.ini").is_file() {
            continue;
        }
        let Ok(text) = fs::read_to_string(dir.join("config.ini")) else {
            continue;
        };
        let map: HashMap<_, _> = text
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(k, v)| (k.trim(), v.trim()))
            .collect();
        let get = |k: &str| map.get(k).copied().unwrap_or_default();
        let number = |keys: &[&str]| {
            keys.iter()
                .find_map(|k| get(k).trim_end_matches('M').parse::<u32>().ok())
                .unwrap_or_default()
        };
        let name = if get("name").is_empty() {
            entry.file_name().to_string_lossy().into_owned()
        } else {
            get("name").to_owned()
        };
        if name.starts_with('-') || name.contains(['/', '\\']) || get("deviceType").is_empty() {
            continue;
        }
        let id = format!(
            "deveco-{:x}",
            Sha256::digest(dir.to_string_lossy().as_bytes())
        );
        if scan.instances.iter().any(|d| d.id == id) {
            continue;
        }
        let api = if get("os.apiVersion").is_empty() {
            get("hmApiVersion")
        } else {
            get("os.apiVersion")
        };
        let spec = EmulatorSpec {
            host_audio: false,
            name,
            provider: EmulatorBackend::LocalDevEco,
            api_version: api.split('.').next().and_then(|v| v.parse().ok()),
            version: format!("API {api}"),
            arch: get("hw.cpu.arch").into(),
            kind: get("deviceType").into(),
            cpu: number(&["hw.cpu.ncore"]) as u16,
            memory_mb: number(&["hw.ramSize"]),
            storage_gb: number(&["hw.dataPartitionSize", "disk.dataPartition.size"]).div_ceil(1024),
            width: number(&["hw.lcd.single.width", "hw.lcd.width"]),
            height: number(&["hw.lcd.single.height", "hw.lcd.height"]),
            image: dir,
        };
        scan.instances.push(instance(id, spec));
    }
}

pub(super) struct Qemu {
    pub directory: PathBuf,
    pub headless: bool,
}

// Installed SDKs sometimes contain a previously booted userdata.img. The launcher
// publishes the pristine sparse F2FS seed as data. Never source or execute it.
fn init_disk(image: &Path, path: &Path, bytes: u64) -> CoreResult<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(failed)?;
    let launcher = [image.join("launch/qemu_run.sh"), image.join("qemu_run.sh")]
        .into_iter()
        .find(|p| p.is_file());
    let mut source = String::new();
    if let Some(p) = launcher {
        fs::File::open(p)
            .map_err(failed)?
            .take(2 << 20)
            .read_to_string(&mut source)
            .map_err(failed)?;
    }
    if let Some(encoded) = source.lines().find_map(|l| {
        l.strip_prefix("QEMU_PRISTINE_F2FS_B64=\"")
            .and_then(|v| v.strip_suffix('"'))
    }) {
        let payload = STANDARD.decode(encoded).map_err(failed)?;
        let mut decoder = DeflateDecoder::new(&payload[..]).take(32 << 20);
        let read_num = |r: &mut dyn Read| -> CoreResult<u64> {
            let mut n = [0; 4];
            r.read_exact(&mut n).map_err(failed)?;
            Ok(u32::from_le_bytes(n) as u64)
        };
        for _ in 0..read_num(&mut decoder)? {
            let offset = read_num(&mut decoder)? * 4096;
            let len = read_num(&mut decoder)?;
            if offset + len > bytes {
                return Err(invalid("Invalid userdata block"));
            }
            tmp.seek(SeekFrom::Start(offset)).map_err(failed)?;
            if std::io::copy(&mut decoder.by_ref().take(len), &mut tmp).map_err(failed)? != len {
                return Err(invalid("Truncated userdata seed"));
            }
        }
    } else {
        let mut original = fs::File::open(image.join("images/userdata.img")).map_err(failed)?;
        if original.metadata().map_err(failed)?.len() > bytes {
            return Err(invalid("Disk smaller than system image"));
        }
        std::io::copy(&mut original, &mut tmp).map_err(failed)?;
    }
    tmp.as_file().set_len(bytes).map_err(failed)?;
    tmp.persist_noclobber(path).map_err(failed)?;
    Ok(())
}

fn writable_disks(data: &Path, spec: &EmulatorSpec) -> CoreResult<()> {
    if data.is_symlink() {
        return Err(invalid("Invalid data directory"));
    }
    fs::create_dir_all(data).map_err(failed)?;
    let user = data.join("userdata.img");
    let bytes = (spec.storage_gb as u64) << 30;
    if user.is_symlink() {
        return Err(invalid("Invalid userdata image"));
    }
    if !user.exists() {
        init_disk(&spec.image, &user, bytes)?;
    } else if user.metadata().map_err(failed)?.len() < bytes {
        fs::OpenOptions::new()
            .write(true)
            .open(user)
            .map_err(failed)?
            .set_len(bytes)
            .map_err(failed)?;
    }
    for name in ["sys_prod.img", "chip_prod.img"] {
        let dest = data.join(name);
        if dest.is_symlink() {
            return Err(invalid("Invalid product disk"));
        }
        if !dest.exists() {
            let mut file = tempfile::NamedTempFile::new_in(data).map_err(failed)?;
            let mut src = fs::File::open(spec.image.join("images").join(name)).map_err(failed)?;
            std::io::copy(&mut src, &mut file).map_err(failed)?;
            file.persist_noclobber(dest).map_err(failed)?;
        }
    }
    Ok(())
}

fn acceleration(exe: &Path, arm: bool) -> CoreResult<&'static str> {
    let mut probe = Command::new(exe);
    let result = runtime::output(probe.args(["-accel", "help"]))?;
    let supported = |kind: &str| result.split_whitespace().any(|s| s == kind);
    if (arm && cfg!(target_arch = "aarch64")) || (!arm && cfg!(target_arch = "x86_64")) {
        if cfg!(target_os = "macos") && supported("hvf") {
            return Ok("hvf");
        }
        if cfg!(target_os = "windows") && supported("whpx") {
            return Ok("whpx");
        }
        if cfg!(target_os = "linux")
            && supported("kvm")
            && fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/kvm")
                .is_ok()
        {
            return Ok("kvm");
        }
    }
    if supported("tcg") {
        Ok("tcg")
    } else {
        Err(failed("No compatible QEMU accelerator"))
    }
}

impl EmulatorProvider for Qemu {
    fn start(
        &self,
        device: &EmulatorInstance,
        port: u16,
        cold: bool,
    ) -> CoreResult<(Command, Option<snapshots::Store>)> {
        let spec = &device.spec;
        let arm = spec.arch == "arm64";
        let name = if arm {
            "qemu-system-aarch64"
        } else {
            "qemu-system-x86_64"
        };
        let executable =
            executable(name, &[]).ok_or_else(|| failed(format!("{name} not found")))?;
        let accel = acceleration(&executable, arm)?;
        writable_disks(&self.directory, spec)?;
        let store = snapshots::Store::prepare(spec, &self.directory, accel, &executable)?;
        let mut command = qemu_command(
            &executable,
            spec,
            port,
            &self.directory,
            accel,
            self.headless,
            store.is_some(),
        );
        if !cold
            && let Some(store) = &store
            && store.state()? == open_deveco_core::EmulatorSnapshot::QuickBoot
        {
            command.args(["-loadvm", "ode"]);
        }
        Ok((command, store))
    }
}

pub(super) fn qemu_command(
    executable: &Path,
    spec: &EmulatorSpec,
    port: u16,
    data: &Path,
    accel: &str,
    headless: bool,
    snapshots: bool,
) -> Command {
    let arm = spec.arch == "arm64";
    let images = spec.image.join("images");
    let mut cmd = Command::new(executable);
    cmd.args([
        "-machine",
        if arm { "virt" } else { "q35" },
        "-accel",
        accel,
        "-cpu",
        match accel {
            "hvf" | "kvm" => "host",
            "whpx" => "qemu64",
            _ if arm => "cortex-a57",
            _ => "max",
        },
        "-smp",
        &spec.cpu.to_string(),
        "-m",
        &spec.memory_mb.to_string(),
        "-kernel",
    ])
    .arg(images.join(if arm { "Image" } else { "bzImage" }))
    .arg("-initrd")
    .arg(images.join("ramdisk.img"))
    .args([
        "-name",
        &spec.name.replace(',', ",,"),
        "-monitor",
        "none",
        "-serial",
        "stdio",
        "-rtc",
        "base=utc,clock=host",
        "-audiodev",
        if !spec.host_audio {
            "none,id=sound"
        } else if cfg!(target_os = "macos") {
            "coreaudio,id=sound"
        } else if cfg!(windows) {
            "dsound,id=sound"
        } else {
            "pa,id=sound"
        },
        "-device",
        "es1370,audiodev=sound",
        "-device",
        &format!("virtio-gpu-pci,xres={},yres={}", spec.width, spec.height),
        "-device",
        "virtio-tablet-pci",
        "-device",
        "virtio-keyboard-pci",
        "-netdev",
        &format!("user,id=net0,hostfwd=tcp:127.0.0.1:{port}-:5555"),
        "-device",
        if arm {
            "virtio-net-device,netdev=net0"
        } else {
            "virtio-net-pci,netdev=net0"
        },
    ]);
    if headless {
        cmd.args(["-display", "none"]);
    }
    for (index, disk) in snapshots::DISKS.iter().enumerate() {
        let path = if snapshots {
            snapshots::overlay(data, disk)
        } else {
            snapshots::base(spec, data, index)
        };
        let file = path.to_string_lossy().replace(',', ",,");
        let format = if snapshots { "qcow2" } else { "raw" };
        let snapshot = if !snapshots && index < 3 {
            ",snapshot=on"
        } else {
            ""
        };
        let transport = if arm { "device" } else { "pci" };
        cmd.args([
            "-drive",
            &format!("if=none,file={file},format={format},id={disk}{snapshot}"),
            "-device",
            &format!("virtio-blk-{transport},drive={disk},serial={disk}"),
        ]);
    }
    // The virt board enumerates MMIO disks in reverse order. PCI preserves order.
    let [sys, vendor, sp, cp, userdata] = if arm {
        ['e', 'd', 'c', 'b', 'a']
    } else {
        ['b', 'c', 'd', 'e', 'f']
    };
    let console = if arm { "ttyAMA0" } else { "ttyS0" };
    let mut boot = format!(
        "oemmode=rd buildvariant=eng developer_mode=1 sn=ODE{port} ip=dhcp console={console},115200 init=/bin/init ohos.boot.hardware=virt root=/dev/ram0 rw"
    );
    if arm {
        boot.push_str(" default_boot_device=a003e00.virtio_mmio");
    }
    for (name, path, letter, mode) in [
        ("system", "usr", sys, "ro"),
        ("vendor", "vendor", vendor, "ro"),
        ("sys_prod", "sys_prod", sp, "rw"),
        ("chip_prod", "chip_prod", cp, "rw"),
    ] {
        boot.push_str(&format!(" ohos.required_mount.{name}=/dev/block/vd{letter}@/{path}@ext4@{mode},barrier=1@wait,required"));
    }
    boot.push_str(&format!(" ohos.required_mount.data=/dev/block/vd{userdata}@/data@f2fs@nosuid,nodev,noatime,usrquota,grpquota,prjquota@wait,required,reservedsize=104857600"));
    cmd.arg("-append").arg(boot);
    cmd
}
