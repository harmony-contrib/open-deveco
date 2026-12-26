//! Add Context uses the same attachment sources as @file and @docs.
use super::*;
use crate::controls::{item_background, item_color, popup, popup_key, popup_selection};
use ai::mentions::{self as model, Source};

const ITEMS: [(Lucide, &str, Option<Context>); 5] = [
    (Lucide::Folder, "ai.context_files", None),
    (Lucide::BookOpen, "ai.context_docs", None),
    (Lucide::FileCode, "ai.file", Some(Context::File)),
    (Lucide::Code, "ai.selection", Some(Context::Selection)),
    (Lucide::X, "ai.remove", Some(Context::None)),
];

pub(super) fn menu(open: Signal<bool>, input: ElementRef) -> impl IntoElement {
    let trigger = element_ref();
    let title = || chat().with(|s| tr(context_key(s.context))());
    let active_scope = || chat().with(|s| s.context != Context::None);
    let hint = || {
        chat().with(|s| {
            let base = tr(context_key(s.context))();
            if s.context == Context::None {
                return base;
            }
            let file = ai::active_file_name();
            match file {
                Some(name) if !name.is_empty() => format!("{base}: {name}").into(),
                _ => base,
            }
        })
    };
    popup(Placement::Top)
        .align(Align::Start)
        .open(move || Some(open.get()))
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(show, _) = event {
                open.set(*show);
                if *show {
                    trigger.focus();
                }
            }
        })
        .trigger(
            row()
                .test_id("assistant-context")
                .element_ref(&trigger)
                .accessible(true)
                .label(title)
                .tooltip(crate::controls::hint_tooltip(hint))
                .focusable(true)
                .cursor_pointer()
                .h(px(24.))
                .px_1p5()
                .gap_1()
                .rounded(px(4.))
                .border_1()
                .border_color(move || {
                    if active_scope() {
                        theme().ring.opacity(0.45)
                    } else {
                        theme().border.opacity(0.0)
                    }
                })
                .bg(move || {
                    if active_scope() {
                        theme().secondary
                    } else {
                        theme().muted
                    }
                })
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(lucide_icon(Lucide::AtSign, 13., || {
                    color(theme().foreground)
                }))
                .child(label(title))
                .child(lucide_icon(Lucide::ChevronDown, 11., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(when(
            move || open.get(),
            move || choices(open, trigger, input),
        ))
}

fn choices(open: Signal<bool>, trigger: ElementRef, input: ElementRef) -> View {
    let selected = signal(0usize);
    let submenu = signal(None::<bool>);
    let select = move |i: usize| {
        selected.set(i);
        if let Some(context) = ITEMS[i].2 {
            chat().update(|s| {
                s.context = context;
                s.error.clear();
                if context == Context::None {
                    s.diagnostic = None;
                }
            });
            open.set(false);
            input.focus();
        } else {
            submenu.set(Some(i == 1));
        }
    };
    popup_key("escape", move || {
        open.set(false);
        trigger.focus();
    });
    effect(move || {
        if submenu.get().is_none() {
            for (key, offset) in [("up", ITEMS.len() - 1), ("down", 1)] {
                popup_key(key, move || {
                    selected.update(|i| *i = (*i + offset) % ITEMS.len())
                });
            }
            popup_key("right", move || {
                let i = selected.get_untracked();
                if ITEMS[i].2.is_none() {
                    select(i);
                }
            });
            popup_key("enter", move || select(selected.get_untracked()));
        }
    });
    let mut categories = view()
        .flex_col()
        .w(px(168.))
        .flex_shrink_0()
        .p_1()
        .gap_0p5();
    for (i, (icon, key, context)) in ITEMS.into_iter().enumerate() {
        if i == 2 {
            categories = categories.child(view().w_full().h(px(1.)).bg(|| theme().border));
        }
        let active = move || selected.get() == i;
        categories = categories.child(
            button()
                .test_id(key)
                .accessibility_label(tr(key))
                .focusable(false)
                .on_press(move || select(i))
                .selected(active)
                .h(px(26.))
                .w_full()
                .px_1p5()
                .flex_row()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .rounded(px(4.))
                .bg(move || item_background(active(), false))
                .hover(|s| s.bg(move || item_background(active(), true)))
                .child(lucide_icon(icon, 13., move || color(item_color(active()))))
                .child(
                    text(tr(key))
                        .text_size(px(12.))
                        .min_w(px(0.))
                        .flex_1()
                        .truncate()
                        .text_color(move || {
                            if active() {
                                theme().sidebar_primary_foreground
                            } else {
                                theme().foreground
                            }
                        }),
                )
                .child(when(
                    move || context.is_none(),
                    move || {
                        lucide_icon(Lucide::ChevronRight, 12., move || {
                            color(item_color(active()))
                        })
                    },
                )),
        );
    }
    view()
        .test_id("assistant-context-menu")
        .flex_row()
        .items_start()
        .max_w(relative(1.))
        .child(categories)
        .child(dynamic(move || {
            submenu
                .get()
                .map(|docs| results(docs, open, submenu, trigger, input))
        }))
}

fn results(
    docs: bool,
    open: Signal<bool>,
    submenu: Signal<Option<bool>>,
    trigger: ElementRef,
    input: ElementRef,
) -> View {
    let query = signal(String::new());
    let items = computed(move || model::context_items(docs, &query.get()));
    let selected = popup_selection(move || items.with(Vec::len));
    let choose = move |i: usize| {
        if let Some(item) = items.with(|v| v.get(i).cloned()) {
            chat().update(|s| model::attach(s, item));
            open.set(false);
            input.focus();
        }
    };
    effect(move || {
        if query.with(String::is_empty) {
            popup_key("left", move || {
                submenu.set(None);
                trigger.focus();
            });
        }
    });
    view()
        .w(px(282.))
        .min_w(px(0.))
        .flex_col()
        .border_l_1()
        .border_color(|| theme().border)
        .p_1()
        .gap_1()
        .child(
            text_field()
                .test_id("assistant-context-search")
                .auto_focus(true)
                .w_full()
                .label(tr("ai.context_search"))
                .placeholder(tr_string("ai.context_search"))
                .value(move || query.get())
                .on_change(move |v: &str| {
                    selected.set(0);
                    query.set(v.to_owned());
                })
                .submit_behavior(SubmitBehavior::Submit)
                .on_submit(move |_: &str| choose(selected.get_untracked())),
        )
        .child(when(
            move || items.with(Vec::is_empty),
            move || {
                muted(tr(if docs {
                    "agent.api_query"
                } else {
                    "agent.no_matches"
                }))
            },
        ))
        .child(scroll().w_full().max_h(px(208.)).child(col().child(each(
            move || items.get(),
            |item| item.title.clone(),
            move |item, rank| {
                let item = item.get_untracked();
                let (name, path) = match &item.source {
                    Source::File(path) => path
                        .rsplit_once('/')
                        .map_or((path.as_str(), ""), |(dir, file)| (file, dir)),
                    Source::Docs(key) => (key.as_str(), ""),
                    _ => (item.title.as_str(), ""),
                };
                let row = element_ref();
                let active = move || selected.get() == rank.get();
                effect(move || {
                    if active() {
                        row.reveal(Default::default());
                    }
                });
                let mut row_btn = button()
                    .element_ref(&row)
                    .test_id(&format!("assistant-context-{}", item.title))
                    .focusable(false)
                    .accessibility_label(item.title.clone())
                    .selected(active)
                    .on_press(move || choose(rank.get()))
                    .w_full()
                    .h(px(26.))
                    .flex_row()
                    .gap_1p5()
                    .items_center()
                    .px_1p5()
                    .cursor_pointer()
                    .rounded(px(4.))
                    .bg(move || item_background(active(), false))
                    .hover(|s| s.bg(move || item_background(active(), true)))
                    .child(lucide_icon(
                        if docs {
                            Lucide::BookOpen
                        } else {
                            Lucide::FileCode
                        },
                        13.,
                        move || color(item_color(active())),
                    ))
                    .child(
                        text(name.to_owned())
                            .max_w(px(210.))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(move || {
                                if active() {
                                    theme().sidebar_primary_foreground
                                } else {
                                    theme().foreground
                                }
                            }),
                    )
                    .child(
                        text(path.to_owned())
                            .min_w(px(0.))
                            .flex_1()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(move || item_color(active())),
                    );
                if let Source::File(rel) = &item.source {
                    let rel = rel.clone();
                    let unsaved_id = format!("assistant-context-unsaved-{}", item.title);
                    row_btn = row_btn.child(when(
                        move || model::live_file_state(&rel).is_some(),
                        move || {
                            view()
                                .test_id(&unsaved_id)
                                .flex_shrink_0()
                                .px_1()
                                .py_0p5()
                                .rounded(px(3.))
                                .bg(move || {
                                    if active() {
                                        theme().background.opacity(0.92)
                                    } else {
                                        crate::theme::warning().opacity(0.14)
                                    }
                                })
                                .child(
                                    text(tr("ai.unsaved_buffer_badge"))
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(crate::theme::warning),
                                )
                        },
                    ));
                }
                row_btn
            },
        ))))
}
