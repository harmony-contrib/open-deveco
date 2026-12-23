//! AppAnalyzer orchestrates only explicitly selected local sessions.
pub(super) mod history;
mod metrics;
mod package;
pub(super) mod report;
#[cfg(test)]
mod tests;
mod ux;
use open_deveco_core::{
    AppAnalyzerCategory::*, AppQualityReport, AppQualityRequest, CoreError, CoreResult,
    DeviceInput, DeviceService, ProfileSampleKind, ProfileTarget, QualityMode, QualityStage,
    UiInspectorSnapshot,
};
use report::Run;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

fn check_cancel(cancel: &AtomicBool) -> CoreResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(CoreError::ProcessFailed("AppAnalyzer cancelled".into()));
    }
    Ok(())
}
fn wait(cancel: &AtomicBool, duration: Duration) -> CoreResult<()> {
    let start = Instant::now();
    while start.elapsed() < duration {
        check_cancel(cancel)?;
        std::thread::sleep(
            duration
                .saturating_sub(start.elapsed())
                .min(Duration::from_millis(40)),
        );
    }
    check_cancel(cancel)
}

pub(crate) fn ensure_owner(device: &dyn DeviceService, id: &str, bundle: &str) -> CoreResult<()> {
    if bundle.is_empty() || id.is_empty() || device.foreground_bundle(id)? != bundle {
        return Err(CoreError::ProcessFailed(
            "Target is not the sole foreground application".into(),
        ));
    }
    Ok(())
}

pub(crate) fn scoped_page(
    mut page: UiInspectorSnapshot,
    bundle: &str,
) -> CoreResult<UiInspectorSnapshot> {
    // A dump may also contain the notification strip and other windows.
    let named = page
        .nodes
        .iter()
        .any(|n| ux::attr(n, &["bundleName"]).is_some());
    if named {
        let mut root = None;
        page.nodes.retain_mut(|n| {
            if root.is_some_and(|depth| n.depth <= depth) {
                root = None
            }
            if let Some(owner) = ux::attr(n, &["bundleName"]) {
                if owner != bundle {
                    root = None;
                    return false;
                }
                root.get_or_insert(n.depth);
            }
            let Some(depth) = root else { return false };
            n.depth -= depth;
            true
        });
    }
    if page.nodes.is_empty() || page.nodes.len() > 4096 {
        return Err(CoreError::ProcessFailed(
            "Invalid target layout size".into(),
        ));
    }
    Ok(page)
}

fn exercise(
    device: &dyn DeviceService,
    run: &mut Run<'_>,
    id: &str,
    cancel: &AtomicBool,
) -> CoreResult<()> {
    let start = Instant::now();
    let automatic = run.settings.mode == QualityMode::Automatic;
    let interval = Duration::from_secs(u64::from(run.settings.manual_seconds)) / 5;
    let bundle = &run.report.bundle;
    let count = if automatic {
        run.settings.swipes + 1
    } else {
        6
    };
    for index in 0..count {
        check_cancel(cancel)?;
        if !automatic {
            wait(cancel, (interval * index).saturating_sub(start.elapsed()))?
        }
        ensure_owner(device, id, bundle)?;
        let page = scoped_page(device.capture_ui_inspector(id)?, bundle)?;
        ensure_owner(device, id, bundle)?;
        let area = page
            .nodes
            .first()
            .and_then(|n| n.rect)
            .filter(|r| ux::valid(*r));
        let (w, h) = (page.screen_width, page.screen_height);
        run.report.pages.push(page);
        if automatic && index + 1 < count {
            let Some(area) = area.filter(|r| {
                r.left >= 0
                    && r.top >= 0
                    && r.right as u32 <= w
                    && r.bottom as u32 <= h
                    && r.width() > 8
                    && r.height() > 8
            }) else {
                return Err(CoreError::ProcessFailed("No safe target bounds".into()));
            };
            let x = area.left as u32 + area.width() as u32 / 2;
            let top = area.top as u32 + area.height() as u32 / 4;
            let bottom = area.bottom as u32 - area.height() as u32 / 4;
            check_cancel(cancel)?;
            device.send_device_input(
                id,
                DeviceInput::Swipe {
                    from: (x, bottom),
                    to: (x, top),
                },
            )?;
            wait(cancel, Duration::from_millis(300))?;
        }
    }
    Ok(())
}

