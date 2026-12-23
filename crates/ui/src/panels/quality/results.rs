use super::*;
use crate::controls::progress_bar;
use crate::panels::{inspector, profiler};
use nsh_core::{PointerEvents, element::ImageSrc};
use open_deveco_core::{
    Diagnostic, DiagnosticSeverity, OverdrawRegion, QualityCategorySummary, QualityCheck,
    QualityOutcome, QualityRule, QualitySource, QualityThresholdScale, UiInspectorSnapshot, UiRect,
};

pub(super) fn rule_key(rule: Rule) -> &'static str {
    use Rule::*;
    match rule {
        Touch => "quality.touch",
        Overlap => "quality.overlap",
        Clipping => "quality.clipping",
        Accessibility => "quality.accessibility",
        Contrast => "quality.contrast",
        Stretch => "quality.stretch",
        ColdStartMs => "quality.cold",
        JankPercent => "quality.jank",
        MainThreadMs => "quality.main",
        DecodedImageMiB => "quality.image",
        BackgroundLockMs => "quality.lock",
        FrequentTimer => "energy_view.timer",
        FrequentLocation => "energy_view.wake",
        MemoryGrowthMiB => "quality.memory",
        JsCrash => "quality.js",
        NativeCrash => "quality.native",
        Freeze => "quality.freeze",
        PackageMiB => "quality.size",
        Compression => "quality.compression",
        Obfuscation => "quality.obfuscation",
        Debuggable => "quality.debug",
        PermissionReason => "quality.reason",
        DeviceTypes => "quality.device_types",
        ApiRange => "quality.api_range",
        FoldableLayout => "quality.foldable",
        UnprotectedAbilities => "quality.abilities",
        UnprotectedExtensions => "quality.extensions",
    }
}

fn score(report: &AppQualityReport) -> String {
    format!(
        "{} / 100",
        report
            .score
            .map(|n| n.to_string())
            .unwrap_or_else(|| "—".into())
    )
}
fn outcome_color(value: QualityOutcome) -> AdaptiveColor {
    match value {
        QualityOutcome::Pass => crate::theme::success(),
        QualityOutcome::Warning => crate::theme::warning(),
        QualityOutcome::Fail => theme().destructive,
        QualityOutcome::Unavailable => theme().muted_foreground,
    }
}

fn outcome(value: QualityOutcome) -> impl IntoElement {
    let key = match value {
        QualityOutcome::Pass => "quality.pass",
        QualityOutcome::Warning => "quality.warn",
        QualityOutcome::Fail => "quality.fail",
        QualityOutcome::Unavailable => "quality.na",
    };
    text(tr(key))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || outcome_color(value))
}

pub(super) fn category_key(category: Category) -> &'static str {
    match category {
        Category::Ux => "quality.ux",
        Category::Performance => "quality.performance",
        Category::Stability => "quality.stability",
        Category::Compliance => "quality.compliance",
        Category::Compatibility => "quality.compatibility",
        Category::Security => "quality.security",
    }
}

fn category_id(category: Category) -> &'static str {
    match category {
        Category::Ux => "ux",
        Category::Performance => "performance",
        Category::Stability => "stability",
        Category::Compliance => "compliance",
        Category::Compatibility => "compatibility",
        Category::Security => "security",
    }
}

fn format_value(value: Option<f64>) -> String {
    value.map_or_else(
        || "—".to_owned(),
        |v| {
            if v.fract() == 0. {
                format!("{v:.0}")
            } else {
                format!("{v:.2}")
            }
        },
    )
}

