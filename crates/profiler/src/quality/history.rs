//! Compact report history outside project sources. Never persist screenshots,
//! node trees, target identifiers, input text or source locations.
use open_deveco_core::{AppPaths, AppQualityReport, CoreError, CoreResult};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

const LIMIT: usize = 50;

fn failure(e: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(format!("AppAnalyzer: {e}"))
}

fn history_path(project: &Path) -> CoreResult<PathBuf> {
    let mut hash = DefaultHasher::new();
    project.canonicalize().map_err(failure)?.hash(&mut hash);
    Ok(AppPaths::discover()
        .data_dir
        .join("app-analyzer")
        .join(format!("{:016x}.json", hash.finish())))
}

fn read(path: &Path) -> CoreResult<Vec<AppQualityReport>> {
    if !path.try_exists().map_err(failure)? {
        return Ok(Vec::new());
    }
    let meta = fs::symlink_metadata(path).map_err(failure)?;
    if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        return Err(failure("Invalid report history"));
    }
    let mut reports: Vec<AppQualityReport> =
        serde_json::from_reader(fs::File::open(path).map_err(failure)?).map_err(failure)?;
    reports.truncate(LIMIT);
    for report in &mut reports {
        report.violations.clear();
        for check in &mut report.checks {
            check.source = None;
        }
    }
    Ok(reports)
}

pub(crate) fn load(project: &Path) -> CoreResult<Vec<AppQualityReport>> {
    if project.as_os_str().is_empty() {
        return Ok(Vec::new());
    }
    read(&history_path(project)?)
}

fn persist(path: &Path, report: &AppQualityReport) -> CoreResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| failure("Missing history directory"))?;
    fs::create_dir_all(parent).map_err(failure)?;
    let mut reports = read(path)?;
    let mut summary = AppQualityReport {
        recorded_ms: report.recorded_ms,
        bundle: report.bundle.clone(),
        product: report.product.clone(),
        build_mode: report.build_mode.clone(),
        mode: report.mode,
        frame_budget_ms: report.frame_budget_ms,
        score: report.score,
        outcome: report.outcome,
        checks: report.checks.clone(),
        ..Default::default()
    };
    for check in &mut summary.checks {
        check.source = None;
    }
    reports.insert(0, summary);
    reports.truncate(LIMIT);
    let file = tempfile::NamedTempFile::new_in(parent).map_err(failure)?;
    serde_json::to_writer(file.as_file(), &reports).map_err(failure)?;
    if file.as_file().metadata().map_err(failure)?.len() > 8 * 1024 * 1024 {
        return Err(failure("Report history exceeds 8 MiB"));
    }
    file.persist(path).map_err(failure)?;
    Ok(())
}

pub(crate) fn save(project: &Path, report: &AppQualityReport) -> CoreResult<()> {
    persist(&history_path(project)?, report)
}

#[test]
fn restores_compact_history_without_input_or_screens() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("reports.json");
    for n in 0..6 {
        let r = AppQualityReport {
            recorded_ms: n,
            pages: vec![super::tests::sample()],
            ..Default::default()
        };
        persist(&path, &r).unwrap();
    }
    let reports = read(&path).unwrap();
    assert_eq!(reports.len(), 6);
    assert_eq!(reports[0].recorded_ms, 5);
    assert!(reports[0].pages.is_empty());
    assert!(!fs::read_to_string(path).unwrap().contains("private input"));
}
