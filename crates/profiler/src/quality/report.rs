use open_deveco_core::{
    AppAnalyzerCategory as Category, AppQualityReport, BenchmarkThreshold, CoreError, CoreResult,
    QualityCheck, QualityFormat, QualityOutcome as Outcome, QualityRule as Rule, QualitySettings,
    QualitySource,
};
use std::fmt::Write;

pub(super) fn validate(settings: &QualitySettings) -> CoreResult<()> {
    let expected = QualitySettings::default().thresholds;
    if settings.categories.is_empty()
        || !(1..=60).contains(&settings.manual_seconds)
        || !(1..=5).contains(&settings.swipes)
        || !(1.0..=1000.).contains(&settings.frame_budget_ms)
        || settings.density.is_some_and(|d| !(0.25..=10.).contains(&d))
        || settings.thresholds.len() != expected.len()
        || expected.iter().any(|t| {
            !settings.thresholds.iter().any(|s| {
                s.rule == t.rule
                    && s.pass_max >= 0.
                    && s.pass_max <= s.warn_max
                    && s.warn_max.is_finite()
            })
        })
    {
        return Err(CoreError::InvalidInput(
            "Invalid AppAnalyzer settings".into(),
        ));
    }
    Ok(())
}

pub(super) struct Run<'a> {
    pub report: AppQualityReport,
    pub settings: &'a QualitySettings,
}

impl Run<'_> {
    pub(super) fn check(
        &mut self,
        category: Category,
        rule: Rule,
        value: Option<f64>,
        source: Option<QualitySource>,
    ) {
        let threshold = self
            .settings
            .thresholds
            .iter()
            .find(|t| t.rule == rule)
            .copied()
            .unwrap_or(BenchmarkThreshold {
                rule,
                pass_max: 0.,
                warn_max: match rule {
                    Rule::JsCrash
                    | Rule::NativeCrash
                    | Rule::Freeze
                    | Rule::Debuggable
                    | Rule::FrequentTimer
                    | Rule::FrequentLocation => 0.,
                    _ => 1.,
                },
            });
        let value = value.filter(|v| v.is_finite() && *v >= 0.);
        let outcome = match value {
            Some(v) if v <= threshold.pass_max => Outcome::Pass,
            Some(v) if v <= threshold.warn_max => Outcome::Warning,
            Some(_) => Outcome::Fail,
            None => Outcome::Unavailable,
        };
        self.report.checks.push(QualityCheck {
            category,
            threshold,
            value,
            outcome,
            source,
        });
    }

    pub(super) fn finish(mut self) -> AppQualityReport {
        let mut points = 0;
        let mut count = 0;
        let mut worst = Outcome::Pass;
        for check in &self.report.checks {
            match check.outcome {
                Outcome::Unavailable => {
                    if worst == Outcome::Pass {
                        worst = Outcome::Unavailable;
                    }
                    continue;
                }
                Outcome::Fail => worst = Outcome::Fail,
                Outcome::Warning => {
                    points += 50;
                    if worst != Outcome::Fail {
                        worst = Outcome::Warning;
                    }
                }
                Outcome::Pass => points += 100,
            }
            count += 1;
        }
        self.report.score = (count > 0).then(|| (points / count) as u8);
        self.report.outcome = Some(worst);
        self.report
    }
}

fn escape(value: &str, html: bool) -> String {
    let text = value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace(['\r', '\n'], " ");
    if html {
        text
    } else {
        let mut out = String::new();
        for c in text.chars() {
            if "\\`*_{}[]()#+-|!".contains(c) {
                out.push('\\')
            }
            out.push(c);
        }
        out
    }
}

pub(crate) fn render(report: &AppQualityReport, format: QualityFormat) -> CoreResult<String> {
    if format == QualityFormat::Json {
        return serde_json::to_string_pretty(report)
            .map_err(|e| CoreError::Internal(e.to_string()));
    }
    let html = format == QualityFormat::Html;
    let score = report
        .score
        .map_or_else(|| "—".into(), |n| format!("{n}/100"));
    let title = format!(
        "AppAnalyzer · {} · {} / {} · {:?} · {} · {:?}",
        escape(&report.bundle, html),
        escape(&report.product, html),
        escape(&report.build_mode, html),
        report.mode,
        score,
        report.outcome.unwrap_or(Outcome::Unavailable)
    );
    let mut out = if html {
        format!(
            "<!doctype html><meta charset=utf-8><title>AppAnalyzer</title><h1>{title}</h1><table><tr><th>Category<th>Rule<th>Value<th>Pass ≤<th>Warning ≤<th>Result<th>Source</tr>\n"
        )
    } else {
        format!(
            "# {title}\n\n| Category | Rule | Value | Pass ≤ | Warning ≤ | Result | Source |\n|---|---|---|---|---|---|---|\n"
        )
    };
    let source = |src: &Option<QualitySource>| {
        src.as_ref()
            .map(|s| {
                format!(
                    "{}:{}:{}",
                    escape(&s.path.to_string_lossy(), html),
                    s.line,
                    s.column
                )
            })
            .unwrap_or_default()
    };
    for c in &report.checks {
        let t = c.threshold;
        let cols = [
            format!("{:?}", c.category),
            format!("{:?}", t.rule),
            c.value.map_or_else(|| "—".into(), |n| format!("{n:.2}")),
            t.pass_max.to_string(),
            t.warn_max.to_string(),
            format!("{:?}", c.outcome),
            source(&c.source),
        ];
        if html {
            writeln!(out, "<tr><td>{}</tr>", cols.join("<td>")).unwrap()
        } else {
            writeln!(out, "| {} |", cols.join(" | ")).unwrap()
        }
    }
    out.push_str(if html {
        "</table><h2>UX</h2><ul>"
    } else {
        "\n## UX\n\n"
    });
    for v in &report.violations {
        let r = v.rect;
        writeln!(
            out,
            "{}{:?} · Page {} · {} #{} · [{},{}][{},{}] {}",
            if html { "<li>" } else { "- " },
            v.rule,
            v.page + 1,
            escape(&v.component, html),
            v.node + 1,
            r.left,
            r.top,
            r.right,
            r.bottom,
            source(&v.source)
        )
        .unwrap();
    }
    if html {
        out.push_str("</ul>");
    }
    Ok(out)
}
