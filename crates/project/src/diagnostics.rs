//! Read-only, cancellable environment checks. Never execute a project wrapper.
use open_deveco_core::{
    CheckGroup as Group, CoreError, CoreResult, EnvironmentCheck as Check,
    EnvironmentReport as Report, HealthAction as Action, HealthStatus as Status, IdePreferences,
    ToolchainSettings,
};
use std::{
    env, fs,
    io::{Read, Seek, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn row(
    group: Group,
    name: &str,
    status: Status,
    detail: impl Into<String>,
    action: Action,
) -> Check {
    Check {
        group,
        name: name.into(),
        status,
        detail: detail.into(),
        action,
        suggested_path: None,
    }
}
fn cancelled(cancel: &AtomicBool) -> CoreResult<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(CoreError::ProcessFailed("Diagnostics cancelled".into()))
    } else {
        Ok(())
    }
}

struct Runner<'a> {
    temp: tempfile::TempDir,
    cancel: &'a AtomicBool,
    path: std::ffi::OsString,
    java: Option<PathBuf>,
}
impl Runner<'_> {
    fn run(&self, file: &Path, args: &[&str]) -> Result<String, Status> {
        let mut output = tempfile::tempfile().map_err(|_| Status::Failed)?;
        let capture = || {
            output
                .try_clone()
                .map(Stdio::from)
                .map_err(|_| Status::Failed)
        };
        let mut command = Command::new(file);
        if let Some(java) = &self.java {
            command.env("JAVA_HOME", java);
        }
        let mut child = command
            .args(args)
            .current_dir(self.temp.path())
            .env("PATH", &self.path)
            .stdin(Stdio::null())
            .stdout(capture()?)
            .stderr(capture()?)
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    Status::Missing
                } else {
                    Status::Failed
                }
            })?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match child.try_wait() {
                Ok(Some(s)) if s.success() => break,
                Ok(Some(_)) => return Err(Status::Failed),
                Ok(None) if Instant::now() < deadline && !self.cancel.load(Ordering::Relaxed) => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(if result.is_err() {
                        Status::Failed
                    } else {
                        Status::TimedOut
                    });
                }
            }
        }
        output.rewind().map_err(|_| Status::Failed)?;
        let mut bytes = Vec::new();
        output
            .take(16384)
            .read_to_end(&mut bytes)
            .map_err(|_| Status::Failed)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

fn named(base: Option<&Path>, name: &str) -> PathBuf {
    let Some(base) = base else { return name.into() };
    let file = base.join(name);
    if cfg!(windows) {
        for ext in ["exe", "bat", "cmd"] {
            let p = file.with_extension(ext);
            if p.is_file() {
                return p;
            }
        }
    }
    file
}
fn tool(setting: Option<&str>, base: Option<PathBuf>, name: &str) -> PathBuf {
    if let Some(path) = setting.filter(|p| !p.trim().is_empty()) {
        return PathBuf::from(path);
    }
    let file = named(base.as_deref(), name);
    if file.is_file() { file } else { name.into() }
}
fn version(text: &str) -> Option<String> {
    static PATTERN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    PATTERN
        .get_or_init(|| {
            regex::Regex::new(r"\b[vV]?([0-9]{1,5}(?:\.[0-9]{1,6}){1,4}[a-z]?)\b").unwrap()
        })
        .captures(text)
        .map(|c| c[1].to_string())
}

