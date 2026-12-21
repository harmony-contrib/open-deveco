//! Device coverage acquisition and module-relative coverage filters.
use super::{Instrument, Plan, Run, coverage, failure, invalid, process, reports};
use globset::{Glob, GlobSet, GlobSetBuilder};
use open_deveco_core::{CoreResult, FileCoverage, ModuleInfo, TestRunRequest};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Filter {
    pub path: Option<PathBuf>,
    include: Option<GlobSet>,
    exclude: Option<GlobSet>,
}

impl Filter {
    pub fn read(root: &Path, module: &ModuleInfo) -> CoreResult<Self> {
        let root = root.canonicalize().map_err(failure)?;
        for path in [module.root.as_path(), &root].into_iter().flat_map(|d| {
            ["coverage-filter.json", "coverage-filter.json5"].map(|name| d.join(name))
        }) {
            if !path.try_exists().map_err(failure)? {
                continue;
            }
            let path = path.canonicalize().map_err(failure)?;
            if !path.starts_with(&root) {
                return Err(invalid("Coverage filter must be inside the project"));
            }
            let obj: Value = json5::from_str(&reports::load(&path)?).map_err(failure)?;
            let compile = |key: &str| -> CoreResult<_> {
                let Some(items) = obj.get(key) else {
                    return Ok(None);
                };
                let entries = items
                    .as_array()
                    .ok_or_else(|| invalid("Expected an array of coverage paths"))?;
                let mut builder = GlobSetBuilder::new();
                for v in entries {
                    let value = v
                        .as_str()
                        .ok_or_else(|| invalid("Invalid coverage path"))?
                        .replace('\\', "/");
                    let base = value.trim_start_matches("./").trim_end_matches('/');
                    if base.is_empty() {
                        return Err(invalid("Coverage path cannot be empty"));
                    }
                    builder.add(Glob::new(base).map_err(invalid)?);
                    builder.add(Glob::new(&format!("{base}/**")).map_err(invalid)?);
                }
                Ok(if entries.is_empty() {
                    None
                } else {
                    Some(builder.build().map_err(invalid)?)
                })
            };
            return Ok(Self {
                path: Some(path),
                include: compile("include")?,
                exclude: compile("exclude")?,
            });
        }
        Ok(Self::default())
    }
    pub fn apply(&self, req: &TestRunRequest, module: &ModuleInfo, files: &mut Vec<FileCoverage>) {
        files.retain(|f| {
            let file = req.project.root.join(&f.path);
            let matched = |set: &GlobSet| {
                set.is_match(&f.path)
                    || set.is_match(&file)
                    || file
                        .strip_prefix(&module.root)
                        .is_ok_and(|p| set.is_match(p))
            };
            self.include.as_ref().is_none_or(matched) && !self.exclude.as_ref().is_some_and(matched)
        });
    }
}

const REPORT: &str = "/data/storage/el2/base/js_coverage.json";

/// Hypium writes a fixed sandbox file. Compare the device's own inode,
/// length and high-resolution mtime without deleting a previous report or
/// comparing clocks across machines.
fn revision(run: &Run<'_>, app: &Instrument, hdc: &Path) -> CoreResult<Option<(u64, u64, String)>> {
    // shell -b is rooted at the debug sandbox. The path is fixed by Hypium.
    let path = REPORT.trim_start_matches('/');
    let script = format!(
        r#"if [ -L {path} ]; then echo indirect; elif [ ! -e {path} ]; then echo absent; elif [ -f {path} ] && [ "$(realpath {path})" = "$PWD/{path}" ]; then stat -c '%s:%i:%y' {path}; fi"#
    );
    let args = ["-t", &app.device, "shell", "-b", &app.bundle, &script].map(String::from);
    let mut output = None;
    let mut extra = false;
    let status = process::run(run.req, hdc, &args, run.cancel, |line| {
        if !line.trim().is_empty() {
            extra |= output.replace(line).is_some();
        }
    })?;
    let invalid = || failure("Cannot verify the debug sandbox coverage file");
    let raw = output.as_deref().ok_or_else(invalid)?.trim();
    if !status.success() || extra {
        return Err(invalid());
    }
    if raw == "absent" {
        return Ok(None);
    }
    let mut fields = raw.splitn(3, ':');
    let size = fields
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or_else(invalid)?;
    let inode = fields
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or_else(invalid)?;
    let modified = fields
        .next()
        .filter(|v| !v.is_empty())
        .ok_or_else(invalid)?;
    Ok(Some((size, inode, modified.to_owned())))
}

