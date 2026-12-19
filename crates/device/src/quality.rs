//! Parse device evidence locally. Ambiguous window ownership disables scripted input.
use open_deveco_core::{CoreError, CoreResult};
use std::collections::HashSet;

fn missing(name: &str) -> CoreError {
    CoreError::ProcessFailed(format!("Unavailable or ambiguous {name}"))
}

pub(super) fn foreground(raw: &str) -> CoreResult<String> {
    let mut bundles = HashSet::new();
    let mut current = None;
    let mut in_ability = false;
    for line in raw.lines().map(str::trim) {
        // Only page abilities own input. Extension and process records can
        // also be FOREGROUND, even while a different app fills the screen.
        if line.starts_with("Mission ID")
            || line.ends_with("Records:")
            || line.starts_with("AppRunningRecord ID")
            || (line.starts_with("ability type") && !line.contains("[PAGE]"))
        {
            in_ability = false;
        }
        if line.starts_with("AbilityRecord ID") {
            current = None;
            in_ability = true;
            continue;
        }
        if !in_ability {
            continue;
        }
        for prefix in ["bundle name", "bundleName", "app name"] {
            if let Some(value) = line.strip_prefix(prefix) {
                let name = value
                    .trim_start_matches([' ', ':', '#', '['])
                    .split([']', ' ', '\t'])
                    .next()
                    .unwrap_or_default();
                current = Some(name);
            }
        }
        // aa also reports FOREGROUNDING while the previous window can still own input.
        let mut fields = line.split_ascii_whitespace();
        if matches!(
            (fields.next(), fields.next()),
            (Some("state"), Some("#FOREGROUND")) | (Some("state:"), Some("FOREGROUND"))
        ) {
            let name = current.take().ok_or_else(|| missing("foreground owner"))?;
            crate::hdc::validate_bundle(name)?;
            bundles.insert(name);
        }
    }
    if bundles.len() != 1 {
        return Err(missing("foreground owner"));
    }
    Ok(bundles.into_iter().next().unwrap().into())
}

pub(super) fn density(raw: &str) -> CoreResult<f64> {
    let mut values = raw
        .lines()
        .filter_map(|s| s.trim().strip_prefix("DensityInCurResolution:"))
        .filter_map(|s| s.trim().parse::<f64>().ok());
    let first = values
        .next()
        .filter(|v| (0.25..=10.).contains(v))
        .ok_or_else(|| missing("display density"))?;
    if values.any(|v| v != first) {
        return Err(missing("display density"));
    }
    Ok(first)
}

pub(super) fn faults(raw: &str) -> CoreResult<Vec<String>> {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("permission denied") || lower.contains("ls:") || lower.contains("[fail]") {
        return Err(missing("FaultLog listing"));
    }
    Ok(crate::inspector::parse_faultlog_listing(raw)
        .into_iter()
        .map(|(name, _)| name)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn system_processes_do_not_own_the_foreground_page() {
        let other = "ExtensionRecords:
  AbilityRecord ID #2  state #ACTIVE
  bundle name [org.system.shell]
  ability type [SERVICE]
  app state #FOREGROUND
  PendingWantRecords:
    uri [///]
  AppRunningRecords:
  AppRunningRecord ID #0
    process name [org.system.shell]
    state #FOREGROUND
  AppRunningRecord ID #1
    process name [org.example.a]
    state #FOREGROUND";
        let page = "Mission ID #1
  AbilityRecord ID #1
  app name [org.example.a]
  bundle name [org.example.a]
  ability type [PAGE]
  state #FOREGROUND  start time [40]
  app state #FOREGROUND\n";
        assert_eq!(
            foreground(&format!("{page}{other}")).unwrap(),
            "org.example.a"
        );
        assert!(foreground(other).is_err());
        assert!(
            foreground(&format!(
                "{}{other}",
                page.replace("state #FOREGROUND ", "state #FOREGROUNDING ")
            ))
            .is_err()
        );
    }
    #[test]
    fn ambiguous_ownership_and_denied_evidence_fail_closed() {
        let a = "AbilityRecord ID #1\n app name [org.example.a]\n state #FOREGROUND\n app state #FOREGROUND\n";
        assert_eq!(foreground(a).unwrap(), "org.example.a");
        assert!(
            foreground("AbilityRecord ID #1\n app name [org.demo]\n state #FOREGROUNDING\n app state #FOREGROUND")
                .is_err()
        );
        assert!(
            foreground(&format!(
                "{a}AbilityRecord ID #2\n bundleName: org.example.b\n state #FOREGROUND"
            ))
            .is_err()
        );
        assert!(
            foreground(
                "AbilityRecord ID #1\n app name [other]\n state #BACKGROUND\nAbilityRecord ID #2\n state #FOREGROUND"
            )
            .is_err()
        );
        assert!(faults("ls: Permission denied").is_err());
        assert_eq!(
            faults("jscrash-org.demo-1\nunrelated").unwrap(),
            ["jscrash-org.demo-1"]
        );
        assert_eq!(
            density("DensityInCurResolution: 0.9375\r\n").unwrap(),
            0.9375
        );
        assert!(density("0").is_err());
    }
}
