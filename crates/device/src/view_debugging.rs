//! Live ArkUI view debugging switches exposed by `param get/set`.
use crate::{
    debug::device,
    hdc::{self, resolve_hdc},
};
use open_deveco_core::{CoreError, CoreResult, ToolchainSettings, ViewDebuggingFeature};

fn spec(feature: ViewDebuggingFeature) -> (&'static str, &'static str, &'static str) {
    match feature {
        ViewDebuggingFeature::ColorCache => ("rosen.drawingCache.enabledDfx", "1", "0"),
        ViewDebuggingFeature::Overdraw => ("debug.graphic.overdraw", "true", "false"),
        ViewDebuggingFeature::ShowViewBoundary => {
            ("persist.ace.debug.boundary.enabled", "true", "false")
        }
        ViewDebuggingFeature::ShowViewUpdates => ("rosen.dirtyregiondebug.enabled", "6", "0"),
    }
}

pub(super) fn query(
    tc: &ToolchainSettings,
    id: &str,
    feature: ViewDebuggingFeature,
) -> CoreResult<bool> {
    device(id)?;
    let (key, on, _) = spec(feature);
    let raw = hdc::exec_hdc_shell(&resolve_hdc(tc)?, id, &["param", "get", key], true)?;
    Ok(raw.trim() == on)
}

pub(super) fn set(
    tc: &ToolchainSettings,
    id: &str,
    feature: ViewDebuggingFeature,
    enabled: bool,
) -> CoreResult<()> {
    device(id)?;
    let (key, on, off) = spec(feature);
    let value = if enabled { on } else { off };
    let raw = hdc::exec_hdc_shell(&resolve_hdc(tc)?, id, &["param", "set", key, value], true)?;
    if raw.to_ascii_lowercase().contains("success") {
        return Ok(());
    }
    Err(CoreError::ProcessFailed(format!(
        "param set {key} {value} was not confirmed: {}",
        raw.trim()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn feature_spec_uses_the_dev_eco_parameters() {
        assert_eq!(
            spec(ViewDebuggingFeature::ColorCache),
            ("rosen.drawingCache.enabledDfx", "1", "0")
        );
        assert_eq!(
            spec(ViewDebuggingFeature::Overdraw),
            ("debug.graphic.overdraw", "true", "false")
        );
        assert_eq!(
            spec(ViewDebuggingFeature::ShowViewBoundary),
            ("persist.ace.debug.boundary.enabled", "true", "false")
        );
        assert_eq!(
            spec(ViewDebuggingFeature::ShowViewUpdates),
            ("rosen.dirtyregiondebug.enabled", "6", "0")
        );
    }

    #[test]
    fn rejects_invalid_device_ids_before_running_hdc() {
        let tc = ToolchainSettings::default();
        assert!(query(&tc, "", ViewDebuggingFeature::Overdraw).is_err());
        assert!(set(&tc, "-t", ViewDebuggingFeature::Overdraw, true).is_err());
        assert!(query(&tc, "", ViewDebuggingFeature::ColorCache).is_err());
        assert!(set(&tc, "-t", ViewDebuggingFeature::ColorCache, true).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn query_and_set_use_param_commands_and_require_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let hdc = dir.path().join("hdc");
        let log = dir.path().join("calls.log");
        let script = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> '{}'
case "$*" in
  *"-t dev shell param get debug.graphic.overdraw"*) printf 'true\r\n' ;;
  *"-t dev shell param set debug.graphic.overdraw true"*) printf 'Set parameter success\r\n' ;;
  *"-t dev shell param set debug.graphic.overdraw false"*) printf '[Fail] permission denied\r\n'; exit 1 ;;
  *"-t dev shell param get persist.ace.debug.boundary.enabled"*) printf 'true\r\n' ;;
  *"-t dev shell param set persist.ace.debug.boundary.enabled true"*) printf 'Set parameter success\r\n' ;;
  *"-t dev shell param set persist.ace.debug.boundary.enabled false"*) printf 'Set parameter success\r\n' ;;
  *"-t dev shell param get rosen.dirtyregiondebug.enabled"*) printf '6\r\n' ;;
  *"-t dev shell param set rosen.dirtyregiondebug.enabled 6"*) printf 'Set parameter success\r\n' ;;
  *"-t dev shell param set rosen.dirtyregiondebug.enabled 0"*) printf 'Set parameter success\r\n' ;;
  *"-t dev shell param get rosen.drawingCache.enabledDfx"*) printf '1\r\n' ;;
  *"-t dev shell param set rosen.drawingCache.enabledDfx 1"*) printf 'Set parameter success\r\n' ;;
  *"-t dev shell param set rosen.drawingCache.enabledDfx 0"*) printf '[Fail] permission denied\r\n'; exit 1 ;;
  *) printf '[Fail] unexpected command\r\n'; exit 1 ;;
esac
"#,
            log.display()
        );
        std::fs::write(&hdc, script).unwrap();
        let mut perms = std::fs::metadata(&hdc).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hdc, perms).unwrap();
        let tc = ToolchainSettings {
            hdc_path: Some(hdc.display().to_string()),
            ..ToolchainSettings::default()
        };
        assert!(query(&tc, "dev", ViewDebuggingFeature::Overdraw).unwrap());
        assert!(set(&tc, "dev", ViewDebuggingFeature::Overdraw, true).is_ok());
        assert!(set(&tc, "dev", ViewDebuggingFeature::Overdraw, false).is_err());
        assert!(query(&tc, "dev", ViewDebuggingFeature::ShowViewBoundary).unwrap());
        assert!(set(&tc, "dev", ViewDebuggingFeature::ShowViewBoundary, true).is_ok());
        assert!(set(&tc, "dev", ViewDebuggingFeature::ShowViewBoundary, false).is_ok());
        assert!(query(&tc, "dev", ViewDebuggingFeature::ShowViewUpdates).unwrap());
        assert!(set(&tc, "dev", ViewDebuggingFeature::ShowViewUpdates, true).is_ok());
        assert!(set(&tc, "dev", ViewDebuggingFeature::ShowViewUpdates, false).is_ok());
        assert!(query(&tc, "dev", ViewDebuggingFeature::ColorCache).unwrap());
        assert!(set(&tc, "dev", ViewDebuggingFeature::ColorCache, true).is_ok());
        assert!(set(&tc, "dev", ViewDebuggingFeature::ColorCache, false).is_err());
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(calls.contains("shell param get debug.graphic.overdraw"));
        assert!(calls.contains("shell param set debug.graphic.overdraw true"));
        assert!(calls.contains("shell param set debug.graphic.overdraw false"));
        assert!(calls.contains("shell param get persist.ace.debug.boundary.enabled"));
        assert!(calls.contains("shell param set persist.ace.debug.boundary.enabled true"));
        assert!(calls.contains("shell param set persist.ace.debug.boundary.enabled false"));
        assert!(calls.contains("shell param get rosen.dirtyregiondebug.enabled"));
        assert!(calls.contains("shell param set rosen.dirtyregiondebug.enabled 6"));
        assert!(calls.contains("shell param set rosen.dirtyregiondebug.enabled 0"));
        assert!(calls.contains("shell param get rosen.drawingCache.enabledDfx"));
        assert!(calls.contains("shell param set rosen.drawingCache.enabledDfx 1"));
        assert!(calls.contains("shell param set rosen.drawingCache.enabledDfx 0"));
    }
}
