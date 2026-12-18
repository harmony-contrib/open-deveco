//! Device-side application enumeration and session-owned LLDB servers.
use crate::hdc::{exec_hdc_shell, resolve_hdc, run_hdc};
use open_deveco_core::{CoreError, CoreResult, DebugServer, DeviceProcessInfo, ToolchainSettings};
use std::path::{Path, PathBuf};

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

struct Server {
    hdc: PathBuf,
    device: String,
    dir: String,
    stopped: bool,
}
impl Server {
    // Scripts contain only a generated directory and typed integer arguments.
    fn run(&self, script: &str) -> CoreResult<String> {
        exec_hdc_shell(&self.hdc, &self.device, &[script], false)
    }
}
impl DebugServer for Server {
    fn stop(&mut self) -> CoreResult<()> {
        if std::mem::replace(&mut self.stopped, true) {
            return Ok(());
        }
        let out = self.run(&format!(
            r#"cd {0} || exit 1
if test -s pid; then
    p=$(cat pid)
    case "$p" in ''|*[!0-9]*) exit 1;; esac
    if test "$(readlink /proc/$p/exe)" = "{0}/lldb-server"; then kill "$p" || exit 1; fi
fi
rm -f lldb-server pid ready output && cd / && rmdir {0} && echo cleaned"#,
            self.dir
        ))?;
        if out.trim() != "cleaned" {
            return Err(CoreError::ProcessFailed(format!("LLDB cleanup: {out}")));
        }
        Ok(())
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            log::warn!("Failed to release LLDB server: {e}")
        }
    }
}

pub(super) fn start(
    tc: ToolchainSettings,
    id: &str,
    server: &Path,
    pid: u32,
    port: u16,
) -> CoreResult<Box<dyn DebugServer>> {
    device(id)?;
    if pid <= 1 || port == 0 || !server.is_file() {
        return Err(invalid("Invalid LLDB target, port or executable"));
    }
    let hdc = resolve_hdc(&tc)?;
    let dir = format!("/data/local/tmp/open-deveco-{}", uuid::Uuid::new_v4());
    let out = exec_hdc_shell(
        &hdc,
        id,
        &[&format!("mkdir -m 700 {dir} && echo created")],
        true,
    )?;
    if out.trim() != "created" {
        return Err(CoreError::ProcessFailed(format!(
            "Create LLDB directory: {out}"
        )));
    }
    let guard = Server {
        hdc,
        device: id.into(),
        dir,
        stopped: false,
    };
    push(&tc, id, server, &format!("{}/lldb-server", guard.dir))?;
    // --pipe reports the listening port without consuming the sole GDB connection.
    let out = guard.run(&format!(
        r#"cd {} && chmod 700 lldb-server || exit 1
nohup ./lldb-server gdbserver --pipe 3 --attach {pid} 127.0.0.1:{port} 3>ready </dev/null >output 2>&1 &
p=$!
echo "$p" >pid
n=0
while test "$n" -lt 100 && kill -0 "$p" 2>/dev/null; do
    if test -s ready; then echo listening; exit 0; fi
    sleep 0.05
    n=$((n+1))
done
cat output"#,
        guard.dir
    ))?;
    if out.trim() != "listening" {
        return Err(CoreError::ProcessFailed(format!(
            "lldb-server failed to listen on {port}: {out}"
        )));
    }
    Ok(Box::new(guard))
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