pub(super) fn execute(
    run: &mut Run<'_>,
    plan: &Plan<'_>,
    app: &Instrument,
    hdc: &Path,
    args: &[String],
) -> CoreResult<()> {
    let before = revision(run, app, hdc);
    // A failed metadata probe must not suppress the test result.
    run.execute(plan, hdc, args, None)?;
    let before = before?;
    let current = revision(run, app, hdc)?;
    let Some((size, _, _)) = &current else {
        return Err(failure("Hypium did not produce js_coverage.json"));
    };
    if current == before {
        return Err(failure(
            "Hypium did not update js_coverage.json for this test",
        ));
    }
    if *size == 0 || *size > 32 * 1024 * 1024 {
        return Err(failure("Invalid device coverage report size"));
    }
    let dir = tempfile::tempdir().map_err(failure)?;
    let destination = dir.path().join("js_coverage.json");
    let args = [
        "-t",
        &app.device,
        "file",
        "recv",
        "-b",
        &app.bundle,
        REPORT,
        destination
            .to_str()
            .ok_or_else(|| invalid("Invalid coverage path"))?,
    ]
    .map(String::from);
    let status = process::run(run.req, hdc, &args, run.cancel, |line| run.log(line))?;
    if !status.success()
        || !destination
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == *size)
        || revision(run, app, hdc)? != current
    {
        return Err(failure(
            "Unable to receive Hypium js_coverage.json from the debug application",
        ));
    }
    let root = run.req.project.root.canonicalize().map_err(failure)?;
    let module = &plan.module.root;
    let content = reports::load(&destination)?;
    let mut files = if content.lines().any(|s| s.starts_with("SF:")) {
        let map = module
            .join("build")
            .join(&run.req.product)
            .join("outputs/ohosTest/mapping/sourceMaps.map");
        let source = if super::fresh(&map, &root, app.build_started) {
            coverage::map_lcov(&content, &reports::load(&map)?)?
        } else {
            content
        };
        coverage::lcov(&root, module, &source)?
    } else {
        coverage::json(&root, module, &content)?
    };
    if files.is_empty() {
        return Err(failure("No project sources in device coverage"));
    }
    // Include instrumented files which never loaded on the device.
    let outline = module
        .join(".test")
        .join(&run.req.product)
        .join("intermediates/ohosTest/init_coverage.json");
    if super::fresh(&outline, &root, app.build_started) {
        files.extend(coverage::json(&root, module, &reports::load(&outline)?)?);
    }
    Filter::read(&root, plan.module)?.apply(run.req, plan.module, &mut files);
    run.report.coverage.extend(files);
    Ok(())
}

/// A device frame belongs to the run which produced the failure. Never fetch a
/// snapshot when opening a historical result or for a different device.
pub(super) fn evidence(run: &mut Run<'_>, id: &open_deveco_core::TestId) {
    use open_deveco_core::TestEvidence;
    let Some(target) = run.req.device_id.as_deref() else {
        return;
    };
    if run.report.evidence.iter().any(|e| e.cases.contains(id)) {
        return;
    }
    let device = run.device;
    if run.report.evidence.len() >= 8 {
        run.log("Failure capture limit reached for this run".into());
        return;
    }
    let screen = match device.take_screenshot(target) {
        Ok(screen) => Some(screen),
        Err(err) => {
            run.log(format!("Failure screenshot: {err}"));
            None
        }
    };
    if run.cancel.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let layout = match device.dump_ui_layout(target) {
        Ok(nodes) => nodes,
        Err(err) => {
            run.log(format!("Failure layout: {err}"));
            vec![]
        }
    };
    if screen.is_some() || !layout.is_empty() {
        run.report.evidence.push(TestEvidence {
            cases: vec![id.clone()],
            screen,
            layout,
        });
    }
}
