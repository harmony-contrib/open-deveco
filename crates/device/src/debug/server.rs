//! A managed server lives only in the selected debug application's HDC mount.
//! Platforms which prohibit execution there must reject the session.
use super::{invalid, track};
use crate::hdc;
use open_deveco_core::{CoreError, CoreResult, DebugServer, ToolchainSettings};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};

const CACHE: &str = "data/storage/el2/base/cache";

fn failed(what: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(format!("Application lldb-server: {what}"))
}

fn sdk_server(tc: &ToolchainSettings, supplied: &Path) -> CoreResult<PathBuf> {
    let path = supplied.canonicalize().map_err(failed)?;
    let trusted = [tc.ndk_path.as_ref(), tc.sdk_path.as_ref()]
        .into_iter()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .flat_map(|root| {
            [
                "",
                "native",
                "openharmony/native",
                "default/openharmony/native",
            ]
            .map(|suffix| Path::new(root).join(suffix))
        })
        .filter_map(|p| p.canonicalize().ok())
        .any(|root| {
            let Some(parent) = path.parent() else {
                return false;
            };
            let Some(target @ ("aarch64-linux-ohos" | "arm-linux-ohos" | "x86_64-linux-ohos")) =
                parent.file_name().and_then(|name| name.to_str())
            else {
                return false;
            };
            if root.ends_with("openharmony/native")
                && root
                    .ancestors()
                    .nth(2)
                    .is_some_and(|sdk| sdk.join("hms/native/lldb").join(target) == parent)
            {
                return true;
            }
            let clang = root.join("llvm/lib/clang");
            let Some(version) = parent.ancestors().nth(2) else {
                return false;
            };
            version.parent() == Some(clang.as_path())
                && ["bin", "lib"]
                    .iter()
                    .any(|dir| version.join(dir).join(target) == parent)
        });
    if !trusted || !path.ends_with("lldb-server") || !path.is_file() {
        return Err(invalid(
            "Select an lldb-server from the configured SDK or NDK",
        ));
    }
    Ok(path)
}

struct Server {
    tc: ToolchainSettings,
    device: String,
    bundle: String,
    dir: String,
    stopped: bool,
}

impl Server {
    fn shell(&self, command: &str, expected: &str) -> CoreResult<()> {
        let result = hdc::run_cancellable(
            &self.tc,
            &self.device,
            &["shell", "-b", &self.bundle, command],
            &AtomicBool::new(false),
            Duration::from_secs(12),
        );
        if result.is_ok_and(|out| out.trim() == expected) {
            Ok(())
        } else {
            Err(failed(format!(
                "sandbox did not confirm '{expected}'; check application debug permissions and SDK compatibility"
            )))
        }
    }
}

impl DebugServer for Server {
    fn stop(&mut self) -> CoreResult<()> {
        if self.stopped {
            return Ok(());
        }
        self.stopped = true;
        let dir = &self.dir;
        // No wildcard deletion. Check the inode, not just a recycled PID or
        // the executable name supplied by the process.
        self.shell(
            &format!(
                r#"[ "$(realpath {dir})" = "$PWD/{dir}" ] && cd {dir} || exit 1
if [ -s pid ]; then
    p=$(cat pid)
    case "$p" in ''|*[!0-9]*) exit 1;; esac
    [ "$p" -gt 1 ] || exit 1
    if kill -0 "$p" 2>/dev/null; then
        [ /proc/"$p"/exe -ef ./lldb-server ] || exit 1
        kill "$p" || exit 1
    fi
fi
rm -f lldb-server pid ready && cd .. && rmdir {} && echo cleaned"#,
                dir.rsplit('/').next().unwrap()
            ),
            "cleaned",
        )
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            log::warn!("Failed to release LLDB server: {e}");
        }
    }
}