fn system(r: &Runner<'_>) -> Vec<Check> {
    let os = if cfg!(target_os = "macos") {
        r.run(Path::new("/usr/bin/sw_vers"), &["-productVersion"])
    } else if cfg!(windows) {
        r.run(Path::new("cmd.exe"), &["/d", "/c", "ver"])
    } else {
        r.run(Path::new("uname"), &["-r"])
    };
    let ver = os.ok().and_then(|s| version(&s));
    let mut checks = vec![row(
        Group::Computer,
        "os",
        if ver.is_some() {
            Status::Passed
        } else {
            Status::Unavailable
        },
        format!(
            "{} {} {}",
            env::consts::OS,
            env::consts::ARCH,
            ver.unwrap_or_default()
        ),
        Action::None,
    )];
    let mib = if cfg!(target_os = "macos") {
        r.run(Path::new("/usr/sbin/sysctl"), &["-n", "hw.memsize"])
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|v| v >> 20)
    } else if cfg!(windows) {
        r.run(
            Path::new("powershell.exe"),
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory",
            ],
        )
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|v| v >> 20)
    } else {
        fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("MemTotal:"))?
                    .split_whitespace()
                    .nth(1)?
                    .parse::<u64>()
                    .ok()
            })
            .map(|v| v >> 10)
    };
    if let Some(mib) = mib {
        checks.push(row(
            Group::Computer,
            "ram",
            if mib < 8192 {
                Status::Incomplete
            } else {
                Status::Passed
            },
            format!("{:.1} GiB", mib as f64 / 1024.),
            Action::None,
        ));
    }
    checks
}

fn network(registry: Option<&str>, proxy: Option<&str>) -> Vec<Check> {
    let mut checks = Vec::new();
    let mut agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .http_status_as_error(false);
    let proxy_status = if let Some(value) = proxy.map(str::trim).filter(|p| !p.is_empty()) {
        if let Ok(p) = ureq::Proxy::new(value) {
            agent = agent.proxy(Some(p));
            Status::Passed
        } else {
            Status::Failed
        }
    } else if ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"]
        .iter()
        .any(|key| env::var_os(key).is_some_and(|v| !v.is_empty()))
    {
        Status::Passed
    } else {
        Status::Disabled
    };
    checks.push(row(
        Group::Network,
        "proxy",
        proxy_status,
        "",
        Action::Proxy,
    ));
    let agent: ureq::Agent = agent.build().into();
    // The public repository's directory returns 404 even when it serves packages.
    let base = registry.unwrap_or_default().trim().trim_end_matches('/');
    let url = match base {
        "" | "https://repo.harmonyos.com/ohpm" => "https://repo.harmonyos.com/ohpm/-/ping",
        _ => base,
    };
    let (status, detail) = if proxy_status == Status::Failed
        || !(url.starts_with("https://") || url.starts_with("http://"))
    {
        (Status::Failed, String::new())
    } else {
        match agent.get(url).call() {
            Ok(res) => (
                if res.status().is_success() {
                    Status::Passed
                } else {
                    Status::Failed
                },
                format!("HTTP {}", res.status().as_u16()),
            ),
            Err(ureq::Error::Timeout(_)) => (Status::TimedOut, String::new()),
            Err(_) => (Status::Unavailable, String::new()),
        }
    };
    checks.push(row(
        Group::Network,
        "registry",
        status,
        detail,
        Action::Registry,
    ));
    for port in [8710, 9229] {
        let status = match TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)) {
            Ok(_) => Status::Passed,
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => Status::InUse,
            Err(_) => Status::Failed,
        };
        checks.push(row(
            Group::Network,
            "port",
            status,
            format!("127.0.0.1:{port}"),
            Action::None,
        ));
    }
    checks
}

fn sdk_paths(sdk: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![
        sdk.to_owned(),
        sdk.join("default/openharmony"),
        sdk.join("openharmony"),
    ];
    for base in [
        sdk,
        sdk.join("openharmony").as_path(),
        sdk.join("default/openharmony").as_path(),
    ] {
        if let Ok(items) = fs::read_dir(base) {
            for item in items.flatten() {
                let name = item.file_name();
                let name = name.to_string_lossy().to_lowercase();
                if name.starts_with("api") || name.bytes().all(|b| b.is_ascii_digit()) {
                    dirs.push(item.path());
                }
            }
        }
    }
    dirs.retain(|dir| {
        ["ets", "toolchains", "native", "previewer"]
            .iter()
            .any(|s| dir.join(s).is_dir())
    });
    dirs.sort();
    dirs.dedup();
    dirs
}