pub(super) fn analyze(
    device: Option<&dyn DeviceService>,
    request: &AppQualityRequest,
    cancel: &AtomicBool,
) -> CoreResult<AppQualityReport> {
    analyze_with_progress(device, request, cancel, &|_| {})
}

pub(super) fn analyze_with_progress(
    device: Option<&dyn DeviceService>,
    request: &AppQualityRequest,
    cancel: &AtomicBool,
    progress: &(dyn Fn(QualityStage) + Send + Sync),
) -> CoreResult<AppQualityReport> {
    let settings = &request.settings;
    report::validate(settings)?;
    check_cancel(cancel)?;
    progress(QualityStage::InstallCheck);
    let launch = &request.launch;
    let id = &launch.device_id;
    let bundle = &launch.bundle_name;
    let selected = |category| settings.categories.contains(&category);
    let mut run = Run {
        settings,
        report: AppQualityReport {
            recorded_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64,
            bundle: bundle.clone(),
            product: request.product.clone(),
            build_mode: request.build_mode.clone(),
            mode: settings.mode,
            frame_budget_ms: settings.frame_budget_ms,
            ..Default::default()
        },
    };
    progress(QualityStage::ScenarioRun);
    if selected(Compatibility) || selected(Security) {
        package::inspect_manifest(request, &mut run)?;
    }
    if selected(Compliance) {
        package::inspect(request, &mut run)?;
    }
    if !(selected(Ux) || selected(Performance) || selected(Stability)) {
        progress(QualityStage::DataAggregation);
        return Ok(run.finish());
    }
    let device = device.ok_or(CoreError::NotImplemented("device"))?;
    if id.trim().is_empty()
        || id.starts_with('-')
        || id.contains(char::is_whitespace)
        || bundle.is_empty()
    {
        return Err(CoreError::InvalidInput(
            "Missing device or target bundle".into(),
        ));
    }
    let automatic = settings.mode == QualityMode::Automatic;
    if automatic {
        if launch.ability_name.is_empty() {
            return Err(CoreError::InvalidInput("Missing target ability".into()));
        }
        check_cancel(cancel)?;
        device.force_stop_bundle(id, bundle)?;
    } else {
        ensure_owner(device, id, bundle)?
    }
    let baseline = selected(Stability)
        .then(|| device.fault_names(id).ok())
        .flatten();
    let mut target = ProfileTarget {
        device_id: id.clone(),
        bundle_name: bundle.clone(),
        pid: None,
        kind: ProfileSampleKind::Trace,
    };
    let recording = selected(Performance)
        .then(|| device.record_device_profile(&target).ok())
        .flatten();
    check_cancel(cancel)?;
    let mut pss = None;
    let mut energy = None;
    let operation = (|| {
        if automatic {
            device.launch_ability(launch)?;
            // Only the explicitly requested cold launch may wait for readiness.
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(5) {
                if ensure_owner(device, id, bundle).is_ok() {
                    break;
                }
                wait(cancel, Duration::from_millis(100))?;
            }
        }
        ensure_owner(device, id, bundle)?;
        target.kind = ProfileSampleKind::Memory;
        target.pid = device.resolve_pid(id, bundle)?.filter(|p| *p > 1);
        if selected(Stability) {
            pss = metrics::memory(device, &target)
        }
        if selected(Performance) && target.pid.is_some() {
            energy = metrics::energy_reading(device, &target, cancel)
                .ok()
                .map(|sample| (sample, Instant::now()));
            check_cancel(cancel)?;
        }
        exercise(device, &mut run, id, cancel)
    })();
    check_cancel(cancel)?;
    let raw = recording.and_then(|s| s.finish().ok());
    progress(QualityStage::DataAggregation);
    let mut crash = false;
    if selected(Stability) {
        let growth = pss.and_then(|start| Some(metrics::memory(device, &target)? - start));
        crash = metrics::stability(&mut run, baseline, device.fault_names(id).ok(), growth);
    }
    if !crash {
        operation?
    }
    if selected(Ux) {
        let density = settings.density.or_else(|| device.display_density(id).ok());
        let root = request
            .project_root
            .is_absolute()
            .then(|| request.project_root.canonicalize().ok())
            .flatten()
            .unwrap_or_default();
        ux::inspect(&mut run, &root, density);
    }
    if selected(Performance) {
        metrics::performance(&mut run, raw, &target, device, energy, cancel)
    }
    check_cancel(cancel)?;
    Ok(run.finish())
}
