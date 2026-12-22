//! Isolated ACE/diagnostic subprocesses. No shell, no global "ace config" writes.
use super::*;
use regex::Regex;
use std::{
    io::{Read, Write},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// ACE asks for the platform and, for new library/native projects, the
/// installed SDK menu index. Answer only known prompts; never pick a version by position.
pub(super) struct Answers<'a> {
    pub platforms: Platforms,
    pub module: &'a str,
    pub new: Option<&'a open_deveco_core::NewProjectConfig>,
}

impl Answers<'_> {
    fn reply(&self, prompt: &str) -> CoreResult<Option<String>> {
        let prompt = prompt.to_ascii_lowercase();
        if prompt.contains("select the project platform") {
            return Ok(Some(
                match (self.platforms.android, self.platforms.ios) {
                    (true, true) => "1",
                    (true, false) => "2",
                    (false, true) => "3",
                    _ => return Err(invalid("No ArkUI-X platform selected")),
                }
                .into(),
            ));
        }
        if prompt.contains("enter the number of modules") {
            return Ok(Some("1".into()));
        }
        if prompt.contains("enter the modify module name")
            || prompt.contains("enter the module name")
        {
            return Ok(Some(self.module.into()));
        }
        let Some(new) = self.new else { return Ok(None) };
        let answer = if prompt.contains("enter the project name") {
            new.project_name.clone()
        } else if prompt.contains("enter the bundlename") {
            new.bundle_name.clone()
        } else if prompt.contains("enter the runtimeos") {
            "2".into()
        } else if prompt.contains("select the framework integration") {
            "1".into()
        } else if let Some((_, menu)) = prompt.split_once("select the compile sdk") {
            let wanted = crate::scanner::parse_sdk_api(&new.options.compile_sdk);
            let choice = Regex::new(r"(\d+):\s*([^;,]+)").unwrap();
            choice
                .captures_iter(menu)
                .find_map(|item| {
                    let value = item[2]
                        .trim()
                        .trim_end_matches("):")
                        .trim_start_matches("api ")
                        .trim_start_matches("api");
                    (crate::scanner::parse_sdk_api(value) == wanted).then(|| item[1].to_owned())
                })
                .ok_or_else(|| {
                    invalid(format!(
                        "ACE does not offer SDK {}",
                        new.options.compile_sdk
                    ))
                })?
        } else {
            return Ok(None);
        };
        Ok(Some(answer))
    }
}

fn terminate(child: &mut Child) {
    #[cfg(unix)]
    {
        // SAFETY: this live child is the leader of the process group created below.
        // The PID cannot be reused until the child is reaped.
        unsafe {
            libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    if let Err(e) = Command::new("taskkill.exe")
        .args(["/F", "/T", "/PID", &child.id().to_string()])
        .output()
    {
        log::warn!("Could not stop ArkUI-X process tree: {e}");
    }
    let _ = child.kill();
    if let Err(e) = child.wait() {
        log::warn!("Cannot reap ArkUI-X process: {e}");
    }
}

pub(super) fn run(
    exe: &Path,
    args: &[&str],
    cwd: &Path,
    tools: &Tools,
    answers: Option<Answers<'_>>,
    cancel: &AtomicBool,
    timeout: Duration,
) -> CoreResult<String> {
    check(cancel)?;
    let capture = tempfile::NamedTempFile::new().map_err(failed)?;
    let mut read = capture.reopen().map_err(failed)?;
    let sink = || {
        capture
            .as_file()
            .try_clone()
            .map(Stdio::from)
            .map_err(failed)
    };
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(cwd)
        .stdout(sink()?)
        .stderr(sink()?)
        .stdin(if answers.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    if let Some(root) = &tools.sdk_path {
        cmd.env("ARKUI_X_SDK_HOME", root)
            .env("ARKUIX_SDK_HOME", root);
    }
    if let Some(path) = &tools.android_sdk_path {
        cmd.env("ANDROID_HOME", path).env("ANDROID_SDK_ROOT", path);
    }
    if let Some(path) = &tools.xcode_path {
        cmd.env("DEVELOPER_DIR", tools::developer(Path::new(path)));
    }
    let ansi = Regex::new(r"\x1b\[[0-9;?]*[a-zA-Z]").unwrap();
    let mut child = cmd
        .spawn()
        .map_err(|e| failed(format!("{}: {e}", exe.display())))?;
    let start = Instant::now();
    let mut bytes = Vec::new();
    let mut offset = 0;
    let mut answered = std::collections::HashSet::new();
    let result = (|| {
        loop {
            check(cancel)?;
            if start.elapsed() >= timeout {
                return Err(failed("ArkUI-X command timed out"));
            }
            let status = child.try_wait().map_err(failed)?;
            Read::by_ref(&mut read)
                .take(256 * 1024)
                .read_to_end(&mut bytes)
                .map_err(failed)?;
            if bytes.len() >= 256 * 1024 {
                return Err(failed("ArkUI-X command output limit exceeded"));
            }
            if let Some(status) = status {
                if !status.success() {
                    return Err(failed(format!("{} exited with {status}", exe.display())));
                }
                return Ok(String::from_utf8_lossy(&bytes).into_owned());
            }
            if let Some(answers) = &answers
                && offset < bytes.len()
            {
                let text = String::from_utf8_lossy(&bytes[offset..]);
                let text = ansi.replace_all(&text, "");
                let prompt = text.trim_end().lines().next_back().unwrap_or_default();
                if prompt.ends_with(':')
                    && let Some(line) = answers.reply(prompt)?
                {
                    if !answered.insert(prompt.trim().to_owned()) || answered.len() > 10 {
                        return Err(failed("ACE rejected the supplied project options"));
                    }
                    let input = child
                        .stdin
                        .as_mut()
                        .ok_or_else(|| failed("ACE input unavailable"))?;
                    writeln!(input, "{line}").map_err(failed)?;
                    offset = bytes.len();
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    })();
    if result.is_err() && matches!(child.try_wait(), Ok(None)) {
        terminate(&mut child);
    }
    result
}