fn sdk_details(sdk: &Path) -> (String, Vec<&'static str>) {
    let mut missing = vec![];
    for (label, path) in [
        ("ets/api", "ets/api"),
        ("native/sysroot", "native/sysroot"),
        ("previewer", "previewer"),
    ] {
        if !sdk.join(path).is_dir() {
            missing.push(label)
        }
    }
    if !named(Some(&sdk.join("toolchains")), "hdc").is_file() {
        missing.push("toolchains/hdc")
    }
    let api = fs::read_to_string(sdk.join("ets/oh-uni-package.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| {
            v["apiVersion"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| v["apiVersion"].as_u64().map(|i| i.to_string()))
        })
        .or_else(|| {
            sdk.file_name()?
                .to_str()
                .map(|s| s.to_ascii_lowercase().trim_start_matches("api").to_owned())
        })
        .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or_default();
    (api, missing)
}

pub(crate) fn project_sdk_health(root: &Path) -> Vec<(u32, Status)> {
    let mut versions = std::collections::BTreeMap::new();
    for dir in sdk_paths(root) {
        let (api, missing) = sdk_details(&dir);
        if let Ok(n) = api.parse::<u32>() {
            if missing.is_empty() {
                versions.insert(n, Status::Passed);
            } else {
                versions.entry(n).or_insert(Status::Incomplete);
            }
        }
    }
    versions.into_iter().collect()
}

fn sdk_check(sdk: &Path) -> Check {
    let (api, missing) = sdk_details(sdk);
    row(
        Group::Sdk,
        "sdk",
        if missing.is_empty() {
            Status::Passed
        } else {
            Status::Incomplete
        },
        format!("API {api}  {}", missing.join(", ")).trim(),
        Action::Sdk,
    )
}

fn diagnostic_proxy<'a>(explicit: Option<&'a str>, prefs: &'a IdePreferences) -> Option<&'a str> {
    explicit
        .into_iter()
        .chain([prefs.http_proxy.as_str()])
        .map(str::trim)
        .find(|p| !p.is_empty())
}

fn language_bin(home: Option<&str>, key: &str) -> Option<PathBuf> {
    home.map(PathBuf::from)
        .or_else(|| env::var_os(key).map(PathBuf::from))
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("bin"))
}

// Keep the per-directory order used by the Rust backend. A later PATH
// entry named ohpm-rs must not shadow an earlier directory's ohpmrs.
fn rust_dirs(
    cargo: Option<PathBuf>,
    path: &std::ffi::OsStr,
    home: Option<PathBuf>,
) -> Vec<PathBuf> {
    cargo
        .into_iter()
        .chain(env::split_paths(path))
        .chain(home.map(|dir| dir.join(".cargo/bin")))
        .filter(|dir| dir.is_absolute())
        .collect()
}

fn rust_bin(dirs: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    dirs.iter().find_map(|dir| {
        names
            .iter()
            .map(|name| dir.join(name))
            .find(|p| p.is_file())
    })
}

fn native_builder(path: Option<&str>, dirs: &[PathBuf]) -> Option<PathBuf> {
    if let Some(path) = path.map(str::trim).map(Path::new)
        && matches!(
            path.file_stem().and_then(|s| s.to_str()),
            Some("ohpm-rs" | "ohpmrs")
        )
    {
        return (path.is_absolute() && path.is_file()).then(|| path.to_owned());
    }
    rust_bin(dirs, &["ohpm-rs", "ohpm-rs.exe", "ohpmrs", "ohpmrs.exe"])
}

