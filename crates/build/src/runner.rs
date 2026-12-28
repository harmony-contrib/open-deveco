//! 跨平台异步/流式子进程调度器（支持实时输出采集、超时控制与取消令牌）。

pub(super) mod cloud;
use std::env;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use open_deveco_core::{CoreError, CoreResult, ToolchainSettings};

#[derive(Debug, Clone)]
pub(crate) struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub extra_env: Vec<(String, String)>,
    pub extra_path_dirs: Vec<PathBuf>,
    pub timeout: Duration,
    /// Stop a persistent watch after the first successful compilation.
    pub initial_compile_only: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct CommandOutput {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
    pub lines: Vec<String>,
    /// The final Arkdown summary on stdout, isolated from concurrent stderr.
    pub outputs: Vec<String>,
    pub elapsed_ms: u64,
}

impl CommandOutput {
    pub fn success(&self) -> bool {
        !self.timed_out && !self.cancelled && self.exit_code == Some(0)
    }
}

pub(crate) fn push_stream_line(buf: &Arc<Mutex<Vec<String>>>, line: impl Into<String>) {
    let mut guard = buf.lock().unwrap_or_else(|e| e.into_inner());
    guard.push(line.into());
    if guard.len() > 2000 {
        let drop_len = guard.len() - 2000;
        guard.drain(0..drop_len);
    }
}

pub(crate) fn extend_environment(
    extra_env: &mut Vec<(String, String)>,
    environment: &[(String, String)],
) -> CoreResult<()> {
    for (key, value) in environment {
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || value.contains('\0')
        {
            return Err(CoreError::InvalidInput(
                "Invalid environment variable".into(),
            ));
        }
        extra_env.push((key.clone(), value.clone()));
    }
    Ok(())
}

pub(crate) fn toolchain_env_and_paths(
    toolchain: &ToolchainSettings,
) -> (Vec<(String, String)>, Vec<PathBuf>) {
    let mut env_pairs = Vec::new();
    let mut path_dirs = Vec::new();

    if let Some(sdk) = toolchain
        .sdk_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        env_pairs.push(("DEVECO_SDK_HOME".to_owned(), sdk.to_owned()));
        env_pairs.push(("OHOS_SDK_HOME".to_owned(), sdk.to_owned()));
        let sdk_path = Path::new(sdk);
        // OpenHarmony uses a versioned SDK base. Keep a separately configured
        // base intact when the selected SDK is the bundled HarmonyOS SDK.
        if !sdk_path.join("default/openharmony").is_dir() {
            let base = if sdk_path.join("ets/oh-uni-package.json").is_file() {
                sdk_path.parent().unwrap_or(sdk_path)
            } else {
                sdk_path
            };
            env_pairs.push((
                "OHOS_BASE_SDK_HOME".to_owned(),
                base.to_string_lossy().into_owned(),
            ));
        }
        path_dirs.push(sdk_path.join("toolchains"));
        path_dirs.push(
            sdk_path
                .join("default")
                .join("openharmony")
                .join("toolchains"),
        );
        path_dirs.push(sdk_path.join("default").join("hms").join("toolchains"));
    }

    if let Some(java) = toolchain
        .java_home
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        env_pairs.push(("JAVA_HOME".to_owned(), java.to_owned()));
        path_dirs.push(Path::new(java).join("bin"));
    }

    for tool_opt in [&toolchain.node_path, &toolchain.arkdown_path] {
        if let Some(tool) = tool_opt.as_deref().filter(|s| !s.trim().is_empty())
            && let Some(parent) = Path::new(tool).parent()
            && !parent.as_os_str().is_empty()
        {
            path_dirs.push(parent.to_path_buf());
        }
    }
    if let Some(cargo_home) = env::var_os("CARGO_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        path_dirs.push(cargo_home.join("bin"));
    }

    if let Some(jobs) = toolchain.build_jobs {
        for key in ["RAYON_NUM_THREADS", "CMAKE_BUILD_PARALLEL_LEVEL"] {
            env_pairs.push((key.into(), jobs.to_string()));
        }
    }
    (env_pairs, path_dirs)
}

pub(crate) fn resolve_executable(
    explicit: Option<&str>,
    names: &[&str],
    extra_dirs: &[PathBuf],
) -> Option<PathBuf> {
    use open_deveco_core::path::{expand_user_input_path, resolve_executable as find};
    if let Some(raw) = explicit.filter(|v| !v.trim().is_empty()) {
        return find(&expand_user_input_path(raw), extra_dirs);
    }
    names
        .iter()
        .find_map(|name| find(Path::new(name), extra_dirs))
}

