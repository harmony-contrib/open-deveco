//! Device-side application enumeration and session-owned LLDB servers.
use crate::hdc::{exec_hdc_shell, resolve_hdc, run_hdc};
use open_deveco_core::{CoreError, CoreResult, DeviceProcessInfo, ToolchainSettings};
use std::path::Path;

mod instances;
mod monitor;
mod server;

pub(super) use monitor::track;
pub(super) use server::start;

fn invalid(s: &str) -> CoreError {
    CoreError::InvalidInput(s.into())
}

pub(super) fn device(id: &str) -> CoreResult<()> {
    if id.is_empty() || id.starts_with('-') || id.contains(char::is_whitespace) || id.contains('\0')
    {
        return Err(invalid("Invalid device ID"));
    }
    Ok(())
}

pub(super) fn processes(tc: &ToolchainSettings, id: &str) -> CoreResult<Vec<DeviceProcessInfo>> {
    device(id)?;
    let output = exec_hdc_shell(&resolve_hdc(tc)?, id, &["ps", "-ef"], false)?;
    parse(&output)
}

fn parse(output: &str) -> CoreResult<Vec<DeviceProcessInfo>> {
    let mut rows = output.lines().filter(|s| !s.trim().is_empty());
    let fields = rows
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>();
    let column = |choices: &[&str]| {
        fields
            .iter()
            .position(|s| choices.contains(s))
            .ok_or_else(|| invalid("Unrecognized hdc ps -ef columns"))
    };
    let (uid, pid, cmd) = (
        column(&["UID", "USER"])?,
        column(&["PID"])?,
        column(&["CMD", "COMMAND", "NAME", "ARGS"])?,
    );
    let mut processes = Vec::new();
    for row in rows {
        let words = row.split_whitespace().collect::<Vec<_>>();
        let (Some(&user), Some(&name), Some(pid)) = (
            words.get(uid),
            words.get(cmd),
            words.get(pid).and_then(|s| s.parse::<u32>().ok()),
        ) else {
            continue;
        };
        let bundle = name.split(':').next().unwrap_or_default();
        if pid <= 1
            || !bundle.contains('.')
            || !bundle.starts_with(|c: char| c.is_ascii_alphabetic())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-:".contains(&b))
        {
            continue;
        }
        processes.push(DeviceProcessInfo {
            pid,
            bundle_name: name.into(),
            user: user.into(),
        });
    }
    processes.sort_by(|a, b| a.bundle_name.cmp(&b.bundle_name).then(a.pid.cmp(&b.pid)));
    Ok(processes)
}

fn token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/:@+".contains(&b))
}
pub(super) fn shell(tc: &ToolchainSettings, id: &str, cmd: &[&str]) -> CoreResult<String> {
    device(id)?;
    if cmd.is_empty() || !cmd.iter().all(|s| token(s)) || cmd[0].starts_with('-') {
        return Err(invalid("Expected a command with literal arguments"));
    }
    exec_hdc_shell(&resolve_hdc(tc)?, id, cmd, true)
}
pub(super) fn push(tc: &ToolchainSettings, id: &str, local: &Path, remote: &str) -> CoreResult<()> {
    device(id)?;
    if !remote.starts_with('/')
        || !token(remote)
        || remote.split('/').any(|p| p == "..")
        || !local.is_file()
    {
        return Err(invalid("Invalid upload path"));
    }
    let path = local
        .canonicalize()
        .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    let path = path
        .to_str()
        .ok_or_else(|| invalid("Invalid upload path"))?;
    run_hdc(
        tc,
        &["-t", id, "file", "send", path, remote].map(String::from),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_application_processes_by_header_and_preserves_worker_pids() {
        let rows=parse("UID PID PPID C STIME TTY TIME CMD\r\nroot 1 0 0 0 ? 0 init\n100 72 0 0 0 ? 0 org.demo.app:worker --flag\n100 66 0 0 0 ? 0 org.demo.app\nroot 80 0 0 0 ? 0 /bin/native.so\nbad row").unwrap();
        assert_eq!(rows.iter().map(|r| r.pid).collect::<Vec<_>>(), [66, 72]);
        assert_eq!(rows[0].user, "100");
        assert_eq!(rows[1].bundle_name, "org.demo.app:worker");
        assert_eq!(
            parse("PID USER COMMAND\n8 u0 com.example").unwrap()[0].pid,
            8
        );
        assert!(parse("permission denied").is_err());
    }
    #[test]
    fn rejects_unsafe_arguments_before_starting_hdc() {
        let tc = ToolchainSettings::default();
        assert!(shell(&tc, "id", &["uname", "-m;pwd"]).is_err());
        assert!(shell(&tc, "", &["uname"]).is_err());
        assert!(push(&tc, "id", Path::new("Cargo.toml"), "/tmp/../x").is_err());
    }
}