pub(super) fn check(
    settings: &ToolchainSettings,
    prefs: &IdePreferences,
    registry: Option<&str>,
    proxy: Option<&str>,
    cancel: &AtomicBool,
) -> CoreResult<Report> {
    cancelled(cancel)?;
    let detected = crate::toolchain::detect_toolchain_settings();
    let sdk = settings
        .sdk_path
        .as_ref()
        .or(detected.sdk_path.as_ref())
        .map(PathBuf::from);
    let dirs = sdk.as_deref().map(sdk_paths).unwrap_or_default();
    let studio = sdk
        .as_ref()
        .and_then(|p| p.ancestors().find(|p| p.join("tools/node/bin").is_dir()));
    let bundled = |dir: &str| studio.map(|p| p.join(dir));
    let node = tool(
        settings.node_path.as_deref(),
        bundled("tools/node/bin"),
        "node",
    );
    let java = settings
        .java_home
        .as_ref()
        .map(PathBuf::from)
        .or_else(|| {
            ["jbr/Contents/Home", "jbr"]
                .iter()
                .filter_map(|s| bundled(s))
                .find(|d| d.is_dir())
        })
        .or_else(|| detected.java_home.map(PathBuf::from));
    let path = env::var_os("PATH").unwrap_or_default();
    let rust = rust_dirs(
        language_bin(settings.cargo_home.as_deref(), "CARGO_HOME"),
        &path,
        env::home_dir(),
    );
    let path = env::join_paths(
        node.parent()
            .filter(|p| p.is_absolute())
            .map(Path::to_owned)
            .into_iter()
            .chain(env::split_paths(&path).filter(|p| p.is_absolute())),
    )
    .unwrap_or(path);
    let r = Runner {
        temp: tempfile::tempdir().map_err(|e| CoreError::Internal(e.to_string()))?,
        path,
        java,
        cancel,
    };
    let mut checks = system(&r);
    cancelled(cancel)?;
    checks.extend(network(registry, diagnostic_proxy(proxy, prefs)));
    let ndk = settings
        .ndk_path
        .as_ref()
        .map(PathBuf::from)
        .or_else(|| dirs.first().map(|p| p.join("native")));
    for (name, command, arg, group) in [
        (
            "Git",
            Some(tool(Some(&prefs.git), None, "git")),
            "--version",
            Group::Tools,
        ),
        ("Node.js", Some(node), "-v", Group::Tools),
        (
            "OHPM",
            Some(tool(None, bundled("tools/ohpm/bin"), "ohpm")),
            "-v",
            Group::Tools,
        ),
        (
            "Hvigor",
            Some(tool(
                settings.hvigorw_path.as_deref(),
                bundled("tools/hvigor/bin"),
                "hvigorw",
            )),
            "--version",
            Group::Tools,
        ),
        (
            "HDC",
            Some(tool(
                settings.hdc_path.as_deref(),
                dirs.first().map(|p| p.join("toolchains")),
                "hdc",
            )),
            "-v",
            Group::Tools,
        ),
        (
            "JDK",
            Some(named(
                r.java.as_ref().map(|p| p.join("bin")).as_deref(),
                "java",
            )),
            "-version",
            Group::Tools,
        ),
        (
            "Cangjie",
            Some(tool(
                None,
                language_bin(settings.cangjie_home.as_deref(), "CANGJIE_HOME"),
                "cjc",
            )),
            "-v",
            Group::Languages,
        ),
        (
            "Rust",
            rust_bin(
                &rust,
                if cfg!(windows) {
                    &["rustc.exe", "rustc"]
                } else {
                    &["rustc"]
                },
            ),
            "--version",
            Group::Languages,
        ),
        (
            "ohpm-rs",
            native_builder(settings.ohpm_path.as_deref(), &rust),
            "--version",
            Group::Languages,
        ),
        (
            "NDK",
            Some(named(ndk.map(|d| d.join("llvm/bin")).as_deref(), "clang")),
            "--version",
            Group::Languages,
        ),
    ] {
        cancelled(cancel)?;
        let Some(command) = command else {
            checks.push(row(group, name, Status::Missing, "", Action::Toolchains));
            continue;
        };
        let (status, detail) = match r.run(&command, &[arg]) {
            Ok(s) => match version(&s) {
                Some(v) => (Status::Passed, v),
                None => (Status::Failed, String::new()),
            },
            Err(status) => (status, String::new()),
        };
        let mut check = row(group, name, status, detail, Action::Toolchains);
        // Keep a broken configured tool visible and separately test the SDK alternative.
        if status != Status::Passed {
            let candidate = match name {
                "Hvigor" => bundled("tools/hvigor/bin").map(|p| named(Some(&p), "hvigorw")),
                "Node.js" => bundled("tools/node/bin").map(|p| named(Some(&p), "node")),
                "HDC" => dirs
                    .first()
                    .map(|p| named(Some(&p.join("toolchains")), "hdc")),
                _ => None,
            };
            if let Some(candidate) = candidate.filter(|p| *p != command && p.is_file()) {
                cancelled(cancel)?;
                if let Ok(output) = r.run(&candidate, &[arg])
                    && let Some(v) = version(&output)
                {
                    check.suggested_path = Some(candidate);
                    check.detail = v;
                }
            }
        }
        checks.push(check);
    }
    cancelled(cancel)?;
    if dirs.is_empty() {
        checks.push(row(Group::Sdk, "sdk", Status::Missing, "", Action::Sdk))
    } else {
        checks.extend(dirs.iter().map(|p| sdk_check(p)));
    }
    // Standalone HarmonyOS installations do not require cross-platform tooling.
    let cross = &settings.arkui_x;
    if *cross != Default::default() {
        let health = crate::arkui_x::health(cross, cancel)?;
        for (name, ready, enabled) in [
            ("ArkUI-X SDK", health.sdk, true),
            ("ace", health.ace, true),
            ("Android SDK", health.android_sdk, true),
            ("adb", health.adb, true),
            ("Xcode", health.xcode, cfg!(target_os = "macos")),
            ("simctl", health.simctl, cfg!(target_os = "macos")),
        ] {
            if enabled {
                let status = if ready {
                    Status::Passed
                } else {
                    Status::Missing
                };
                checks.push(row(Group::Tools, name, status, "", Action::Toolchains));
            }
        }
    }
    Ok(Report {
        checks,
        timestamp: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    })
}