fn score_ring(score: Option<u8>, value: QualityOutcome) -> impl IntoElement {
    dynamic(move || {
        let circumference = 2.0 * std::f32::consts::PI * 42.0;
        let fraction = score.unwrap_or(0) as f32 / 100.0;
        let dash = circumference * fraction;
        let track = color(theme().muted).to_hex();
        let tint = color(outcome_color(value)).to_hex();
        let markup = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 104 104"><circle cx="52" cy="52" r="42" fill="none" stroke="{track}" stroke-width="9"/><circle cx="52" cy="52" r="42" fill="none" stroke="{tint}" stroke-width="9" stroke-linecap="round" stroke-dasharray="{dash:.2} {circumference:.2}" transform="rotate(-90 52 52)"/></svg>"#
        );
        view()
            .relative()
            .w(px(104.))
            .h(px(104.))
            .flex_shrink_0()
            .test_id("quality.score-ring")
            .child(
                view()
                    .absolute()
                    .inset_0()
                    .w_full()
                    .h_full()
                    .child(svg(ImageSrc::svg_markup(&markup)).w_full().h_full()),
            )
            .child(
                view()
                    .absolute()
                    .inset_0()
                    .w_full()
                    .h_full()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(
                        text(score.map_or_else(|| "—".to_owned(), |n| n.to_string()))
                            .text_size(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        text(tr("quality.out_of"))
                            .text_size(px(10.))
                            .text_color(|| theme().muted_foreground),
                    ),
            )
    })
}

fn count_chip(label: String, value: usize, tone: AdaptiveColor) -> impl IntoElement {
    text(format!("{label} {value}"))
        .text_size(px(10.5))
        .text_color(move || tone)
}

fn category_card(
    summary: &QualityCategorySummary,
    baseline: Option<&QualityCategorySummary>,
) -> impl IntoElement {
    let category = summary.category;
    let status = summary.outcome;
    let score = summary.score;
    let passed = summary.passed;
    let warnings = summary.warnings;
    let failed = summary.failed;
    let unavailable = summary.unavailable;
    let old_score = baseline.and_then(|b| b.score);
    let active = move || state().with(|s| s.category_filter == Some(category));
    button()
        .test_id(&format!("quality.category.{}", category_id(category)))
        .flex_col()
        .flex_1()
        .min_w(px(132.))
        .p_2()
        .gap_1()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || {
            if active() {
                theme().ring
            } else {
                theme().border
            }
        })
        .bg(move || {
            if active() {
                theme().sidebar_accent
            } else {
                theme().card
            }
        })
        .hover(|s| s.border_color(|| theme().ring.opacity(0.65)))
        .selected(active)
        .on_press(move || {
            state().update(|s| {
                s.category_filter = if s.category_filter == Some(category) {
                    None
                } else {
                    Some(category)
                }
            })
        })
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap_1()
                .child(
                    text(tr(category_key(category)))
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().foreground),
                )
                .child(outcome(status)),
        )
        .child(
            row()
                .items_end()
                .gap_1()
                .child(
                    text(score.map_or_else(|| "—".to_owned(), |n| n.to_string()))
                        .text_size(px(19.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                )
                .child(when(
                    move || old_score.is_some() && score.is_some(),
                    move || {
                        let delta = score.unwrap_or(0) as i16 - old_score.unwrap_or(0) as i16;
                        text(format!("{delta:+}"))
                            .text_size(px(10.5))
                            .text_color(move || {
                                if delta >= 0 {
                                    crate::theme::success()
                                } else {
                                    theme().destructive
                                }
                            })
                    },
                )),
        )
        .child(progress_bar(
            move || score.unwrap_or(0) as f32,
            move || outcome_color(status),
        ))
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap_1()
                .child(count_chip(
                    tr("quality.pass")().to_string(),
                    passed,
                    crate::theme::success(),
                ))
                .child(count_chip(
                    tr("quality.warn")().to_string(),
                    warnings,
                    crate::theme::warning(),
                ))
                .child(count_chip(
                    tr("quality.fail")().to_string(),
                    failed,
                    theme().destructive,
                ))
                .child(when(
                    move || unavailable > 0,
                    move || {
                        count_chip(
                            tr("quality.na")().to_string(),
                            unavailable,
                            theme().muted_foreground,
                        )
                    },
                )),
        )
}

fn category_cards(report: &AppQualityReport, baseline: Option<&AppQualityReport>) -> View {
    let summaries = report.category_summaries();
    let base = baseline.map(AppQualityReport::category_summaries);
    let mut cards = row().w_full().flex_wrap().gap_2();
    for summary in &summaries {
        let baseline = base
            .as_ref()
            .and_then(|items| items.iter().find(|s| s.category == summary.category));
        cards = cards.child(category_card(summary, baseline));
    }
    cards
}

