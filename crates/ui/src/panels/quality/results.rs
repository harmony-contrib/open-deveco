use super::*;
use crate::{panels::inspector, panels::profiler};
use nsh_core::{PointerEvents, element::ImageSrc};
use open_deveco_core::{
    Diagnostic, DiagnosticSeverity, OverdrawRegion, QualityOutcome, QualityRule, QualitySource,
    UiInspectorSnapshot, UiRect,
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
        .text_color(move || match value {
            QualityOutcome::Pass => crate::theme::success(),
            QualityOutcome::Warning => crate::theme::warning(),
            QualityOutcome::Fail => theme().destructive,
            QualityOutcome::Unavailable => theme().muted_foreground,
        })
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
        .child(canvas(snapshot, issue.rect, vec![]));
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
        let mut body = column()
            .child(
                row()
                    .child(heading("quality.report"))
                    .child(
                        text(score(&report))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(18.)),
                    )
                    .child(outcome(
                        report.outcome.unwrap_or(QualityOutcome::Unavailable),
                    )),
            )
            .child(
                text(format!(
                    "{} · {} / {}",
                    report.bundle, report.product, report.build_mode
                ))
                .truncate()
                .text_size(px(12.)),
            )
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
            );
        let baseline = state()
            .with(|s| s.baseline.clone())
            .filter(|r| r.recorded_ms != report.recorded_ms && r.bundle == report.bundle);
        if let Some(base) = &baseline {
            body = body.child(
                text(format!(
                    "{} · {} · {} / {} · {}",
                    tr("quality.baseline")(),
                    date(base),
                    base.product,
                    base.build_mode,
                    score(base)
                ))
                .text_size(px(12.)),
            );
        }
        if let Some(i) = selected {
            body = body.child(selected_issue(&report, i))
        }
        let mut list = column().gap_1();
        for (check_index, check) in report.checks.iter().enumerate() {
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
            let mut row_view = view()
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    button()
                        .flex_row()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(26.))
                        .px_1()
                        .gap_2()
                        .items_center()
                        .disabled(move || !enabled)
                        .hover(move |s| if enabled { s.bg(|| theme().accent) } else { s })
                        .on_press(move || {
                            if let Some(src) = &source {
                                locate(src)
                            } else if finding.is_some() {
                                state().update(|s| s.violation = finding)
                            }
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