// Keep timing and severity. Raw log text may contain paths, source code,
// environment values, command arguments, access tokens or private host names.
fn sanitized(line: &str) -> Option<String> {
    let mut fields = line.split(']');
    let time = fields.next()?.strip_prefix('[')?;
    if time.is_empty()
        || time.len() > 36
        || !time
            .bytes()
            .all(|b| b.is_ascii_digit() || b" :+-TZ.".contains(&b))
    {
        return None;
    }
    let severity = fields.next()?.trim().strip_prefix('[')?;
    if !matches!(
        severity,
        "INFO" | "WARN" | "WARNING" | "ERROR" | "Info" | "Warning" | "Error"
    ) {
        return None;
    }
    Some(format!("[{time}] [{severity}] [redacted]\n"))
}

pub(super) fn export(report: &Report, logs: &[String], archive: &Path) -> CoreResult<()> {
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        let dir = archive.parent().ok_or("Missing output directory")?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        let mut zip = zip::ZipWriter::new(&mut temp);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("environment.json", options)?;
        serde_json::to_writer_pretty(&mut zip, report)?;
        zip.start_file("diagnostic.log", options)?;
        for check in &report.checks {
            writeln!(zip, "{:?} {} {:?}", check.group, check.name, check.status)?;
        }
        for line in logs.iter().filter_map(|l| sanitized(l)) {
            zip.write_all(line.as_bytes())?;
        }
        zip.finish()?;
        temp.persist(archive)?;
        Ok(())
    };
    write().map_err(|e| CoreError::ProcessFailed(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removes_log_payloads_and_process_noise_from_export() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("report.zip");
        let detail = version("openjdk version \"25.0.2\" 2026-01-20\nprivate").unwrap();
        assert_eq!(detail, "25.0.2");
        assert_eq!(version("Ver: 3.2.0f").unwrap(), "3.2.0f");
        let mut report = Report {
            timestamp: 1,
            checks: vec![row(
                Group::Tools,
                "JDK",
                Status::Passed,
                detail,
                Action::Toolchains,
            )],
        };
        report.checks[0].suggested_path = Some("/Users/private/tools/alternative".into());
        export(
            &report,
            &[
                "[2026-01-01T00:00:00Z] [ERROR] [private] token=private /Users/test".into(),
                "[bad] [ERROR] private".into(),
            ],
            &archive,
        )
        .unwrap();
        let mut zip = zip::ZipArchive::new(fs::File::open(&archive).unwrap()).unwrap();
        for file in ["environment.json", "diagnostic.log"] {
            let mut text = String::new();
            zip.by_name(file)
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            assert!(!text.contains("private") && !text.contains("/Users"));
            assert!(text.contains("JDK"));
            if file.ends_with(".log") {
                assert!(text.contains("[ERROR]"));
            }
        }
    }

    #[test]
    fn discovers_each_api_and_identifies_missing_components() {
        let dir = tempfile::tempdir().unwrap();
        for api in ["12", "api14"] {
            fs::create_dir_all(dir.path().join(api).join("ets/api")).unwrap()
        }
        let paths = sdk_paths(dir.path());
        assert_eq!(paths.len(), 2);
        assert!(sdk_check(&paths[0]).detail.contains("API 12"));
        assert_eq!(
            project_sdk_health(dir.path()),
            [(12, Status::Incomplete), (14, Status::Incomplete)]
        );
        for d in ["native/sysroot", "previewer", "toolchains"] {
            fs::create_dir_all(paths[0].join(d)).unwrap();
        }
        fs::write(named(Some(&paths[0].join("toolchains")), "hdc"), "").unwrap();
        assert_eq!(
            project_sdk_health(dir.path()),
            [(12, Status::Passed), (14, Status::Incomplete)]
        );
        let check = sdk_check(&paths[1]);
        assert_eq!(check.status, Status::Incomplete);
        assert!(check.detail.contains("API 14") && check.detail.contains("native/sysroot"));
    }
    #[test]
    fn diagnostics_honor_explicit_tools_and_proxy_precedence() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_str().unwrap();
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin).unwrap();
        assert_eq!(language_bin(Some(home), "CARGO_HOME"), Some(bin.clone()));
        assert_eq!(language_bin(Some(home), "CANGJIE_HOME"), Some(bin.clone()));
        let git = bin.join("git-custom");
        let prefs = IdePreferences {
            git: git.to_string_lossy().into_owned(),
            http_proxy: "http://ide.invalid:8080".into(),
            ..Default::default()
        };
        assert_eq!(tool(Some(&prefs.git), None, "git"), git);
        assert_eq!(
            diagnostic_proxy(Some(" http://sdk.invalid "), &prefs),
            Some("http://sdk.invalid")
        );
        assert_eq!(
            diagnostic_proxy(Some(" "), &prefs),
            Some(prefs.http_proxy.as_str())
        );
        assert_eq!(diagnostic_proxy(None, &Default::default()), None);
    }

    #[test]
    fn native_diagnostics_follow_the_builder_search_order() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_owned();
        let cargo = home.join("custom/bin");
        let path = home.join("path");
        let fallback = home.join(".cargo/bin");
        for dir in [&cargo, &path, &fallback] {
            fs::create_dir_all(dir).unwrap();
        }
        let dirs = rust_dirs(
            Some(cargo.clone()),
            &env::join_paths([Path::new("."), path.as_path()]).unwrap(),
            Some(home.clone()),
        );
        let install = |dir: &Path, name: &str| {
            let mut file = dir.join(name);
            if cfg!(windows) {
                file.set_extension("exe");
            }
            fs::write(&file, "").unwrap();
            file
        };
        let ohpm = install(&cargo, "ohpm");
        assert_eq!(native_builder(ohpm.to_str(), &dirs), None);
        let default = install(&fallback, "ohpm-rs");
        assert_eq!(native_builder(None, &dirs), Some(default));
        let alias = install(&path, "ohpmrs");
        assert_eq!(native_builder(ohpm.to_str(), &dirs), Some(alias));
        let configured = install(&cargo, "ohpm-rs");
        assert_eq!(native_builder(None, &dirs), Some(configured));
        let explicit = install(&home, "ohpmrs");
        let setting = format!("  {}  ", explicit.display());
        assert_eq!(
            native_builder(Some(&setting), &dirs),
            Some(explicit.clone())
        );
        fs::remove_file(explicit).unwrap();
        assert_eq!(native_builder(Some(&setting), &dirs), None);
    }

    #[test]
    fn cancelled_scan_launches_no_probes() {
        assert!(
            check(
                &Default::default(),
                &Default::default(),
                None,
                None,
                &AtomicBool::new(true)
            )
            .is_err()
        );
    }
    #[test]
    fn checks_the_configured_registry_without_including_its_url_in_the_report() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/secret", server.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut buf = [0; 1024];
            let _ = stream.read(&mut buf).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
        });
        let checks = network(Some(&url), None);
        assert_eq!(checks[1].status, Status::Passed);
        assert!(!format!("{checks:?}").contains("secret"));
        handle.join().unwrap();
    }
}
