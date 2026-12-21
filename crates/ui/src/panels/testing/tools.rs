use super::*;
use open_deveco_core::{CoverageReportFormat, TestCase, TestEvidence, TestSuite};
use testing::recording::{self as capture, Phase};

/// Keep individual data rows, but point run/debug actions at their source case.
pub(super) fn cases<'a>(
    suite: &'a TestSuite,
    t: &testing::Tree,
    matched: bool,
    filter: &str,
    failed: bool,
) -> Vec<(&'a TestCase, TestId)> {
    let key = suite.id(None);
    let mut rows = Vec::new();
    let mut found = BTreeSet::new();
    let mut order = std::collections::BTreeMap::new();
    for (index, c) in suite.cases.iter().enumerate() {
        order.insert(c.name.as_str(), (index, c));
    }
    for (id, r) in t.results.range(key.clone()..) {
        if id.suite != key.suite || id.kind != key.kind || id.module != key.module {
            break;
        }
        let Some(name) = id.case.as_deref() else {
            continue;
        };
        let source = order.get(name).or_else(|| {
            let split = name.rfind(['_', '[', '('])?;
            order
                .get(&name[..split])
                .filter(|(_, c)| c.matches_name(name))
        });
        if let Some((_, c)) = source {
            found.insert(c.name.as_str());
            if (matched || name.to_lowercase().contains(filter))
                && (!failed || r.status == TestStatus::Failed)
            {
                rows.push((*c, id.clone()));
            }
        }
    }
    if !failed {
        for c in &suite.cases {
            if !found.contains(c.name.as_str())
                && (matched || c.name.to_lowercase().contains(filter))
            {
                rows.push((c, suite.id(Some(c))));
            }
        }
    }
    rows.sort_by_key(|(case, id)| {
        let duration = if t.by_duration {
            t.results.get(id).and_then(|r| r.duration_ms)
        } else {
            None
        };
        (std::cmp::Reverse(duration), order[case.name.as_str()].0)
    });
    rows
}

pub(super) fn recording() -> impl IntoElement {
    row().child(dynamic(|| {
        let phase = capture::phase();
        let (icon, key) = match phase {
            Phase::Idle => (Lucide::CircleDot, "testing.record"),
            Phase::Starting | Phase::Playing => (Lucide::Square, "testing.abort"),
            Phase::Recording => (Lucide::Square, "testing.finish"),
            Phase::Stopping => (Lucide::Square, "testing.stopping"),
        };
        let mut group = row().child(
            icon_button(
                icon,
                tr(key),
                move || phase != Phase::Idle,
                move || {
                    if phase == Phase::Idle {
                        capture::start(false)
                    } else {
                        capture::stop()
                    }
                },
            )
            .test_id("hypium.record")
            .disabled(move || {
                phase == Phase::Stopping || phase == Phase::Idle && !capture::available()
            }),
        );
        if phase != Phase::Idle {
            let key = match phase {
                Phase::Playing => "testing.playing",
                Phase::Starting => "testing.starting",
                Phase::Recording => "testing.recording",
                _ => "testing.stopping",
            };
            group = group.child(
                text(tr(key))
                    .text_size(px(12.))
                    .text_color(crate::theme::link),
            );
        } else if capture::count() > 0 {
            group = group
                .child(
                    icon_button(
                        Lucide::Play,
                        tr("testing.replay"),
                        || false,
                        || capture::start(true),
                    )
                    .test_id("hypium.replay")
                    .disabled(|| !capture::available()),
                )
                .child(text(SharedString::from(capture::count().to_string())).text_size(px(12.)));
        }
        group
    }))
}

pub(super) fn exports() -> View {
    let mut buttons = row().flex_wrap();
    for (format, label) in [
        (CoverageReportFormat::Html, "HTML"),
        (CoverageReportFormat::Lcov, "LCOV"),
        (CoverageReportFormat::Cobertura, "Cobertura"),
    ] {
        buttons = buttons.child(
            button()
                .h(px(24.))
                .px_2()
                .gap_1()
                .rounded(px(4.))
                .flex_row()
                .items_center()
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || testing::export_coverage(format))
                .child(lucide_icon(Lucide::FileDown, 13., || {
                    color(theme().muted_foreground)
                }))
                .child(text(label).text_size(px(12.))),
        );
    }
    buttons
}

pub(super) fn evidence(e: &TestEvidence) -> View {
    let mut panel = view()
        .flex_col()
        .w_full()
        .gap_1()
        .child(text(tr("testing.evidence")).font_weight(FontWeight::SEMIBOLD));
    if let Some(screen) = &e.screen {
        let uri = SharedString::from(crate::panels::inspector::screenshot_data_uri(&screen.png));
        panel = panel.child(
            image(nsh_core::element::ImageSrc::from(uri))
                .w_full()
                .h(px(216.))
                .object_fit(ResizeMode::Contain),
        );
    }
    let mut layout = view().flex_col().w_full();
    for node in &e.layout {
        let label = format!(
            "{} {} {} {}",
            node.widget_type, node.id, node.text, node.bounds
        );
        layout = layout.child(
            text(SharedString::from(label))
                .pl(px(8. * node.depth.min(12) as f32))
                .text_size(px(12.)),
        );
    }
    panel.child(layout)
}