pub(crate) fn start(
    tc: ToolchainSettings,
    id: &str,
    bundle: &str,
    server: &Path,
    pid: u32,
    port: u16,
) -> CoreResult<Box<dyn DebugServer>> {
    if port == 0 {
        return Err(invalid("Invalid LLDB port"));
    }
    let server = sdk_server(&tc, server)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut File::open(&server).map_err(failed)?, &mut hash).map_err(failed)?;
    let digest = format!("{:x}", hash.finalize());
    let server = server
        .to_str()
        .ok_or_else(|| invalid("Invalid SDK executable path"))?;
    // Keep checking the same process identity throughout transfer and startup.
    // No extra Connect Server subscription: it belongs to the Ark engine.
    let mut monitor = track(tc.clone(), id, bundle, pid, false)?;
    let dir = format!("{CACHE}/open-deveco-{}", uuid::Uuid::new_v4());
    let mut guard = Server {
        tc,
        device: id.into(),
        bundle: bundle.into(),
        dir: dir.clone(),
        stopped: true,
    };
    guard.shell(
        &format!(
            r#"[ "$(realpath {CACHE})" = "$PWD/{CACHE}" ] && mkdir -m 700 {dir} && echo created"#
        ),
        "created",
    )?;
    guard.stopped = false;
    monitor.snapshot()?;
    hdc::run_cancellable(
        &guard.tc,
        id,
        &[
            "file",
            "send",
            "-b",
            bundle,
            server,
            &format!("{dir}/lldb-server"),
        ],
        &AtomicBool::new(false),
        Duration::from_secs(45),
    )
    .map_err(|_| failed("could not send the SDK server into the debug sandbox"))?;
    monitor.snapshot()?;
    // --pipe reports readiness without consuming the only LLDB connection.
    guard.shell(&format!(
        r#"[ "$(realpath {dir}/lldb-server)" = "$PWD/{dir}/lldb-server" ] && cd {dir} || exit 1
[ "$(sha256sum lldb-server | cut -d' ' -f1)" = "{digest}" ] && chmod 700 lldb-server || exit 1
set -C
nohup ./lldb-server gdbserver --pipe 3 --attach {pid} 127.0.0.1:{port} 3>ready </dev/null >/dev/null 2>&1 &
p=$!
echo "$p" >pid || exit 1
n=0
while [ "$n" -lt 100 ] && kill -0 "$p" 2>/dev/null; do
    if [ -s ready ]; then echo listening; exit 0; fi
    sleep 0.05
    n=$((n+1))
done"#), "listening")?;
    monitor.snapshot()?;
    monitor.stop()?;
    Ok(Box::new(guard))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn trusts_only_sdk_device_servers() {
        let tmp = tempfile::tempdir().unwrap();
        let tc = ToolchainSettings {
            sdk_path: Some(tmp.path().display().to_string()),
            ..Default::default()
        };
        for (prefix, allowed) in [
            ("default/openharmony/native/llvm/lib/clang/15/bin", true),
            ("default/hms/native/lldb", true),
            ("project/llvm", false),
        ] {
            let root = tmp.path().join(prefix).join("aarch64-linux-ohos");
            fs::create_dir_all(&root).unwrap();
            let path = root.join("lldb-server");
            fs::write(&path, "mock").unwrap();
            assert_eq!(sdk_server(&tc, &path).is_ok(), allowed);
        }
    }

    #[cfg(unix)]
    #[test]
    fn uses_debug_mount_for_every_step_and_rolls_back_on_rejection() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("default/openharmony/native")).unwrap();
        let hdc = root.join("hdc");
        let server = root.join("default/hms/native/lldb/aarch64-linux-ohos/lldb-server");
        fs::create_dir_all(server.parent().unwrap()).unwrap();
        fs::write(&server, "mock").unwrap();
        fs::write(
            &hdc,
            r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
[ "$1" = "-t" ] && [ "$2" = "dev" ] || exit 1
shift 2
printf '%s\n' "$*" >> calls
case "$*" in
    'track-jpid -a')
        printf '0011\n81 org.app debug\n'
        exec sleep 20;;
    'shell -b org.app '*'mkdir -m 700 '*) echo created;;
    'file send -b org.app '*) echo success;;
    'shell -b org.app '*'--attach 81 127.0.0.1:5041'*)
        if [ -f reject ]; then echo denied; else echo listening; fi;;
    'shell -b org.app '*'echo cleaned') echo cleaned;;
    *) exit 1;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&hdc, fs::Permissions::from_mode(0o700)).unwrap();
        let tc = ToolchainSettings {
            sdk_path: Some(root.display().to_string()),
            hdc_path: Some(hdc.display().to_string()),
            ..Default::default()
        };
        assert!(start(tc.clone(), "dev", "org.evil", &server, 81, 5041).is_err());
        assert_eq!(
            fs::read_to_string(root.join("calls")).unwrap().trim(),
            "track-jpid -a"
        );
        let mut guard = start(tc.clone(), "dev", "org.app", &server, 81, 5041).unwrap();
        guard.stop().unwrap();
        drop(guard);
        fs::write(root.join("reject"), "").unwrap();
        assert!(start(tc, "dev", "org.app", &server, 81, 5041).is_err());
        let calls = fs::read_to_string(root.join("calls")).unwrap();
        assert_eq!(calls.matches("echo cleaned").count(), 2);
        assert_eq!(calls.matches("file send -b org.app ").count(), 2);
        assert!(!calls.contains("/data/local/tmp"));
    }
}