fn scorecard(report: &AppQualityReport, baseline: Option<&AppQualityReport>) -> View {
    let status = report.outcome.unwrap_or(QualityOutcome::Unavailable);
    let mut summary = column()
        .flex_1()
        .min_w(px(180.))
        .gap_1()
        .child(
            row()
                .w_full()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(heading("quality.report"))
                .child(outcome(status))
                .child(
                    text(score(report))
                        .test_id("quality.score")
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                ),
        )
        .child(
            text(format!(
                "{} · {} / {}",
                report.bundle, report.product, report.build_mode
            ))
            .truncate()
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        );
    if let Some(base) = baseline {
        let delta = report
            .score
            .zip(base.score)
            .map(|(new, old)| new as i16 - old as i16);
        let mut line = format!(
            "{} · {} · {} / {} · {}",
            tr("quality.baseline")(),
            date(base),
            base.product,
            base.build_mode,
            score(base)
        );
        if let Some(delta) = delta {
            line.push_str(&format!(" ({delta:+})"));
        }
        summary = summary.child(
            text(line)
                .test_id("quality.baseline-summary")
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    }
    column()
        .w_full()
        .gap_2()
        .child(
            row()
                .w_full()
                .gap_3()
                .items_center()
                .flex_wrap()
                .child(score_ring(report.score, status))
                .child(summary),
        )
        .child(category_cards(report, baseline))
}

fn report_filters() -> impl IntoElement {
    dynamic(|| {
        row()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                scope_chip(
                    tr("quality.all"),
                    move || state().with(|s| s.category_filter.is_none()),
                    || state().update(|s| s.category_filter = None),
                )
                .test_id("quality.filter.all"),
            )
            .child(
                scope_chip(
                    tr("quality.failures_only"),
                    move || state().with(|s| s.failures_only),
                    || state().update(|s| s.failures_only = !s.failures_only),
                )
                .test_id("quality.filter.failures"),
            )
    })
}

