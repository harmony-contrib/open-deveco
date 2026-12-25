//! Offline, self-contained result exports. Test names and messages are untrusted text.
use crate::{failure, generate, invalid};
use open_deveco_core::{CoreResult, ProjectInfo, TestReportFormat, TestResult, TestStatus};
use std::{io::Write, path::PathBuf};

fn escape(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            matches!(c, '\n' | '\r' | '\t') || (c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}'))
        })
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn render(results: &[TestResult], format: TestReportFormat) -> String {
    let xml = format == TestReportFormat::JunitXml;
    let mut text = if xml {
        let count = |status| results.iter().filter(|r| r.status == status).count();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuite name=\"Hypium\" tests=\"{}\" failures=\"{}\" skipped=\"{}\">\n",
            results.len(),
            count(TestStatus::Failed),
            count(TestStatus::Skipped)
        )
    } else {
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>Hypium</title><style>body{font:15px system-ui}td,th{padding:8px;border-bottom:1px solid #888;text-align:left}pre{white-space:pre-wrap}</style><h1>Hypium</h1><table><tr><th>Suite<th>Case<th>Status<th>Seconds<th>Message</tr>\n".into()
    };
    for r in results {
        let (file, line) = if !r.id.file.as_os_str().is_empty() {
            (
                Some(r.id.file.display().to_string()),
                r.id.line
                    .or_else(|| r.location.as_ref().map(|(_, line, _)| *line)),
            )
        } else {
            (
                r.location
                    .as_ref()
                    .map(|(path, _, _)| path.display().to_string()),
                r.id.line
                    .or_else(|| r.location.as_ref().map(|(_, line, _)| *line)),
            )
        };
        let qualified_suite = match &file {
            Some(path) => format!("{}.{:?}.{path}.{}", r.id.module, r.id.kind, r.id.suite),
            None => format!("{}.{:?}.{}", r.id.module, r.id.kind, r.id.suite),
        };
        let class = escape(&qualified_suite);
        let case = escape(r.id.case.as_deref().unwrap_or(&r.id.suite));
        let time = format!("{:.3}", r.duration_ms.unwrap_or_default() as f64 / 1000.);
        let msg = escape(&r.message);
        if xml {
            let file_attr = file
                .as_deref()
                .map(|path| format!(" file=\"{}\"", escape(path)))
                .unwrap_or_default();
            let line_attr = line.map(|n| format!(" line=\"{n}\"")).unwrap_or_default();
            text.push_str(&format!(
                "  <testcase classname=\"{class}\" name=\"{case}\"{file_attr}{line_attr} time=\"{time}\">"
            ));
            let tag = match r.status {
                TestStatus::Failed => "failure",
                TestStatus::Skipped => "skipped",
                _ => "system-out",
            };
            if tag != "system-out" || !msg.is_empty() {
                text.push_str(&format!("<{tag}>{msg}</{tag}>"));
            }
            text.push_str("</testcase>\n");
        } else {
            text.push_str(&format!(
                "<tr><td>{class}<td>{case}<td>{:?}<td>{time}<td><pre>{msg}</pre></tr>\n",
                r.status
            ));
        }
    }
    text.push_str(if xml {
        "</testsuite>\n"
    } else {
        "</table></html>\n"
    });
    text
}

pub(super) fn write(
    project: &ProjectInfo,
    results: &[TestResult],
    format: TestReportFormat,
) -> CoreResult<PathBuf> {
    if results.is_empty() || results.iter().any(|r| r.status == TestStatus::Running) {
        return Err(invalid("Complete a test run before exporting"));
    }
    let root = project.root.canonicalize().map_err(failure)?;
    let dir = generate::directory(&root, &["build", "reports", "tests"])?;
    let mut f = tempfile::Builder::new()
        .prefix("Hypium-")
        .suffix(match format {
            TestReportFormat::Html => ".html",
            TestReportFormat::JunitXml => ".xml",
        })
        .tempfile_in(dir)
        .map_err(failure)?;
    f.write_all(render(results, format).as_bytes())
        .map_err(failure)?;
    Ok(f.keep().map_err(failure)?.1)
}

mod coverage;
pub(super) use coverage::write as coverage;
