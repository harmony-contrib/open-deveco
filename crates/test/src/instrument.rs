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

pub(super) fn collect(
    run: &mut Run<'_>,
    plan: &Plan<'_>,
    app: &Instrument,
    hdc: &Path,
) -> CoreResult<()> {
    let dir = tempfile::tempdir().map_err(failure)?;
    let destination = dir.path().join("js_coverage.json");
    let args = [
        "-t",
        &app.device,
        "file",
        "recv",
        "-b",
        &app.bundle,
        "/data/storage/el2/base/js_coverage.json",
        destination
            .to_str()
            .ok_or_else(|| invalid("Invalid coverage path"))?,
    ]
    .map(String::from);
    let status = process::run(run.req, hdc, &args, run.cancel, |line| run.log(line))?;
    if !status.success() || !destination.symlink_metadata().is_ok_and(|m| m.is_file()) {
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
        let source = if map.try_exists().map_err(failure)?
            && map.canonicalize().map_err(failure)?.starts_with(&root)
        {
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
    if outline.try_exists().map_err(failure)?
        && outline.canonicalize().map_err(failure)?.starts_with(&root)
    {
        files.extend(coverage::json(&root, module, &reports::load(&outline)?)?);
    }
    Filter::read(&root, plan.module)?.apply(run.req, plan.module, &mut files);
    run.report.coverage.extend(files);
    Ok(())
}