fn metric(label: &'static str, value: String, extra: Option<String>) -> View {
    let mut column = column().gap_0().child(
        text(tr(label))
            .text_size(px(10.5))
            .text_color(|| theme().muted_foreground),
    );
    column = column.child(
        text(value)
            .text_size(px(12.5))
            .text_color(|| theme().foreground),
    );
    if let Some(extra) = extra {
        column = column.child(
            text(extra)
                .text_size(px(10.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    column
}

fn threshold_bar(scale: QualityThresholdScale) -> View {
    view()
        .relative()
        .w_full()
        .h(px(12.))
        .rounded_full()
        .overflow_hidden()
        .bg(|| theme().muted)
        .test_id("quality.threshold-bar")
        .child(
            view()
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .h_full()
                .w(relative(scale.pass))
                .bg(move || crate::theme::success().opacity(0.45)),
        )
        .child(
            view()
                .absolute()
                .left(relative(scale.pass))
                .top(px(0.))
                .h_full()
                .w(relative((scale.warn - scale.pass).max(0.)))
                .bg(move || crate::theme::warning().opacity(0.45)),
        )
        .child(
            view()
                .absolute()
                .left(relative(scale.value.clamp(0., 0.96)))
                .top(px(0.))
                .h_full()
                .w(px(3.))
                .bg(|| theme().foreground),
        )
}

fn check_drawer(
    report: &AppQualityReport,
    index: usize,
    baseline: Option<&AppQualityReport>,
) -> View {
    let check: &QualityCheck = &report.checks[index];
    let rule = check.threshold.rule;
    let category = check.category;
    let status = check.outcome;
    let source = check.source.clone();
    let finding = report.violations.iter().position(|v| v.rule == rule);
    let old_value = baseline.and_then(|base| {
        base.checks
            .iter()
            .find(|c| c.category == category && c.threshold.rule == rule)
            .and_then(|c| c.value)
    });
    let delta = check.value.zip(old_value).map(|(new, old)| new - old);
    let mut body = column()
        .w_full()
        .p_2()
        .gap_2()
        .rounded(px(6.))
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .test_id("quality-rule-drawer")
        .child(
            row()
                .w_full()
                .items_center()
                .gap_2()
                .child(
                    text(tr(rule_key(rule)))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(tr(category_key(category)))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(outcome(status))
                .child(
                    icon_button(
                        Lucide::X,
                        tr("tab_menu.close"),
                        || false,
                        || state().update(|s| s.selected_check = None),
                    )
                    .test_id("quality-close-check"),
                ),
        )
        .child(
            text(tr("quality.requirement"))
                .w_full()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap_3()
                .child(metric(
                    "quality.measured",
                    format_value(check.value),
                    delta.map(|d| format!("{d:+.2}")),
                ))
                .child(metric(
                    "quality.pass_limit",
                    format_value(Some(check.threshold.pass_max)),
                    None,
                ))
                .child(metric(
                    "quality.warn_limit",
                    format_value(Some(check.threshold.warn_max)),
                    None,
                )),
        );
    if let Some(scale) = check.threshold_scale() {
        body = body.child(threshold_bar(scale));
    }
    let mut actions = row().w_full().flex_wrap().gap_2();
    if let Some(source) = source {
        actions = actions.child(
            secondary_button(tr("quality.source"), move || locate(&source))
                .test_id("quality-check-source"),
        );
    }
    if let Some(finding) = finding {
        actions = actions.child(
            secondary_button(tr("quality.show_finding"), move || {
                state().update(|s| s.violation = Some(finding))
            })
            .test_id("quality-show-finding"),
        );
    }
    if let Some(base) = baseline
        && let Some(old) = base
            .checks
            .iter()
            .find(|c| c.category == check.category && c.threshold.rule == check.threshold.rule)
    {
        body = body.child(
            text(format!(
                "{} · {}: {}",
                tr("quality.baseline")(),
                tr(rule_key(rule))(),
                format_value(old.value)
            ))
            .text_size(px(11.))
            .text_color(|| theme().muted_foreground),
        );
    }
    body.child(actions)
}

fn thumbnail(
    snapshot: &UiInspectorSnapshot,
    rect: Option<UiRect>,
    active: bool,
    page: usize,
) -> View {
    let (w, h) = (snapshot.screen_width.max(1), snapshot.screen_height.max(1));
    let mut thumb = view()
        .relative()
        .w(px(66.))
        .h(px(48.))
        .rounded(px(3.))
        .overflow_hidden()
        .border_1()
        .border_color(move || if active { theme().ring } else { theme().border })
        .bg(|| theme().background);
    if let Some(png) = snapshot.screenshot_png.as_deref() {
        let uri = SharedString::from(inspector::screenshot_data_uri(png));
        thumb = thumb.child(
            image(ImageSrc::from(uri))
                .absolute()
                .inset_0()
                .w_full()
                .h_full()
                .object_fit(ResizeMode::Contain)
                .pointer_events(PointerEvents::None),
        );
    }
    if let Some(rect) = rect {
        thumb = thumb.child(
            view()
                .absolute()
                .left(relative(rect.left as f32 / w as f32))
                .top(relative(rect.top as f32 / h as f32))
                .w(relative(rect.width() as f32 / w as f32))
                .h(relative(rect.height() as f32 / h as f32))
                .bg(move || color(theme().ring).opacity(0.42))
                .pointer_events(PointerEvents::None),
        );
    }
    thumb.child(
        text((page + 1).to_string())
            .absolute()
            .right(px(2.))
            .bottom(px(1.))
            .text_size(px(9.))
            .text_color(|| theme().muted_foreground),
    )
}

fn filmstrip(report: &AppQualityReport, active_page: usize, active_rect: Option<UiRect>) -> View {
    let mut strip = row()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_1()
        .pt_1()
        .test_id("quality.filmstrip");
    for (page, snapshot) in report.pages.iter().enumerate() {
        let active = page == active_page;
        let first = report.violations.iter().position(|v| v.page == page);
        let rect = report
            .violations
            .iter()
            .find(|v| v.page == page)
            .map(|v| v.rect);
        let view_rect = if active { active_rect.or(rect) } else { rect };
        let button = button()
            .p(px(0.))
            .flex_shrink_0()
            .rounded(px(3.))
            .hover(|s| s.border_color(|| theme().ring))
            .disabled(move || first.is_none())
            .on_press(move || {
                if let Some(first) = first {
                    state().update(|s| s.violation = Some(first));
                }
            })
            .test_id(&format!("quality.filmstrip.{page}"))
            .child(thumbnail(snapshot, view_rect, active, page));
        strip = strip.child(button);
    }
    strip
}

fn date(report: &AppQualityReport) -> String {
    chrono::DateTime::from_timestamp_millis(report.recorded_ms)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

pub(super) fn history() -> impl IntoElement {
    dynamic(|| {
        let reports = state().with(|s| s.reports.clone());
        let mut list = column().child(heading("quality.history"));
        if reports.is_empty() {
            list = list.child(hint("quality.empty"))
        }
        for (index, report) in reports.iter().enumerate() {
            let title = format!(
                "{} · {} · {} · {}",
                date(report),
                report.bundle,
                report.product,
                score(report)
            );
            let baseline = report.clone();
            let active = state().with(|s| {
                s.baseline
                    .as_ref()
                    .is_some_and(|r| r.recorded_ms == report.recorded_ms)
            });
            list = list.child(
                row()
                    .child(secondary_button(title, move || {
                        state().update(|s| {
                            s.page = Page::Report;
                            s.selected = index;
                            s.violation = None;
                            s.selected_check = None;
                        })
                    }))
                    .child(scope_chip(
                        tr("quality.baseline"),
                        move || active,
                        move || {
                            state().update(|s| s.baseline = (!active).then(|| baseline.clone()))
                        },
                    )),
            );
        }
        list.into_element()
    })
}

fn locate(source: &QualitySource) {
    store::open_diagnostic_location(
        store::current_project_root().join(&source.path),
        source.line as u32,
        source.column as u32,
    );
}

fn quality_diagnostic(source: &QualitySource, rule: QualityRule, value: Option<f64>) -> Diagnostic {
    let mut message = tr(rule_key(rule))().to_string();
    if let Some(value) = value {
        if value.fract() == 0. {
            message.push_str(&format!(": {value:.0}"));
        } else {
            message.push_str(&format!(": {value:.2}"));
        }
    }
    Diagnostic {
        file: store::current_project_root().join(&source.path),
        line: source.line as u32,
        column: source.column as u32,
        severity: DiagnosticSeverity::Warning,
        code: Some(rule_key(rule).to_owned()),
        message,
        range: None,
    }
}

fn level_color(n: u8) -> AdaptiveColor {
    match n {
        1 => theme().ring,
        2 => crate::theme::success(),
        3 => crate::theme::warning(),
        _ => theme().destructive,
    }
}
fn canvas(
    snapshot: &UiInspectorSnapshot,
    selected: UiRect,
    regions: Vec<OverdrawRegion>,
) -> impl IntoElement {
    let (w, h) = (snapshot.screen_width.max(1), snapshot.screen_height.max(1));
    let scale = (300. / w as f32).min(210. / h as f32);
    let mut image_view = view()
        .relative()
        .w(px(w as f32 * scale))
        .h(px(h as f32 * scale))
        .bg(|| theme().background)
        .overflow_hidden();
    if let Some(png) = snapshot.screenshot_png.as_deref() {
        let uri = SharedString::from(inspector::screenshot_data_uri(png));
        image_view = image_view.child(
            image(ImageSrc::from(uri))
                .absolute()
                .inset_0()
                .w_full()
                .h_full()
                .object_fit(ResizeMode::Contain)
                .pointer_events(PointerEvents::None),
        );
    }
    for region in regions {
        let rect = region.rect;
        image_view = image_view.child(
            view()
                .absolute()
                .left(relative(rect.left as f32 / w as f32))
                .top(relative(rect.top as f32 / h as f32))
                .w(relative(rect.width() as f32 / w as f32))
                .h(relative(rect.height() as f32 / h as f32))
                .bg(move || color(level_color(region.layers)).opacity(0.38))
                .pointer_events(PointerEvents::None),
        );
    }
    image_view = image_view.child(inspector::overlay_box(selected, w, h, true));
    scroll().w_full().h(px(h as f32 * scale + 6.)).child(
        view()
            .min_w(px(w as f32 * scale))
            .w_full()
            .items_center()
            .justify_center()
            .child(image_view),
    )
}

fn selected_issue(report: &AppQualityReport, i: usize) -> View {
    let Some(issue) = report.violations.get(i) else {
        return view();
    };
    let Some(snapshot) = report.pages.get(issue.page) else {
        return view();
    };
    let mut detail = column()
        .child(
            row()
                .child(
                    icon_button(
                        Lucide::ChevronLeft,
                        tr("quality.previous"),
                        || false,
                        move || state().update(|s| s.violation = i.checked_sub(1)),
                    )
                    .disabled(move || i == 0),
                )
                .child(
                    text(format!(
                        "{}/{} · {} #{} · {}",
                        i + 1,
                        report.violations.len(),
                        issue.component,
                        issue.node + 1,
                        nsh_core::t!(rule_key(issue.rule))
                    ))
                    .text_size(px(12.)),
                )
                .child(
                    icon_button(
                        Lucide::ChevronRight,
                        tr("quality.next"),
                        || false,
                        move || {
                            state().update(|s| {
                                if s.reports
                                    .get(s.selected)
                                    .is_some_and(|r| i + 1 < r.violations.len())
                                {
                                    s.violation = Some(i + 1);
                                }
                            })
                        },
                    )
                    .disabled({
                        let last = i + 1 == report.violations.len();
                        move || last
                    }),
                )
                .child(
                    icon_button(
                        Lucide::X,
                        tr("tab_menu.close"),
                        || false,
                        || {
                            state().update(|s| s.violation = None);
                        },
                    )
                    .test_id("quality-close-finding"),
                ),
        )
        .child(canvas(snapshot, issue.rect, vec![]))
        .child(filmstrip(report, issue.page, Some(issue.rect)));
    let ai_available = issue.source.is_some();
    let ai_source = issue.source.clone();
    let ai_value = report
        .checks
        .iter()
        .find(|check| check.threshold.rule == issue.rule)
        .and_then(|check| check.value);
    let mut actions = row().child(secondary_button(tr("quality.inspect"), move || {
        let Some(report) = state().with_untracked(|s| s.reports.get(s.selected).cloned()) else {
            return;
        };
        if let Some(issue) = report.violations.get(i)
            && let Some(page) = report.pages.get(issue.page)
            && issue.node < page.nodes.len()
        {
            inspector::inspect_quality_node(page, issue.node);
        }
    }));
    if let Some(src) = issue.source.clone() {
        actions = actions.child(secondary_button(tr("quality.source"), move || locate(&src)));
    }
    {
        let rule = issue.rule;
        actions = actions.child(
            secondary_button(tr("ai.fix_action"), move || {
                let Some(source) = ai_source.clone() else {
                    return;
                };
                store::ai::fix(quality_diagnostic(&source, rule, ai_value));
            })
            .test_id("quality-ai-fix")
            .disabled(move || !ai_available),
        );
    }
    if profiler::quality_has_profiler(issue.rule) {
        let rule = issue.rule;
        actions = actions.child(
            secondary_button(tr("quality.open_profiler"), move || {
                profiler::open_quality_rule(rule);
            })
            .test_id("quality-open-profiler"),
        );
    }
    if snapshot.screenshot_png.is_none() {
        detail = detail.child(hint("quality.no_image"))
    }
    detail.child(actions)
}

pub(super) fn report() -> impl IntoElement {
    dynamic(|| {
        let Some((report, selected)) =
            state().with(|s| Some((s.reports.get(s.selected)?.clone(), s.violation)))
        else {
            return view().into_element();
        };
        let baseline = state()
            .with(|s| s.baseline.clone())
            .filter(|r| r.recorded_ms != report.recorded_ms && r.bundle == report.bundle);
        let selected_check = state().with(|s| s.selected_check);
        let active_category = state().with(|s| s.category_filter);
        let failures_only = state().with(|s| s.failures_only);
        let mut body = column()
            .child(scorecard(&report, baseline.as_deref()))
            .child(
                row()
                    .child(text(tr("quality.export")).text_size(px(12.)))
                    .child(secondary_button("JSON", || {
                        export(QualityFormat::Json, "json")
                    }))
                    .child(secondary_button("Markdown", || {
                        export(QualityFormat::Markdown, "md")
                    }))
                    .child(secondary_button("HTML", || {
                        export(QualityFormat::Html, "html")
                    })),
            )
            .child(report_filters());
        if let Some(index) = selected_check
            && report.checks.get(index).is_some()
        {
            body = body.child(check_drawer(&report, index, baseline.as_deref()));
        }
        if let Some(i) = selected {
            body = body.child(selected_issue(&report, i))
        }
        let mut list = column().gap_1();
        let mut visible = 0usize;
        for (check_index, check) in report.checks.iter().enumerate() {
            if active_category.is_some_and(|category| check.category != category) {
                continue;
            }
            if failures_only && check.outcome != QualityOutcome::Fail {
                continue;
            }
            visible += 1;
            let rule = check.threshold.rule;
            let finding = report.violations.iter().position(|v| v.rule == rule);
            let source = check
                .source
                .clone()
                .or_else(|| finding.and_then(|i| report.violations.get(i)?.source.clone()));
            let enabled = finding.is_some() || source.is_some();
            let value = check.value.map_or_else(
                || "—".to_owned(),
                |v| {
                    if v.fract() == 0. {
                        format!("{v:.0}")
                    } else {
                        format!("{v:.2}")
                    }
                },
            );
            let delta = baseline.as_ref().and_then(|b| {
                let old = b
                    .checks
                    .iter()
                    .find(|c| c.category == check.category && c.threshold.rule == rule)?
                    .value?;
                Some(check.value? - old)
            });
            let value = delta.map_or_else(|| value.clone(), |d| format!("{value} ({d:+.2})"));
            let ai_available = source.is_some();
            let ai_source = source.clone();
            let ai_value = check.value;
            let active = move || state().with(|s| s.selected_check == Some(check_index));
            let mut row_view = view()
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    button()
                        .test_id(&format!("quality.check.{check_index}"))
                        .flex_row()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(26.))
                        .px_1()
                        .gap_2()
                        .items_center()
                        .selected(active)
                        .style_when(active, |s| s.bg(|| theme().sidebar_accent))
                        .hover(move |s| if enabled { s.bg(|| theme().accent) } else { s })
                        .on_press(move || {
                            state().update(|s| {
                                s.selected_check = Some(check_index);
                                if let Some(finding) = finding {
                                    s.violation = Some(finding);
                                }
                            });
                        })
                        .child(
                            text(tr(rule_key(rule)))
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(move || {
                                    if enabled {
                                        theme().foreground
                                    } else {
                                        theme().muted_foreground
                                    }
                                }),
                        )
                        .child(text(value).text_size(px(12.)))
                        .child(outcome(check.outcome))
                        .child(lucide_icon(
                            if enabled {
                                Lucide::ChevronRight
                            } else {
                                Lucide::Minus
                            },
                            12.,
                            || color(theme().muted_foreground),
                        )),
                );
            row_view = row_view.child(
                icon_button(
                    Lucide::Sparkles,
                    tr("ai.fix_action"),
                    || false,
                    move || {
                        let Some(source) = ai_source.clone() else {
                            return;
                        };
                        store::ai::fix(quality_diagnostic(&source, rule, ai_value));
                    },
                )
                .test_id(&format!("quality-check-ai-fix-{check_index}"))
                .disabled(move || !ai_available),
            );
            if profiler::quality_has_profiler(rule) {
                row_view = row_view.child(
                    icon_button(
                        Lucide::Gauge,
                        tr("quality.open_profiler"),
                        || false,
                        move || {
                            profiler::open_quality_rule(rule);
                        },
                    )
                    .test_id(&format!("quality-check-profiler-{check_index}")),
                );
            }
            list = list.child(row_view);
        }
        if visible == 0 && !report.checks.is_empty() {
            body = body.child(hint("quality.no_matching_checks"));
        }
        body.child(list)
            .child(hint("quality.score_hint"))
            .into_element()
    })
}

// Steps are one-based prefix lengths. Zero is reserved for an empty frame.
// Clamp against live state as multiple presses may precede the next render.
fn bounded_step(target: usize, total: usize) -> usize {
    target.max(1).min(total)
}

fn select_step(target: impl FnOnce(usize) -> usize) {
    state().update(|s| {
        let total = s.frame.as_ref().map_or(0, |frame| frame.steps.len());
        s.step = bounded_step(target(s.step), total);
    })
}

pub(super) fn graphics() -> impl IntoElement {
    column()
        .child(heading("quality.graphics"))
        .child(selectors())
        .child(primary_icon_button(
            Lucide::Scan,
            tr("quality.capture"),
            || run(None),
        ))
        .child(dynamic(|| {
            let Some((frame, count, heat)) =
                state().with(|s| Some((s.frame.clone()?, s.step, s.heat)))
            else {
                return hint("quality.graphics_hint").into_element();
            };
            let total = frame.steps.len();
            let count = bounded_step(count, total);
            let Some(step) = frame.steps.get(count.saturating_sub(1)) else {
                return hint("quality.graphics_hint").into_element();
            };
            let regions = if heat {
                app_services().profiler.overdraw(&frame, count)
            } else {
                vec![]
            };
            let mut body = column().child(hint(if frame.layout_only {
                "quality.estimate"
            } else {
                "quality.render"
            }));
            let mut scale = row().child(scope_chip(
                tr("quality.heat"),
                move || heat,
                || state().update(|s| s.heat = !s.heat),
            ));
            for n in 1..=4 {
                scale = scale.child(
                    text(if n == 4 {
                        "4×+".into()
                    } else {
                        format!("{n}×")
                    })
                    .text_size(px(12.))
                    .text_color(move || level_color(n)),
                );
            }
            body = body
                .child(scale)
                .child(canvas(&frame.snapshot, step.rect, regions));
            if frame.snapshot.screenshot_png.is_none() {
                body = body.child(hint("quality.no_image"))
            }
            let mut list = column().gap_0();
            for (i, item) in frame.steps.iter().enumerate() {
                let duration = item
                    .duration_ms
                    .map(|n| format!("{n:.2} ms"))
                    .unwrap_or_else(|| "—".into());
                list = list.child(
                    button()
                        .flex_row()
                        .flex_shrink_0()
                        .w_full()
                        .min_w(px(0.))
                        .h(px(24.))
                        .pl(px(4. + item.depth.min(14) as f32 * 8.))
                        .pr_1()
                        .items_center()
                        .bg(move || {
                            if count == i + 1 {
                                theme().accent
                            } else {
                                theme().card
                            }
                        })
                        .hover(|s| s.bg(|| theme().muted))
                        .selected(move || count == i + 1)
                        .on_press(move || select_step(|_| i + 1))
                        .child(
                            text(item.name.clone())
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.)),
                        )
                        .child(text(duration).text_size(px(12.))),
                );
            }
            let bytes = |v: Option<u64>| v.map_or_else(|| "—".into(), |v| format!("{v} B"));
            body.child(
                row()
                    .child(
                        icon_button(
                            Lucide::ChevronLeft,
                            tr("quality.previous"),
                            || false,
                            || select_step(|n| n.saturating_sub(1)),
                        )
                        .disabled(move || count <= 1),
                    )
                    .child(text(format!("{count} / {total} · {}", step.name)).text_size(px(12.)))
                    .child(
                        icon_button(
                            Lucide::ChevronRight,
                            tr("quality.next"),
                            || false,
                            || select_step(|n| n.saturating_add(1)),
                        )
                        .disabled(move || count >= total),
                    ),
            )
            .child(
                text(format!(
                    "{} {} · {} {}",
                    nsh_core::t!("quality.texture"),
                    bytes(step.texture_bytes),
                    nsh_core::t!("quality.buffer"),
                    bytes(step.framebuffer_bytes)
                ))
                .text_size(px(12.)),
            )
            .child(scroll().w_full().h(px(170.)).child(list))
            .into_element()
        }))
}

#[test]
fn step_limits_include_empty_capture_and_repeated_presses() {
    assert_eq!(bounded_step(1, 0), 0);
    assert_eq!(bounded_step(0, 3), 1);
    assert_eq!(bounded_step(usize::MAX, 3), 3);
    assert_eq!(bounded_step(2, 3), 2);
}
