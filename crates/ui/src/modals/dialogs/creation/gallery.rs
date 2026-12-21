use super::*;
use crate::theme::role;

pub(super) fn preview(
    kind: ProjectTemplateKind,
    large: bool,
    cross: bool,
    greeting: String,
) -> impl IntoElement {
    let width = if large { 212. } else { 104. };
    let mut sheet = view()
        .w(px(width))
        .h(px(118.))
        .style_when(move || large, |s| s.h_full().flex_1().min_h(px(0.)))
        .flex_col()
        .overflow_hidden()
        .style_when(
            move || large,
            |s| s.border_1().border_color(|| role("preview-frame")),
        )
        .bg(|| role("preview-surface"));
    if !large {
        sheet = sheet.child(
            view()
                .w_full()
                .h(px(20.))
                .px_2()
                .justify_center()
                .bg(|| role("preview-button"))
                .child(view().w(px(30.)).h(px(3.)).bg(|| role("preview-on-button"))),
        );
    }
    sheet
        .child(
            view()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .child(
                    when(
                        move || large,
                        move || {
                            text(greeting.clone())
                                .text_center()
                                .text_size(px(21.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(|| role("preview-content"))
                        },
                    )
                    .otherwise(move || {
                        text(match kind {
                            _ if cross => "",
                            ProjectTemplateKind::NativeCpp => "C++",
                            ProjectTemplateKind::RustNative => "Rust",
                            ProjectTemplateKind::CangjieInterop => "CJ",
                            ProjectTemplateKind::WebAbility => "Web",
                            _ => "",
                        })
                        .text_size(px(21.))
                        .text_color(|| role("preview-muted"))
                    }),
                ),
        )
        .child(
            view()
                .w_full()
                .px_1()
                .pb_1()
                .flex_row()
                .justify_end()
                .child(when(
                    move || !large,
                    move || {
                        view()
                            .w(px(32.))
                            .h(px(32.))
                            .rounded_full()
                            .bg(|| role("preview-button"))
                            .items_center()
                            .justify_center()
                            .child(lucide_icon(
                                if cross {
                                    Lucide::Copy
                                } else {
                                    crate::icons::project_icon(Some(kind)).glyph
                                },
                                19.,
                                || color(role("preview-on-button")),
                            ))
                    },
                )),
        )
}

fn card(meta: ProjectTemplateMeta) -> impl IntoElement {
    let item = meta.clone();
    let key = (meta.source.clone(), meta.id.clone());
    let selected = move || draft().with(|s| s.selected.source == key.0 && s.selected.id == key.1);
    let active = computed(selected);
    let cross = cross::is_cross(&meta);
    let card = button();
    let card = if cross { card.test_id(&meta.id) } else { card };
    card.selected(move || active.get())
        .on_press(move || draft().update(|s| s.select(item.clone())))
        .w(relative(0.32))
        .min_w(px(140.))
        .flex_shrink_0()
        .flex_col()
        .items_center()
        .gap_1p5()
        .py_1()
        .rounded(|| theme().radius)
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            view()
                .p_1p5()
                .rounded(px(5.))
                .border_1()
                .border_color(|| role("preview-frame"))
                .style_when(
                    move || active.get(),
                    |s| {
                        s.border_color(|| role("preview-focus"))
                            .outline(px(1.))
                            .outline_color(|| role("preview-focus"))
                    },
                )
                .child(preview(meta.template, false, cross, String::new())),
        )
        .child(
            text(meta.name)
                .max_w(relative(1.))
                .truncate()
                .text_center()
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
}

fn category(key: &'static str, atomic: bool, query: Signal<String>) -> impl IntoElement {
    let selected = move || draft().with(|s| s.selected.atomic() == atomic);
    button()
        .selected(selected)
        .w_full()
        .h(px(36.))
        .px_2p5()
        .flex_row()
        .items_center()
        .justify_start()
        .rounded(px(4.))
        .on_press(move || {
            query.set(String::new());
            if !selected() {
                draft().update(|s| {
                    s.select(builtin(if atomic {
                        ProjectTemplateKind::AtomicService
                    } else {
                        ProjectTemplateKind::EmptyAbility
                    }))
                });
            }
        })
        .bg(move || {
            if selected() {
                theme().primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| {
            s.bg(move || {
                if selected() {
                    theme().primary
                } else {
                    theme().accent
                }
            })
        })
        .child(text(tr(key)).text_size(px(14.)).text_color(move || {
            if selected() {
                theme().primary_foreground
            } else {
                theme().foreground
            }
        }))
}

fn market(query: Signal<String>) -> impl IntoElement {
    let source = signal(String::new());
    let loading = signal(false);
    let message = signal(String::new());
    let failed = signal(false);
    let task = open_deveco_core::TaskContext::default();
    let stop = task.clone();
    cleanup(move || stop.cancel());
    let load = move || {
        let path = source.get_untracked();
        if loading.get_untracked() || path.trim().is_empty() {
            return;
        }
        loading.set(true);
        failed.set(false);
        message.set(String::new());
        let project = app_services().project;
        let active = task.clone();
        let worker = task.clone();
        spawn(async move {
            let results =
                blocking(move || project.project_templates_with_progress(&path, &worker)).await;
            if active.cancelled() {
                return;
            }
            match results {
                Ok(Ok(items)) if !items.is_empty() => {
                    query.set(String::new());
                    draft().update(|s| {
                        s.select(items[0].clone());
                        s.additional = items;
                    });
                    message.set(nsh_core::t!("wizard.loaded"));
                }
                _ => {
                    failed.set(true);
                    message.set(nsh_core::t!("wizard.catalog_error"))
                }
            }
            loading.set(false);
        });
    };
    let submit = load.clone();
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .w_full()
                .child(
                    styled_modal_input(
                        move || source.get(),
                        move |v| source.set(v.to_owned()),
                        move |_| submit(),
                        "wizard.source",
                    )
                    .disabled(move || loading.get())
                    .flex_1(),
                )
                .child(
                    secondary_button(tr("wizard.load"), load)
                        .disabled(move || loading.get() || source.with(|v| v.trim().is_empty())),
                ),
        )
        .child(
            text(move || message.get())
                .text_size(px(12.))
                .text_color(move || {
                    if failed.get() {
                        theme().destructive
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

pub(super) fn gallery(
    query: Signal<String>,
    matches: Memo<Vec<ProjectTemplateMeta>>,
) -> impl IntoElement {
    let show_market = signal(false);
    let categories = view()
        .w(relative(0.265))
        .min_w(px(145.))
        .pr_3()
        .h_full()
        .flex_col()
        .border_r_1()
        .border_color(|| theme().border)
        .child(category("modals.application", false, query))
        .child(category("modals.atomic", true, query))
        .child(view().flex_1())
        .child(
            text(move || {
                if draft().with(|s| s.selected.atomic()) {
                    tr("wizard.service_hint")()
                } else {
                    tr("wizard.app_hint")()
                }
            })
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        );
    let header = view()
        .w_full()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            button()
                .h(px(28.))
                .px_2()
                .rounded(px(4.))
                .flex_row()
                .items_center()
                .gap_2()
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(lucide_icon(Lucide::Store, 16., || {
                    color(crate::theme::link())
                }))
                .on_press(move || show_market.update(|v| *v = !*v))
                .child(
                    text(tr("wizard.market"))
                        .text_color(crate::theme::link)
                        .text_size(px(13.)),
                ),
        )
        .child(
            crate::controls::field_frame()
                .w(px(210.))
                .child(lucide_icon(Lucide::Search, 15., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    crate::controls::inline_input()
                        .test_id("wizard-search")
                        .flex_1()
                        .value(move || query.get())
                        .placeholder(tr_string("modals.template_search"))
                        .on_change(move |v: &str| {
                            query.set(v.to_owned());
                            let filtered = matches.get();
                            if let Some(first) = filtered.first()
                                && !draft().with_untracked(|s| filtered.contains(&s.selected))
                            {
                                draft().update(|s| s.select(first.clone()));
                            }
                        }),
                )
                .child(when(
                    move || query.with(|q| !q.is_empty()),
                    move || {
                        icon_button(
                            Lucide::X,
                            tr("wizard.clear"),
                            || false,
                            move || query.set(String::new()),
                        )
                    },
                )),
        );
    let cards = scroll().flex_1().min_h(px(0.)).w_full().child(
        view()
            .w_full()
            .pb_2()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap_2()
            .child(each(
                move || matches.get(),
                |item| (item.source.clone(), item.id.clone(), item.name.clone()),
                |item, _| card(item.get_untracked()),
            ))
            .child(when(
                move || matches.with(Vec::is_empty),
                || {
                    text(tr("settings.no_results"))
                        .p_3()
                        .text_color(|| theme().muted_foreground)
                },
            )),
    );
    let detail = move || {
        view()
            .w_full()
            .flex_col()
            .gap_1()
            .pt_2()
            .border_t_1()
            .border_color(|| theme().border)
            .child(
                text(move || draft().with(|s| s.selected.name.clone()))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(
                text(move || draft().with(|s| s.selected.description.clone()))
                    .text_size(px(13.))
                    .max_h(px(42.))
                    .overflow_hidden(),
            )
            .child(
                text(move || {
                    draft().with(|s| {
                        s.selected
                            .devices
                            .iter()
                            .map(|d| settings::device_label(*d))
                            .collect::<Vec<_>>()
                            .join("  ·  ")
                    })
                })
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
            )
    };
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_row()
        .gap_5()
        .child(categories)
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .flex_col()
                .gap_2()
                .child(header)
                .child(when(move || show_market.get(), move || market(query)))
                .child(cards)
                .child(when(move || !matches.with(Vec::is_empty), detail)),
        )
}
