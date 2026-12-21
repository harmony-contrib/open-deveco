//! Standalone coverage exports use the same counters as the editor.
use super::{escape, failure, generate, invalid};
use open_deveco_core::{
    CoreResult, CoverageReportFormat as Format, FileCoverage, ProjectInfo,
    plugin::{CoverageCount, CoverageSummary},
};
use std::{fmt::Write, io::Write as _, path::PathBuf};

fn rate(c: CoverageCount) -> f64 {
    if c.total == 0 {
        0.
    } else {
        c.covered as f64 / c.total as f64
    }
}
fn html(files: &[FileCoverage]) -> String {
    let mut body = String::from(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>Hypium coverage</title>
<style>body{font:15px system-ui;max-width:80em;margin:2rem auto}td,th{padding:.4em;border-bottom:1px solid #999;text-align:left}table{width:100%}summary{cursor:pointer}code{white-space:pre-wrap}.miss{color:#b42525}</style><h1>Hypium coverage</h1><table><thead><tr><th>File<th>Lines<th>Branches<th>Functions</tr></thead><tbody>"#,
    );
    for (name, summary) in std::iter::once(("Total", CoverageSummary::of(files)))
        .chain(files.iter().map(|f| (f.path.as_str(), f.summary())))
    {
        write!(body, "<tr><th>{}", escape(name)).unwrap();
        for c in [summary.lines, summary.branches, summary.functions] {
            if c.total == 0 {
                body.push_str("<td>–");
            } else {
                write!(
                    body,
                    "<td>{}/{} ({:.1}%)",
                    c.covered,
                    c.total,
                    100. * rate(c)
                )
                .unwrap();
            }
        }
        body.push_str("</tr>");
    }
    body.push_str("</tbody></table>");
    for file in files {
        write!(
            body,
            "<details><summary>{}</summary><table><tr><th>Line<th>Counter<th>Hits</tr>",
            escape(&file.path)
        )
        .unwrap();
        for f in &file.functions {
            write!(
                body,
                "<tr><td>{}<td><code>{}</code><td>{}</tr>",
                f.line,
                escape(&f.name),
                f.hits
            )
            .unwrap();
        }
        for b in &file.branches {
            write!(
                body,
                "<tr><td>{}<td>Branches<td>{}/{}</tr>",
                b.line, b.covered, b.total
            )
            .unwrap();
        }
        for l in &file.lines {
            let class = if l.hits == 0 { "miss" } else { "hit" };
            write!(
                body,
                "<tr class=\"{class}\"><td>{}<td>Line<td>{}</tr>",
                l.line, l.hits
            )
            .unwrap();
        }
        body.push_str("</table></details>");
    }
    body.push_str("</html>");
    body
}

fn lcov(files: &[FileCoverage]) -> String {
    let mut body = String::new();
    for f in files {
        writeln!(body, "SF:{}", f.path).unwrap();
        for func in &f.functions {
            writeln!(body, "FN:{},{}", func.line, func.name).unwrap();
        }
        for func in &f.functions {
            writeln!(body, "FNDA:{},{}", func.hits, func.name).unwrap();
        }
        let s = f.summary();
        writeln!(
            body,
            "FNF:{}\nFNH:{}",
            s.functions.total, s.functions.covered
        )
        .unwrap();
        // The portable model carries covered/total per line. Preserve those
        // counts, with 1 indicating taken and 0 indicating never taken.
        for b in &f.branches {
            for i in 0..b.total {
                writeln!(body, "BRDA:{},0,{},{}", b.line, i, u32::from(i < b.covered)).unwrap();
            }
        }
        writeln!(body, "BRF:{}\nBRH:{}", s.branches.total, s.branches.covered).unwrap();
        for line in &f.lines {
            writeln!(body, "DA:{},{}", line.line, line.hits).unwrap();
        }
        writeln!(
            body,
            "LF:{}\nLH:{}\nend_of_record",
            s.lines.total, s.lines.covered
        )
        .unwrap();
    }
    body
}

fn cobertura(files: &[FileCoverage]) -> String {
    let s = CoverageSummary::of(files);
    let rates = |s: CoverageSummary| {
        format!(
            "line-rate=\"{:.6}\" branch-rate=\"{:.6}\" complexity=\"0\"",
            rate(s.lines),
            rate(s.branches)
        )
    };
    let mut body = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<coverage {} lines-valid="{}" lines-covered="{}" branches-valid="{}" branches-covered="{}" timestamp="0" version="1"><sources><source>.</source></sources><packages><package name="Hypium" {}><classes>"#,
        rates(s),
        s.lines.total,
        s.lines.covered,
        s.branches.total,
        s.branches.covered,
        rates(s)
    );
    for f in files {
        let path = escape(&f.path);
        write!(
            body,
            r#"<class name="{path}" filename="{path}" {}><methods>"#,
            rates(f.summary())
        )
        .unwrap();
        for func in &f.functions {
            write!(body,r#"<method name="{}" signature="" line-rate="{}" branch-rate="0"><lines><line number="{}" hits="{}"/></lines></method>"#,escape(&func.name),u8::from(func.hits>0),func.line,func.hits).unwrap();
        }
        body.push_str("</methods><lines>");
        let branches: std::collections::BTreeMap<_, _> =
            f.branches.iter().map(|b| (b.line, b)).collect();
        for l in &f.lines {
            write!(body, r#"<line number="{}" hits="{}""#, l.line, l.hits).unwrap();
            if let Some(b) = branches.get(&l.line).filter(|b| b.total > 0) {
                write!(
                    body,
                    r#" branch="true" condition-coverage="{}% ({}/{})""#,
                    100 * u64::from(b.covered) / u64::from(b.total),
                    b.covered,
                    b.total
                )
                .unwrap();
            }
            body.push_str("/>");
        }
        body.push_str("</lines></class>");
    }
    body.push_str("</classes></package></packages></coverage>\n");
    body
}

pub(crate) fn write(
    project: &ProjectInfo,
    files: &[FileCoverage],
    format: Format,
) -> CoreResult<PathBuf> {
    if files.is_empty()
        || files.iter().any(|f| {
            f.path.contains(['\n', '\r'])
                || f.functions.iter().any(|e| e.name.contains(['\n', '\r']))
                || f.branches
                    .iter()
                    .any(|b| b.total > 1_000_000 || b.covered > b.total)
        })
    {
        return Err(invalid("Invalid or empty test coverage"));
    }
    let root = project.root.canonicalize().map_err(failure)?;
    let dir = generate::directory(&root, &["build", "reports", "coverage"])?;
    let (suffix, body) = match format {
        Format::Html => (".html", html(files)),
        Format::Lcov => (".info", lcov(files)),
        Format::Cobertura => (".xml", cobertura(files)),
    };
    let mut out = tempfile::Builder::new()
        .prefix("Hypium-")
        .suffix(suffix)
        .tempfile_in(dir)
        .map_err(failure)?;
    out.write_all(body.as_bytes()).map_err(failure)?;
    Ok(out.keep().map_err(failure)?.1)
}

#[test]
fn reports_preserve_functions_and_escape_dynamic_text() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().canonicalize().unwrap();
    std::fs::write(root.join("app.ets"), "").unwrap();
    let data = "SF:app.ets\nFN:2,5,sum<T>\nFN:7,idle\nFNDA:5,sum<T>\nDA:2,5\nBRDA:2,0,0,2\nBRDA:2,0,1,0\nend_of_record\n";
    let mut files = crate::coverage::lcov(root, root, data).unwrap();
    files.extend(crate::coverage::json(root,root,r#"{"app.ets":{"fnMap":{"0":{"name":"idle","decl":{"start":{"line":7}}}},"f":{"0":2}}}"#).unwrap());
    crate::coverage::merge(&mut files);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].summary().functions.covered, 2);
    assert_eq!(files[0].functions[0].hits, 5);
    assert_eq!(
        files,
        crate::coverage::lcov(root, root, &lcov(&files)).unwrap()
    );
    assert!(html(&files).contains("sum&lt;T&gt;"));
    let xml = cobertura(&files);
    assert!(xml.contains("sum&lt;T&gt;") && xml.contains("50% (1/2)"));
}