pub(crate) fn run_streaming_command(
    spec: &CommandSpec,
    stream_buf: &Arc<Mutex<Vec<String>>>,
    cancel_flag: &Arc<AtomicBool>,
) -> CoreResult<CommandOutput> {
    let start = Instant::now();
    let mut cmd = Command::new(&spec.program);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.args(&spec.args)
        .stdin(Stdio::null())
        .current_dir(&spec.cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let android_secrets = ["ARKUIX_STORE_PASS", "ARKUIX_KEY_PASS"];
    let signing = spec
        .args
        .iter()
        .any(|v| matches!(v.as_str(), "env:ARKUIX_STORE_PASS" | "-storepass:env"))
        && spec
            .program
            .file_stem()
            .is_some_and(|s| s == "apksigner" || s == "jarsigner");
    if !signing {
        for key in android_secrets {
            cmd.env_remove(key);
        }
    }
    for (k, v) in &spec.extra_env {
        cmd.env(k, v);
    }

    if !spec.extra_path_dirs.is_empty() {
        let existing = env::var_os("PATH").unwrap_or_default();
        let mut combined = spec.extra_path_dirs.clone();
        combined.extend(env::split_paths(&existing));
        if let Ok(joined) = env::join_paths(combined) {
            cmd.env("PATH", joined);
        }
    }

    // Redact before fan-out to live output, report logs and diagnostics.
    let secrets: Vec<_> = crate::signing::parse_signing_configs(&spec.cwd)
        .unwrap_or_default()
        .into_iter()
        .flat_map(|c| [c.store_password, c.key_password])
        .chain(android_secrets.map(|k| env::var(k).ok().filter(|v| !v.is_empty())))
        .flatten()
        .collect();
    let header = format!("$ {} {}", spec.program.display(), spec.args.join(" "));
    push_stream_line(stream_buf, redact(header, &secrets));

    let mut child = cmd.spawn().map_err(|err| {
        CoreError::ProcessFailed(format!("failed to spawn {}: {err}", spec.program.display()))
    })?;

    let collected = Arc::new(Mutex::new(Vec::<String>::new()));

    let stdout_handle = child.stdout.take().map(|out| {
        let stream = Arc::clone(stream_buf);
        let all = Arc::clone(&collected);
        let secrets = secrets.clone();
        thread::spawn(move || {
            let reader = BufReader::new(out);
            let mut outputs = Vec::new();
            let mut listing = false;
            for line in reader.lines().map_while(Result::ok) {
                let line = redact(line, &secrets);
                if crate::parser::output_header(&line) {
                    listing = true;
                    outputs.clear();
                } else if !line.starts_with("  ") {
                    listing = false;
                }
                if listing {
                    outputs.push(line.clone());
                }
                push_stream_line(&stream, line.clone());
                all.lock().unwrap_or_else(|e| e.into_inner()).push(line);
            }
            outputs
        })
    });

    let stderr_handle = child.stderr.take().map(|err_pipe| {
        let stream = Arc::clone(stream_buf);
        let all = Arc::clone(&collected);
        let secrets = secrets.clone();
        thread::spawn(move || {
            let reader = BufReader::new(err_pipe);
            for line in reader.lines().map_while(Result::ok) {
                let line = redact(line, &secrets);
                push_stream_line(&stream, line.clone());
                all.lock().unwrap_or_else(|e| e.into_inner()).push(line);
            }
        })
    });

    let mut timed_out = false;
    let mut cancelled = false;
    let mut exit_code = None;

    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            cancelled = true;
            terminate(&mut child);
            push_stream_line(stream_buf, "[build] Process cancelled by user");
            break;
        }
        if start.elapsed() >= spec.timeout {
            timed_out = true;
            terminate(&mut child);
            push_stream_line(
                stream_buf,
                format!(
                    "[build] Process timed out after {}s",
                    spec.timeout.as_secs()
                ),
            );
            break;
        }
        // Arkdown signals the end of the first compilation by entering watch
        // mode. The caller also verifies the newly generated symbol table.
        if spec.initial_compile_only
            && collected
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .rev()
                .any(|line| line.trim() == "[arkdown] watching for changes")
        {
            terminate(&mut child);
            exit_code = Some(0);
            break;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                break;
            }
            Ok(None) => thread::sleep(Duration::from_millis(25)),
            Err(err) => {
                terminate(&mut child);
                return Err(CoreError::ProcessFailed(format!(
                    "failed waiting on {}: {err}",
                    spec.program.display()
                )));
            }
        }
    }

    let outputs = stdout_handle
        .map(thread::JoinHandle::join)
        .transpose()
        .map_err(|_| CoreError::ProcessFailed("Build stdout reader panicked".into()))?
        .unwrap_or_default();
    if let Some(h) = stderr_handle {
        h.join()
            .map_err(|_| CoreError::ProcessFailed("Build stderr reader panicked".into()))?;
    }

    let lines = collected.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ok(CommandOutput {
        exit_code,
        timed_out,
        cancelled,
        lines,
        outputs,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

// Arkdown starts SDK helpers which inherit the pipes. Killing only Node can
// leave both reader threads blocked long after a timeout or cancellation.
fn terminate(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // SAFETY: process_group(0) gave this live child its own process group.
        // Its PID cannot be recycled until the parent waits for the child.
        unsafe {
            libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    if let Err(e) = Command::new("taskkill.exe")
        .args(["/F", "/T", "/PID", &child.id().to_string()])
        .output()
    {
        log::warn!("Failed to stop build process tree: {e}");
    }
    let _ = child.kill();
    if let Err(err) = child.wait() {
        log::warn!("Failed to reap build process: {err}");
    }
}

pub(super) const LOCAL_SIGNING_REQUIRED: &str =
    "[sign] Arkdown could not decode the local signing credentials";

pub(super) const HVIGOR_LOCAL_SIGNING_REQUIRED: &str =
    "[sign] Hvigor cannot decode the local signing credentials";

fn redact(mut line: String, secrets: &[String]) -> String {
    // Hvigor emits SGR even when piped. Normalize it before checking for
    // credentials, so a color transition cannot split a sensitive word.
    if line.contains("\x1b[") {
        let mut fields = line.split("\x1b[");
        let mut plain = String::from(fields.next().unwrap_or_default());
        for field in fields {
            let suffix =
                field.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, ';' | ':'));
            if let Some(rest) = suffix.strip_prefix('m') {
                plain.push_str(rest);
            } else {
                plain.push_str("\x1b[");
                plain.push_str(field);
            }
        }
        line = plain;
    }
    // Classify before redaction. Never retain any part of a credential-bearing line.
    if line.trim().starts_with("error: Sign failed: signing configuration error: encrypted signing password is shorter than 32 hexadecimal characters") {
        return LOCAL_SIGNING_REQUIRED.into();
    }
    if line.contains("Error Message: The length of the storePassword or keyPassword field in the signature configuration is less than 32.") {
        return HVIGOR_LOCAL_SIGNING_REQUIRED.into();
    }
    let lower = line.to_ascii_lowercase();
    if lower.contains("password") && !is_unset_env_password_hint(&line) {
        return "[sign] [redacted]".into();
    }
    for secret in secrets {
        line = line.replace(secret, "[redacted]")
    }
    line
}

fn is_unset_env_password_hint(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower.contains('=') {
        return false;
    }
    lower.split_once(" is not set").is_some_and(|(before, _)| {
        let orig_before = &line[..before.len()];
        orig_before
            .trim_end()
            .rsplit([' ', '\t', ':', '(', '[', '\'', '"', '`'])
            .next()
            .is_some_and(|token| {
                token.len() >= 3
                    && token.contains("PASSWORD")
                    && token
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            })
    })
}

#[test]
fn normalizes_hvigor_colors_before_credential_filtering() {
    assert_eq!(
        redact("> hvigor \x1b[32mFinished\x1b[39m".into(), &[]),
        "> hvigor Finished"
    );
    assert_eq!(
        redact("storePass\x1b[1;31mword=hidden".into(), &[]),
        "[sign] [redacted]"
    );
}

#[test]
fn preserves_unset_env_password_hint_while_redacting_values() {
    let hint = "Error: OHOS_STORE_PASSWORD is not set. Export the plaintext debug keystore password, then re-run the build.";
    assert_eq!(redact(hint.into(), &[]), hint);
    assert_eq!(
        redact("storePassword=secret123 is not set".into(), &[]),
        "[sign] [redacted]"
    );
    assert_eq!(
        redact("password: secret123".into(), &[]),
        "[sign] [redacted]"
    );
    assert_eq!(
        redact(
            "OHOS_STORE_PASSWORD is not set (secret123)".into(),
            &["secret123".to_owned()]
        ),
        "OHOS_STORE_PASSWORD is not set ([redacted])"
    );
}

/// A private protocol separate from the live build streams. Never expose the
/// adapter's request, stderr, raw response or authentication errors in logs.
pub(super) fn run_signing_adapter(
    adapter: &Path,
    operation: &'static str,
    request: serde_json::Value,
    cancel: &AtomicBool,
) -> CoreResult<serde_json::Value> {
    use std::io::{Read, Write};
    let failure = || CoreError::ProcessFailed(format!("AGC {operation} failed"));
    if cancel.load(Ordering::Acquire) {
        return Err(failure());
    }
    crate::adapter::check_selected(adapter)?;
    let mut cmd = Command::new(adapter);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .arg(operation)
        .current_dir(adapter.parent().ok_or_else(failure)?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failure())?;
    let mut input = child.stdin.take().ok_or_else(failure)?;
    let output = child.stdout.take().ok_or_else(failure)?;
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let result = input.write_all(request.to_string().as_bytes());
        drop(input);
        let mut buf = vec![];
        let limit = 4 * 1024 * 1024;
        if result.is_ok()
            && output.take(limit + 1).read_to_end(&mut buf).is_ok()
            && buf.len() as u64 <= limit
        {
            let _ = tx.send(buf);
        }
    });
    let start = Instant::now();
    loop {
        if cancel.load(Ordering::Acquire) || start.elapsed() >= Duration::from_secs(90) {
            terminate(&mut child);
            return Err(failure());
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let bytes = rx
                    .recv_timeout(Duration::from_secs(1))
                    .map_err(|_| failure())?;
                return serde_json::from_slice(&bytes).map_err(|_| failure());
            }
            Ok(Some(_)) => return Err(failure()),
            Ok(None) => thread::sleep(Duration::from_millis(25)),
            Err(_) => {
                terminate(&mut child);
                return Err(failure());
            }
        }
    }
}
