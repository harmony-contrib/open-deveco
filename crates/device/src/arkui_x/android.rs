use super::*;
use runner::{INSTALL, QUERY, capture};
use std::{
    fs,
    process::Command,
    time::{Duration, Instant},
};

pub(super) struct Android {
    adb: PathBuf,
    sdk: Option<PathBuf>,
}

fn online(stdout: &str) -> Vec<DeviceInfo> {
    let mut devices = Vec::new();
    for line in stdout.lines() {
        let mut columns = line.split_ascii_whitespace();
        let Some(id) = columns.next() else { continue };
        if columns.next() != Some("device")
            || !serial(id)
            || devices.iter().any(|d: &DeviceInfo| d.id == id)
        {
            continue;
        }
        let model = columns.find_map(|c| c.strip_prefix("model:")).unwrap_or(id);
        devices.push(DeviceInfo {
            id: id.to_owned(),
            name: model.replace('_', " "),
            is_emulator: id.starts_with("emulator-")
                || id.starts_with("127.0.0.1:")
                || id.starts_with("localhost:"),
            state: DeviceState::Online,
        });
    }
    devices
}

fn serial(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".:_-[]%".contains(&c))
}

fn package(badging: &str) -> CoreResult<&str> {
    let id = badging
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("package: name='"))
        .and_then(|s| s.split_once('\''))
        .map(|(s, _)| s)
        .ok_or_else(|| invalid("No package name in the APK manifest"))?;
    // adb shell reconstructs a remote command even when host argv is separate.
    if !id.contains('.')
        || id.len() > 255
        || !id.split('.').all(|part| {
            part.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
    {
        return Err(invalid("Invalid Android application ID in APK"));
    }
    Ok(id)
}

fn build_tool(sdk: &Path, name: &str) -> Option<PathBuf> {
    fs::read_dir(sdk.join("build-tools"))
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path().join(name);
            if !executable(&path) {
                return None;
            }
            let version = entry.file_name();
            let version = version.to_str()?;
            let (number, stable) = version
                .split_once('-')
                .map_or((version, true), |(v, _)| (v, false));
            let parts = number
                .split('.')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            Some((parts, stable, path))
        })
        .max()
        .map(|(_, _, path)| path)
}

impl Android {
    pub(super) fn resolve(tools: &Tools) -> CoreResult<Self> {
        let file_name = format!("adb{}", env::consts::EXE_SUFFIX);
        let configured = path(&tools.adb_path);
        let sdk = path(&tools.android_sdk_path)
            .or_else(|| configured.as_deref().and_then(sdk_from_adb))
            .or_else(|| env::var_os("ANDROID_HOME").map(PathBuf::from))
            .or_else(|| env::var_os("ANDROID_SDK_ROOT").map(PathBuf::from));
        let adb = resolve(
            configured
                .or_else(|| {
                    sdk.as_ref()
                        .map(|p| p.join("platform-tools").join(&file_name))
                })
                .or_else(|| from_path(&file_name)),
            "Android SDK platform-tools/adb",
        )?;
        let sdk = sdk.or_else(|| sdk_from_adb(&adb));
        Ok(Self { adb, sdk })
    }

    pub(super) fn devices(&self, cancel: &AtomicBool) -> CoreResult<Vec<DeviceInfo>> {
        let response = capture(
            Command::new(&self.adb).args(["devices", "-l"]),
            cancel,
            QUERY,
        )?;
        Ok(online(&response.checked("adb devices")?))
    }

    fn badging(&self, apk: &Path, cancel: &AtomicBool) -> CoreResult<String> {
        let tool = ["aapt2", "aapt"].into_iter().find_map(|name| {
            let file = format!("{name}{}", env::consts::EXE_SUFFIX);
            self.sdk
                .as_deref()
                .and_then(|sdk| build_tool(sdk, &file))
                .or_else(|| from_path(&file))
        });
        let path = resolve(tool, "Android SDK Build-Tools (aapt2 or aapt)")?;
        capture(
            Command::new(path).args(["dump", "badging"]).arg(apk),
            cancel,
            QUERY,
        )?
        .checked("APK manifest")
    }

