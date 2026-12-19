//! Bounded HDC operations for profiler captures. Only the UUID-named files
//! belonging to an acquired session may be removed.
use crate::hdc::run_hdc;
use open_deveco_core::{
    CoreError, CoreResult, ProfileRecorder, ProfileSampleKind as Kind, ProfileTarget,
    ToolchainSettings,
};

fn invalid(msg: &str) -> CoreError {
    CoreError::InvalidInput(msg.to_string())
}
pub(super) fn command(tc: &ToolchainSettings, device: &str, args: &[&str]) -> CoreResult<String> {
    if device.is_empty()
        || device.starts_with('-')
        || device.contains(char::is_whitespace)
        || device.contains('\0')
    {
        return Err(invalid("Invalid device ID"));
    }
    let args = ["-t", device]
        .into_iter()
        .chain(args.iter().copied())
        .map(String::from)
        .collect::<Vec<_>>();
    run_hdc(tc, &args)
}
fn pid(t: &ProfileTarget) -> CoreResult<String> {
    t.pid
        .filter(|p| *p > 1)
        .map(|p| p.to_string())
        .ok_or_else(|| invalid("Missing application PID"))
}
pub(super) fn sample(tc: &ToolchainSettings, t: &ProfileTarget) -> CoreResult<String> {
    match t.kind {
        Kind::Memory => command(tc, &t.device_id, &["shell", "hidumper", "--mem", &pid(t)?]),
        Kind::Network => command(tc, &t.device_id, &["shell", "cat", "/proc/net/dev"]),
        _ => Err(invalid("Unsupported device metric")),
    }
}

pub(super) fn rollup(tc: &ToolchainSettings, device_id: &str, pid: u32) -> CoreResult<String> {
    if pid <= 1 {
        return Err(invalid("Missing application PID"));
    }
    command(
        tc,
        device_id,
        &["shell", "cat", &format!("/proc/{pid}/smaps_rollup")],
    )
}

struct Recording {
    tc: ToolchainSettings,
    device: String,
    data: String,
    report: String,
    native: bool,
    active: bool,
}
impl Recording {
    fn run(&self, args: &[&str]) -> CoreResult<String> {
        command(&self.tc, &self.device, args)
    }
    fn stop(&mut self, discard: bool) -> CoreResult<()> {
        if !std::mem::take(&mut self.active) {
            return Ok(());
        }
        if self.native {
            self.run(&["shell", "hiperf", "record", "--control", "stop"])?;
            if !discard {
                self.run(&[
                    "shell",
                    "hiperf",
                    "report",
                    "-i",
                    &self.data,
                    "--json",
                    "-o",
                    &self.report,
                ])?;
            }
        } else if discard {
            self.run(&["shell", "hitrace", "--trace_finish_nodump"])?;
        } else {
            self.run(&["shell", "hitrace", "--trace_finish", "-o", &self.report])?;
        }
        Ok(())
    }
}
impl ProfileRecorder for Recording {
    fn finish(mut self: Box<Self>) -> CoreResult<String> {
        self.stop(false)?;
        let directory = tempfile::tempdir().map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
        let local = directory.path().join("profile");
        self.run(&[
            "file",
            "recv",
            &self.report,
            local
                .to_str()
                .ok_or_else(|| invalid("Invalid profiler path"))?,
        ])?;
        std::fs::read_to_string(local)
            .map_err(|e| CoreError::ProcessFailed(format!("Cannot read profiler data: {e}")))
    }
}
impl Drop for Recording {
    fn drop(&mut self) {
        if let Err(e) = self.stop(true) {
            log::warn!("Cannot stop profiler: {e}");
        }
        if let Err(e) = self.run(&["shell", "rm", "-f", &self.data, &self.report]) {
            log::warn!("Cannot remove profiler files: {e}");
        }
    }
}

pub(super) fn record(
    tc: ToolchainSettings,
    t: &ProfileTarget,
) -> CoreResult<Box<dyn ProfileRecorder>> {
    let base = format!("/data/local/tmp/open-deveco-{}", uuid::Uuid::new_v4());
    let native = t.kind == Kind::NativeCpu;
    if !matches!(
        t.kind,
        Kind::NativeCpu | Kind::Frame | Kind::Launch | Kind::Trace
    ) {
        return Err(invalid("Unsupported recording"));
    }
    let mut guard = Recording {
        tc,
        device: t.device_id.clone(),
        data: format!("{base}.data"),
        report: format!("{base}.{}", if native { "json" } else { "ftrace" }),
        native,
        active: false,
    };
    if native {
        guard.run(&[
            "shell",
            "hiperf",
            "record",
            "-p",
            &pid(t)?,
            "-s",
            "fp",
            "-f",
            "100",
            "-o",
            &guard.data,
            "--control",
            "prepare",
        ])?;
        guard.active = true;
        guard.run(&["shell", "hiperf", "record", "--control", "start"])?;
    } else {
        guard.run(&[
            "shell",
            "hitrace",
            "--trace_begin",
            "-b",
            "32768",
            "app",
            "graphic",
            "ace",
            "ability",
        ])?;
        guard.active = true;
    }
    Ok(Box::new(guard))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};
    #[test]
    fn trace_is_stopped_and_artifacts_are_cleaned_on_error_or_drop() {
        let dir = tempfile::tempdir().unwrap();
        let hdc = dir.path().join("hdc");
        fs::write(
            &hdc,
            r#"#!/bin/sh
echo "$@" >> "$0.log"
if [ "$3" = file ]; then exit 4; fi
"#,
        )
        .unwrap();
        fs::set_permissions(&hdc, fs::Permissions::from_mode(0o700)).unwrap();
        let tc = ToolchainSettings {
            hdc_path: Some(hdc.display().to_string()),
            ..Default::default()
        };
        let mut t = ProfileTarget {
            device_id: "test".into(),
            bundle_name: "org.demo".into(),
            pid: Some(42),
            kind: Kind::Trace,
        };
        assert!(record(tc.clone(), &t).unwrap().finish().is_err());
        drop(record(tc.clone(), &t).unwrap());
        t.kind = Kind::NativeCpu;
        assert!(record(tc, &t).unwrap().finish().is_err());
        let calls = fs::read_to_string(dir.path().join("hdc.log")).unwrap();
        assert!(calls.contains("hitrace --trace_finish -o /data/local/tmp/open-deveco-"));
        assert!(calls.contains("hitrace --trace_finish_nodump"));
        assert!(calls.contains("hiperf record -p 42 -s fp -f 100"));
        assert!(calls.contains("hiperf report -i"));
        assert_eq!(calls.matches("shell rm -f").count(), 3);
    }
}
