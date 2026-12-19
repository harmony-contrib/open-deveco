use crate::{coverage, failure, fresh, invalid, output};
use open_deveco_core::{CoreResult, ModuleInfo, TestRunReport, TestRunRequest};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
    time::SystemTime,
};

/// The SDK previewer writes the status stream to disk rather than to Hvigor stdout.
/// Resume at the last full line so partial UTF-8 writes survive a poll.
#[derive(Default)]
pub(super) struct LocalLog(u64);

impl LocalLog {
    pub fn read(
        &mut self,
        req: &TestRunRequest,
        module: &ModuleInfo,
        started: SystemTime,
        parser: &mut output::Parser<'_>,
    ) -> CoreResult<Vec<open_deveco_core::TestResult>> {
        let path = module
            .root
            .join(".test")
            .join(&req.product)
            .join("intermediates/test/coverage_data/coverage.log");
        if !fresh(&path, parser.root, started) {
            return Ok(vec![]);
        }
        let mut file = fs::File::open(path).map_err(failure)?;
        file.seek(SeekFrom::Start(self.0)).map_err(failure)?;
        let mut bytes = Vec::new();
        file.take(32 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(failure)?;
        let mut results = Vec::new();
        for line in bytes.split_inclusive(|b| *b == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            self.0 += line.len() as u64;
            let text = String::from_utf8_lossy(line);
            if let Some((_, data)) = text.split_once("/JSAPP: ")
                && !data.starts_with("[Hypium]")
                && let Some(row) = parser.line(data)
            {
                results.push(row);
            }
        }
        Ok(results)
    }
}

pub(super) fn load(path: &Path) -> CoreResult<String> {
    if path.metadata().map_err(failure)?.len() > 32 * 1024 * 1024 {
        return Err(invalid("Test report exceeds 32 MiB"));
    }
    fs::read_to_string(path).map_err(failure)
}

pub(super) fn read(
    req: &TestRunRequest,
    module: &ModuleInfo,
    started: SystemTime,
    parser: &mut output::Parser<'_>,
) -> CoreResult<TestRunReport> {
    let mut report = TestRunReport::default();
    let root = parser.root;
    let base = module.root.join(".test").join(&req.product);
    let text = base.join("intermediates/test/coverage_data/test_result.txt");
    if fresh(&text, root, started) {
        for line in load(&text)?.lines() {
            if let Some(result) = parser.line(line) {
                report.results.push(result);
            }
        }
    }
    let reports = base.join("outputs/test/reports");
    let build = module.root.join("build").join(&req.product);
    let dirs = [
        reports,
        build.join("outputs/test"),
        build.join("reports"),
        module.root.join("coverage"),
        root.join("coverage"),
        module.root.clone(),
        root.into(),
    ];
    for dir in dirs {
        if !dir.try_exists().map_err(failure)? {
            continue;
        }
        if !dir.canonicalize().map_err(failure)?.starts_with(root) {
            continue;
        }
        for entry in fs::read_dir(dir).map_err(failure)? {
            let file = entry.map_err(failure)?.path();
            let name = file
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            let junit = matches!(
                name,
                "junit.xml" | "test_result.xml" | "test-results.xml" | "report.xml"
            ) || (name.starts_with("TEST-") && name.ends_with(".xml"));
            let coverage = req.coverage
                && matches!(
                    name,
                    "coverageReport.json" | "coverage-final.json" | "coverage.json" | "lcov.info"
                );
            if !(junit || coverage) || !fresh(&file, root, started) {
                continue;
            }
            match name {
                "coverageReport.json" | "coverage-final.json" | "coverage.json" if req.coverage => {
                    report
                        .coverage
                        .extend(coverage::json(root, &module.root, &load(&file)?)?);
                }
                "lcov.info" if req.coverage => {
                    report
                        .coverage
                        .extend(coverage::lcov(root, &module.root, &load(&file)?)?)
                }
                _ if junit => report.results.extend(parser.junit(&load(&file)?)?),
                _ => {}
            }
        }
    }
    Ok(report)
}
