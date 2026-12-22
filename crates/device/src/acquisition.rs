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
        Kind::Network => command(tc, &t.device_id, &["shell", "hidumper", "--net", &pid(t)?]),
        Kind::Realtime => {
            let process = pid(t)?;
            let bundle = &t.bundle_name;
            crate::hdc::validate_bundle(bundle)?;
            // -net in SmartPerf includes unrelated processes. Use hidumper's
            // PID-specific counters and validate the owner around the sample.
            let script = format!(
                r#"echo __start; pidof {bundle}
echo __cpu; hidumper --cpuusage {process}
echo __mem; hidumper --mem {process}
echo __net; hidumper --net {process}
echo __power; hidumper -s 3302 -a -i
echo __fps; if command -v SP_daemon >/dev/null; then SP_daemon -N 1 -PKG {bundle} -f -OUT /dev/null; fi
echo __end; pidof {bundle}"#
            );
            command(tc, &t.device_id, &["shell", &script])
        }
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

struct NativeHook {
    tc: ToolchainSettings,
    device: String,
    pid: String,
    path: String,
}
impl ProfileRecorder for NativeHook {
    fn finish(self: Box<Self>) -> CoreResult<String> {
        Err(invalid("Native hook produces binary htrace"))
    }
    fn finish_bytes(self: Box<Self>) -> CoreResult<Vec<u8>> {
        let path = &self.path;
        // Only the selected PID and our private path enter the configuration.
        // Never use -k, which tears down shared profiler services.
        let config = format!(
            r#"request_id: 1
session_config {{ buffers {{ pages: 4096 }} result_file: "{path}" sample_duration: 10000 }}
plugin_configs {{ plugin_name: "nativehook" sample_interval: 1000 config_data {{
pid: {} save_file: false smb_pages: 4096 max_stack_depth: 30 fp_unwind: false
string_compressed: true blocked: false startup_mode: false
}} }}"#,
            self.pid
        )
        .replace('"', "\\042");
        let script = format!("printf '{config}\\n' | hiprofiler_cmd -c - -o {path} -s -t 10");
        crate::hdc::run_cancellable(
            &self.tc,
            &self.device,
            &["shell", &script],
            &false.into(),
            std::time::Duration::from_secs(30),
        )?;
        let dir = tempfile::tempdir().map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
        let dest = dir.path().join("native.htrace");
        command(
            &self.tc,
            &self.device,
            &[
                "file",
                "recv",
                path,
                dest.to_str()
                    .ok_or_else(|| invalid("Invalid profile path"))?,
            ],
        )?;
        let len = std::fs::metadata(&dest)
            .map_err(|e| CoreError::ProcessFailed(e.to_string()))?
            .len();
        if len == 0 || len > 256 * 1024 * 1024 {
            return Err(invalid("Empty or oversized native hook data"));
        }
        std::fs::read(dest).map_err(|e| CoreError::ProcessFailed(e.to_string()))
    }
}
impl Drop for NativeHook {
    fn drop(&mut self) {
        if let Err(e) = command(&self.tc, &self.device, &["shell", "rm", "-f", &self.path]) {
            log::warn!("Native allocation cleanup: {e}")
        }
    }
}

pub(super) fn record(
    tc: ToolchainSettings,
    t: &ProfileTarget,
) -> CoreResult<Box<dyn ProfileRecorder>> {
    let base = format!("/data/local/tmp/open-deveco-{}", uuid::Uuid::new_v4());
    if t.kind == Kind::NativeAllocation {
        let process = pid(t)?;
        crate::hdc::validate_bundle(&t.bundle_name)?;
        if crate::hdc::resolve_pid(&tc, &t.device_id, &t.bundle_name)? != t.pid {
            return Err(invalid("Native hook target changed"));
        }
        return Ok(Box::new(NativeHook {
            tc,
            device: t.device_id.clone(),
            pid: process,
            path: format!("{base}.htrace"),
        }));
    }
    let native = matches!(t.kind, Kind::NativeCpu | Kind::NativeDwarf);
    if !matches!(
        t.kind,
        Kind::NativeCpu | Kind::NativeDwarf | Kind::Frame | Kind::Launch | Kind::Trace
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
            if t.kind == Kind::NativeDwarf {
                "dwarf"
            } else {
                "fp"
            },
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
        assert!(record(tc.clone(), &t).unwrap().finish().is_err());
        t.kind = Kind::NativeDwarf;
        drop(record(tc, &t).unwrap());
        let calls = fs::read_to_string(dir.path().join("hdc.log")).unwrap();
        assert!(calls.contains("hitrace --trace_finish -o /data/local/tmp/open-deveco-"));
        assert!(calls.contains("hitrace --trace_finish_nodump"));
        assert!(calls.contains("hiperf record -p 42 -s fp -f 100"));
        assert!(calls.contains("hiperf report -i"));
        assert!(calls.contains("hiperf record -p 42 -s dwarf -f 100"));
        assert_eq!(calls.matches("shell rm -f").count(), 4);
    }
}
