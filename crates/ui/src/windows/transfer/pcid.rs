use super::*;
use crate::controls::icon_button;

fn update_selection(update: impl FnOnce(&mut Vec<String>)) {
    if busy() {
        return;
    }
    change(|d| update(&mut d.modules));
    if draft().with_untracked(|d| !d.paths.is_empty()) {
        review();
    }
}

fn selector() -> impl IntoElement {
    let names = draft().with_untracked(|d| {
        d.context
            .iter()
            .flat_map(|p| p.modules.iter().map(|m| m.name.clone()))
            .collect::<Vec<_>>()
    });
    let count = names.len();
    let all = names.clone();
    let checked = move || draft().with(|d| count > 0 && d.modules.len() == count);
    let expanded = signal(true);
    let empty = || draft().with(|d| d.modules.is_empty());
    let menu = popup_menu()
        .trigger(
            select_trigger()
                .w_full()
                .border(px(0.))
                .px_0()
                .h(px(26.))
                .disabled(move || busy() || count == 0)
                .test_id("transfer-pcid-modules")
                .child(
                    text(move || {
                        if empty() {
                            tr("transfer.pick_modules")()
                        } else {
                            SharedString::default()
                        }
                    })
                    .flex_1()
                    .truncate()
                    .text_color(|| theme().muted_foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 14., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .px_1()
                .py_1()
                .child(
                    button()
                        .test_id("transfer-pcid-expand")
                        .accessibility_label(move || {
                            if expanded.get() {
                                tr("hvigor.collapse")()
                            } else {
                                tr("hvigor.expand")()
                            }
                        })
                        .on_press(move || expanded.update(|v| *v = !*v))
                        .w(px(20.))
                        .h(px(22.))
                        .cursor_pointer()
                        .items_center()
                        .justify_center()
                        .child(dynamic(move || {
                            vec![
                                lucide_icon(
                                    if expanded.get() {
                                        Lucide::ChevronDown
                                    } else {
                                        Lucide::ChevronRight
                                    },
                                    14.,
                                    || color(theme().muted_foreground),
                                )
                                .into_element(),
                            ]
                        })),
                )
                .child(option(tr("transfer.all"), checked, move |on| {
                    update_selection(|set| {
                        if on {
                            set.clone_from(&all)
                        } else {
                            set.clear()
                        }
                    })
                })),
        )
        .child(when(
            move || expanded.get(),
            move || {
                scroll().max_h(px(240.)).child(
                    view().flex_col().pl_6().pr_2().py_1().gap_2().children(
                        names.iter().cloned().map(|name| {
                            let caption = name.clone();
                            let value = name.clone();
                            option(
                                move || caption.clone().into(),
                                move || draft().with(|d| d.modules.contains(&value)),
                                move |on| {
                                    update_selection(|set| {
                                        set.retain(|s| s != &name);
                                        if on {
                                            set.push(name.clone());
                                        }
                                    })
                                },
                            )
                            .into_element()
                        }),
                    ),
                )
            },
        ));
    // Keep the chip and opener as siblings. A click on the clear button
    // must never bubble into the popup trigger.
    field_frame()
        .w_full()
        .child(when(
            move || !empty(),
            move || {
                view()
                    .flex_row()
                    .items_center()
                    .max_w(relative(0.78))
                    .min_w(px(0.))
                    .rounded(px(4.))
                    .pl_1()
                    .bg(|| theme().accent)
                    .child(
                        text(move || {
                            draft().with(|d| {
                                if count == d.modules.len() {
                                    tr_string("transfer.all")()
                                } else {
                                    d.modules.join(", ")
                                }
                            })
                        })
                        .truncate()
                        .min_w(px(0.)),
                    )
                    .child(
                        icon_button(
                            Lucide::X,
                            tr("transfer.clear"),
                            || false,
                            || update_selection(Vec::clear),
                        )
                        .w(px(20.))
                        .h(px(22.))
                        .flex_shrink_0()
                        .test_id("transfer-pcid-clear")
                        .disabled(busy),
                    )
            },
        ))
        .child(view().flex_1().min_w(px(0.)).child(menu))
}

fn upload() -> impl IntoElement {
    secondary_button(tr("transfer.upload"), || pick(false))
        .test_id("transfer-pcid-upload")
        .disabled(busy)
}

fn list() -> impl IntoElement {
    dynamic(|| {
        draft().with(|d| {
            if d.paths.is_empty() {
                return view()
                    .flex_1()
                    .flex_col()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .px_2()
                    .child(
                        text(tr("transfer.empty"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(upload())
                    .into_element();
            }
            view()
                .flex_col()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(
                    scroll().flex_1().w_full().min_h(px(0.)).child(
                        view()
                            .flex_col()
                            .w_full()
                            .children(d.paths.iter().enumerate().map(|(i, p)| {
                                let selected = move || draft().with(|d| d.selected == i);
                                let path = p.clone();
                                view()
                                    .flex_row()
                                    .items_center()
                                    .h(px(32.))
                                    .px_2()
                                    .w_full()
                                    .rounded(px(4.))
                                    .hover(move |s| s.bg(move || item_background(selected(), true)))
                                    .style_when(selected, |s| s.bg(|| theme().accent))
                                    .child(
                                        button()
                                            .disabled(busy)
                                            .flex_row()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .focus_visible(|s| {
                                                s.outline(px(2.)).outline_color(|| theme().ring)
                                            })
                                            .on_press(move || draft().update(|d| d.selected = i))
                                            .child(
                                                text(
                                                    p.file_name()
                                                        .unwrap_or_default()
                                                        .to_string_lossy()
                                                        .to_string(),
                                                )
                                                .truncate()
                                                .flex_1(),
                                            ),
                                    )
                                    .child(
                                        icon_button(
                                            Lucide::X,
                                            tr("transfer.remove"),
                                            || false,
                                            move || {
                                                change(|d| d.paths.retain(|p| p != &path));
                                                if draft().with_untracked(|d| !d.paths.is_empty()) {
                                                    review();
                                                }
                                            },
                                        )
                                        .test_id(&format!("transfer-pcid-remove-{i}"))
                                        .disabled(busy),
                                    )
                                    .into_element()
                            })),
                    ),
                )
                .child(view().flex_row().p_2().child(upload()))
                .into_element()
        })
    })
}

fn grid_heading(key: &'static str) -> View {
    view()
        .w_full()
        .h(px(34.))
        .px_3()
        .flex_row()
        .items_center()
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
        .child(text(tr(key)).font_weight(FontWeight::MEDIUM))
}
pub(super) fn content() -> View {
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .gap_2()
        .child(title("transfer.modules"))
        .child(selector())
        .child(view().mt_3().child(title("transfer.info")))
        .child(
            view()
                .flex_row()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .border_1()
                .border_color(|| theme().border)
                .child(
                    view()
                        .flex_col()
                        .h_full()
                        .w(relative(0.42))
                        .border_r_1()
                        .border_color(|| theme().border)
                        .child(grid_heading("transfer.ids"))
                        .child(list()),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .flex_col()
                        .child(grid_heading("transfer.caps"))
                        .child(scroll().flex_1().min_h(px(0.)).w_full().child(dynamic(|| {
                            draft().with(|d| {
                                let caps = d
                                    .review
                                    .as_ref()
                                    .and_then(|r| r.capabilities.get(d.selected));
                                view().flex_col().gap_2().p_3().w_full().children(
                                    caps.into_iter()
                                        .flat_map(|(_, v)| v.iter())
                                        .map(|c| text(c.clone()).text_size(px(13.)).into_element()),
                                )
                            })
                        }))),
                ),
        )
}
