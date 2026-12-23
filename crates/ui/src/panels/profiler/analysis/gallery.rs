//! Full-canvas Profiler scenario template gallery. Cards show the lanes and
//! parameter presets each collector produces before a session exists.
use super::*;
use crate::controls::lucide_icon;
use nsh_core::prelude::AdaptiveColor;
use open_deveco_core::PROFILE_SCENARIO_TEMPLATES;

fn icon(kind: Kind) -> Lucide {
    SCENES
        .iter()
        .find(|entry| entry.0 == kind)
        .map_or(Lucide::Activity, |entry| entry.2)
}

fn lane_color(index: usize) -> AdaptiveColor {
    match index % 5 {
        0 => theme().ring,
        1 => crate::theme::success(),
        2 => crate::theme::warning(),
        3 => theme().destructive,
        _ => theme().muted_foreground,
    }
}

fn card(template: &'static open_deveco_core::ProfileScenarioTemplate) -> AnyElement {
    let kind = template.kind;
    let selected = move || profiler_kind() == kind;
    let title = tr(template.title_key);
    let mut lanes = view().w_full().flex_col().gap_0p5();
    for (index, lane) in template.lanes.iter().enumerate() {
        let label = move || {
            if lane.unit.is_empty() {
                tr(lane.key)()
            } else {
                SharedString::from(format!("{} · {}", tr(lane.key)(), lane.unit))
            }
        };
        lanes = lanes.child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    view()
                        .w(px(6.))
                        .h(px(6.))
                        .rounded(px(3.))
                        .bg(move || lane_color(index)),
                )
                .child(
                    text(label)
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    }
    let mut params = view().w_full().flex_col().gap_0p5();
    for param in template.parameters {
        params = params.child(
            text(move || format!("{}: {}", tr(param.key)(), param.value))
                .w_full()
                .truncate()
                .text_size(px(10.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    button()
        .test_id(template.title_key)
        .w(relative(0.32))
        .min_w(px(168.))
        .flex_col()
        .items_start()
        .gap_1p5()
        .p_2()
        .rounded(px(6.))
        .border_1()
        .border_color(move || {
            if selected() {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || {
            if selected() {
                theme().accent
            } else {
                theme().card
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .accessibility_label(title)
        .selected(selected)
        .disabled(locked)
        .on_press(move || select_kind(kind))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(lucide_icon(icon(kind), 16., move || {
                    color(if selected() {
                        theme().primary
                    } else {
                        theme().muted_foreground
                    })
                }))
                .child(
                    text(title)
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                ),
        )
        .child(
            text(tr(template.description_key))
                .w_full()
                .whitespace_normal()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
        .child(lanes)
        .child(params)
        .child(
            view()
                .test_id(&format!("profiler.template-{}", template.id))
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(move || {
                        if selected() {
                            tr("profile_template.selected")()
                        } else {
                            tr("profile_template.choose")()
                        }
                    })
                    .text_size(px(10.5))
                    .text_color(move || {
                        if selected() {
                            theme().primary
                        } else {
                            theme().muted_foreground
                        }
                    }),
                )
                .child(
                    text(tr(if template.requires_process {
                        "profile_template.process_required"
                    } else {
                        "profile_template.no_process"
                    }))
                    .text_size(px(10.5))
                    .text_color(|| theme().muted_foreground),
                ),
        )
        .into_element()
}

pub(super) fn panel() -> impl IntoElement {
    let cards: Vec<AnyElement> = PROFILE_SCENARIO_TEMPLATES.iter().map(card).collect();
    view()
        .test_id("profiler.gallery")
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_2()
        .child(
            text(tr("profile_template.title"))
                .w_full()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            text(tr("profile_template.description"))
                .w_full()
                .whitespace_normal()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            view()
                .test_id("profiler.template-grid")
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .children(cards),
        )
}