    fn command(&self, serial: &str) -> Command {
        let mut command = Command::new(&self.adb);
        command.args(["-s", serial]);
        command
    }

    fn pid(&self, serial: &str, app: &str, cancel: &AtomicBool) -> CoreResult<Option<u32>> {
        let response = capture(
            self.command(serial).args(["shell", "pidof", app]),
            cancel,
            QUERY,
        )?;
        if response.status.code() == Some(1)
            && response.stdout.trim().is_empty()
            && response.stderr.trim().is_empty()
        {
            return Ok(None);
        }
        let stdout = response.checked("adb shell pidof")?;
        if stdout.trim().is_empty() {
            return Ok(None);
        }
        stdout
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| *v > 0)
            .map(Some)
            .ok_or_else(|| failed("Cannot identify a unique Android app process"))
    }

    pub(super) fn run(
        &self,
        run: &ArkUiXRun,
        cancel: &AtomicBool,
        output: &mut dyn FnMut(String),
    ) -> CoreResult<()> {
        let id = &run.device_id;
        if !serial(id) {
            return Err(invalid("Invalid adb device serial"));
        }
        let apk = artifact(&run.artifact, "apk")?;
        let badging = self.badging(&apk, cancel)?;
        let app = package(&badging)?;
        if !self.devices(cancel)?.iter().any(|d| &d.id == id) {
            return Err(invalid("Select an online, authorized Android device"));
        }
        output(format!("adb -s {id} install -r {}", apk.display()));
        let installed = capture(
            self.command(id).args(["install", "-r"]).arg(&apk),
            cancel,
            INSTALL,
        )?
        .checked("adb install")?;
        if !installed.lines().any(|line| line.trim() == "Success") {
            return Err(failed(format!("adb install: {}", installed.trim())));
        }
        output(format!("adb -s {id} shell am start -W -p {app}"));
        runner::check(cancel)?;
        let mut owned_pid = None;
        let result = (|| {
            let started = capture(
                self.command(id).args([
                    "shell",
                    "am",
                    "start",
                    "-W",
                    "-a",
                    "android.intent.action.MAIN",
                    "-c",
                    "android.intent.category.LAUNCHER",
                    "-p",
                    app,
                ]),
                cancel,
                Duration::from_secs(60),
            )?
            .checked("adb shell am start")?;
            if started.lines().any(|l| {
                l.starts_with("Error")
                    || l.starts_with("Exception")
                    || l.starts_with("Status:") && l.trim() != "Status: ok"
            }) {
                return Err(failed(started));
            }
            let pid = self
                .pid(id, app, cancel)?
                .ok_or_else(|| failed(format!("{app} exited before logcat attached")))?;
            owned_pid = Some(pid);
            let mut last = Instant::now();
            runner::stream(
                self.command(id).args([
                    "logcat",
                    "-v",
                    "threadtime",
                    "-T",
                    "1",
                    &format!("--pid={pid}"),
                ]),
                cancel,
                output,
                || {
                    if last.elapsed() < Duration::from_secs(1) {
                        return Ok(false);
                    }
                    let gone = self.pid(id, app, cancel)? != Some(pid);
                    last = Instant::now();
                    Ok(gone)
                },
            )
        })();
        if cancel.load(Ordering::Acquire) {
            // A cancelled operation must never kill the shared adb server, another
            // package, or a replacement instance of this package.
            let stop = AtomicBool::new(false);
            if let Some(pid) = self.pid(id, app, &stop)?
                && owned_pid.is_none_or(|p| p == pid)
            {
                capture(
                    self.command(id).args(["shell", "am", "force-stop", app]),
                    &stop,
                    QUERY,
                )?
                .checked("adb shell am force-stop")?;
            }
            return Ok(());
        }
        result
    }
}

fn sdk_from_adb(adb: &Path) -> Option<PathBuf> {
    let dir = adb.parent()?;
    (dir.file_name()? == "platform-tools")
        .then(|| dir.parent().map(Path::to_owned))
        .flatten()
}
