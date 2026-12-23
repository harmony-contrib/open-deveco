//! Cursor-anchored editor operations and workspace symbol search.
use crate::controls::{
    modal_layer, modal_shell, popup_key, popup_selection, popup_tabs, primary_button,
    secondary_button, selected_input, text_field,
};
use crate::i18n::{tr, tr_string};
use crate::{plugins::EditorTarget, store};
use nsh_base::{
    editor::{EditorPosition, EditorRange},
    theme,
};
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use std::time::Duration;

fn editor_popup(placement: Placement, rename: bool, close: fn()) -> Overlay {
    let anchor = move || {
        let (_, api) = EditorTarget::active().api()?;
        if rename && let Some((line, col)) = store::rename_start() {
            let pos = EditorPosition::new(line, col);
            if let Some(bounds) = api.range_bounds(EditorRange::new(pos, pos)).first() {
                return Some(bounds.page_bounds);
            }
        }
        api.caret_bounds().map(|b| b.page_bounds)
    };
    let bounds = signal(anchor().unwrap_or_default());
    // Bounds are sampled only while the popup lives. Scrolling a pane or
    // dragging a splitter changes the page coordinates without a selection event.
    let _track = set_interval(Duration::from_millis(40), move || {
        if let Some(next) = anchor()
            && bounds.get_untracked() != next
        {
            bounds.set(next)
        }
    });
    overlay()
        .anchor_bounds(move || bounds.get())
        .align(Align::Start)
        .placement(placement)
        .margin(px(5.))
        .offset(px(if rename {
            -bounds.get_untracked().size.height.0 - 3.
        } else {
            4.
        }))
        .on_press_outside(move |_: &Point<Points>| close())
        .on_cancel(move || {
            close();
            EditorTarget::active().focus_source()
        })
}

pub fn symbol_field() -> impl IntoElement {
    let name = store::rename_symbol_old_name();
    let end = name.encode_utf16().count() as u32;
    let (field, input) = selected_input(name, end);
    let plugin = store::plugin_rename_request();
    let ok = element_ref();
    popup_tabs(vec![field, ok]);
    editor_popup(Placement::Bottom, true, store::cancel_rename_symbol).child(
        view()
            .w(px(if plugin { 376. } else { 292. }))
            .p(px(2.))
            .flex_col()
            .gap_1()
            .rounded(px(5.))
            .bg(|| theme().popover)
            .shadow_md()
            .child(
                input
                    .test_id("symbol-edit")
                    .w_full()
                    .h(px(25.))
                    .placeholder(tr_string("modals.rename_symbol_placeholder"))
                    .on_change(|s: &str| store::set_rename_symbol_new_name(s.to_owned()))
                    .on_submit(|_: &str| store::preview_rename_symbol()),
            )
            .child(when(
                move || !plugin,
                move || {
                    view()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            crate::controls::option_checkbox(
                                "refactor.search_comments",
                                store::rename_search_comments,
                                store::set_rename_search_comments,
                            )
                            .test_id("rename.search_comments"),
                        )
                        .child(
                            crate::controls::option_checkbox(
                                "refactor.search_text",
                                store::rename_search_text,
                                store::set_rename_search_text,
                            )
                            .test_id("rename.search_text"),
                        )
                },
            ))
            .child(when(
                || store::rename_symbol_error().is_some(),
                || {
                    text(|| store::rename_symbol_error().unwrap_or_default())
                        .text_color(|| theme().destructive)
                        .text_size(px(12.))
                },
            ))
            .child(
                primary_button(tr("refactor.preview"), store::preview_rename_symbol)
                    .element_ref(&ok)
                    .test_id("rename.preview"),
            ),
    )
}

fn group(kind: &str) -> &'static str {
    match kind.split('.').next() {
        Some("quickfix") => "inline.fixes",
        Some("refactor") => "inline.refactors",
        _ => "modals.code_actions_title",
    }
}
pub fn actions_popup() -> impl IntoElement {
    let mut actions = store::code_actions()
        .into_iter()
        .enumerate()
        .map(|(i, a)| {
            (
                group(a.kind.as_deref().unwrap_or_default()),
                !a.is_preferred,
                i,
                a.title,
            )
        })
        .collect::<Vec<_>>();
    actions.sort_by_key(|a| (a.0, a.1));
    let len = actions.len();
    let selected = popup_selection(move || len);
    let indices = stored(actions.iter().map(|a| a.2).collect::<Vec<_>>());
    let preview = signal(false);
    popup_key("f1", move || preview.update(|open| *open = !*open));
    popup_key("enter", move || {
        if let Some(i) = indices.with(|v| v.get(selected.get_untracked()).copied()) {
            apply(i)
        }
    });
    let focus = element_ref();
    popup_tabs(vec![focus]);
    if let Some((_, api)) = EditorTarget::active().api() {
        api.blur();
    }
    nsh_core::element::after_render(move || focus.focus());
    let mut list = view()
        .test_id("editor-actions")
        .element_ref(&focus)
        .focusable(true)
        .w_full()
        .flex_col()
        .p_1();
    let mut prev = None;
    for (index, (section, _, original, title)) in actions.into_iter().enumerate() {
        if prev != Some(section) {
            prev = Some(section);
            list = list.child(
                text(tr(section))
                    .px_2()
                    .py_1()
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
            );
        }
        let shortcut = if index < 9 {
            let key = (index + 1).to_string();
            popup_key(&key, move || apply(original));
            key
        } else {
            String::new()
        };
        let row = element_ref();
        effect(move || {
            if selected.get() == index {
                row.reveal(Default::default())
            }
        });
        list = list.child(
            crate::controls::button()
                .element_ref(&row)
                .w_full()
                .h(px(27.))
                .px_2()
                .gap_2()
                .rounded(px(4.))
                .flex_row()
                .items_center()
                .justify_start()
                .style_when(move || selected.get() == index, |s| s.bg(|| theme().accent))
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || apply(original))
                .child(
                    text(shortcut)
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(text(title).truncate().text_size(px(13.))),
        );
    }
    editor_popup(Placement::Bottom, false, store::close_code_actions).child(
        view()
            .w(px(346.))
            .flex_col()
            .bg(|| theme().popover)
            .rounded_md()
            .border_1()
            .border_color(|| theme().border)
            .shadow_md()
            .child(scroll().w_full().max_h(px(268.)).child(list))
            .child(when(
                move || preview.get(),
                move || {
                    scroll().max_h(px(148.)).w_full().child(dynamic(move || {
                        let idx = indices.with(|v| v.get(selected.get()).copied());
                        let snippet = idx.map(store::action_preview).unwrap_or_default();
                        text(snippet)
                            .test_id("editor-action-preview")
                            .text_size(px(12.))
                            .p_2()
                    }))
                },
            ))
            .child(
                crate::controls::button()
                    .h(px(25.))
                    .justify_start()
                    .px_2()
                    .border_t_1()
                    .border_color(|| theme().border)
                    .on_press(move || preview.update(|open| *open = !*open))
                    .child(
                        text(tr("inline.toggle_preview"))
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    ),
            ),
    )
}
fn apply(i: usize) {
    store::apply_code_action(i);
    crate::projects::after_render(|| EditorTarget::active().focus_source());
}

pub(crate) fn signature() -> impl IntoElement {
    editor_popup(Placement::Top, false, store::hide_signature).child(
        view()
            .max_w(px(498.))
            .bg(|| theme().popover)
            .rounded_md()
            .shadow_md()
            .p_2()
            .gap_1()
            .flex_col()
            .child(dynamic(|| {
                let Some(help) = store::signature_help() else {
                    return view().into_element();
                };
                let i =
                    (help.active_signature as usize).min(help.signatures.len().saturating_sub(1));
                let Some(sig) = help.signatures.get(i) else {
                    return view().into_element();
                };
                let mut row = view().flex_row().items_center().gap_2();
                if help.signatures.len() > 1 {
                    for (key, next) in [("up", false), ("down", true)] {
                        popup_key(key, move || store::step_signature(next))
                    }
                    row = row.child(
                        text(format!("↕ {}/{}", i + 1, help.signatures.len()))
                            .text_color(|| theme().ring)
                            .text_size(px(12.)),
                    );
                }
                row = row.child(
                    text(sig.label.clone())
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM),
                );
                let mut card = view().flex_col().gap_1().child(row);
                let parameter = sig.parameters.get(help.active_parameter as usize);
                if let Some(p) = parameter {
                    card = card.child(
                        text(p.label.clone())
                            .text_color(|| theme().ring)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(12.5)),
                    );
                }
                if let Some(doc) = parameter
                    .and_then(|p| p.documentation.as_ref())
                    .or(sig.documentation.as_ref())
                {
                    card = card.child(
                        text(doc.clone())
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    );
                }
                card.into_element()
            })),
    )
}

pub fn workspace_symbol_modal() -> impl IntoElement {
    super::dismiss_on_escape(store::close_workspace_symbol_modal);
    modal_layer(
        tr("modals.workspace_symbol_title"),
        140,
        modal_shell(680.0)
            .child(
                text(tr("modals.workspace_symbol_title"))
                    .text_size(px(14.0))
                    .line_height(LineHeight::Normal)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().popover_foreground),
            )
            .child(
                text_field()
                    .auto_focus(true)
                    .on_submit(|_: &str| store::jump_to_workspace_symbol(0))
                    .w_full()
                    .h(px(32.0))
                    .value(store::workspace_symbol_query)
                    .on_change(move |val: &str| store::set_workspace_symbol_query(val.to_owned()))
                    .placeholder(tr_string("modals.workspace_symbol_placeholder")),
            )
            .child(when(
                move || store::workspace_symbol_results().is_empty(),
                || {
                    text(tr("modals.workspace_symbol_empty"))
                        .text_size(px(12.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground)
                },
            ))
            .child(scroll().max_h(px(354.0)).w_full().child(
                view().w_full().flex_col().gap_0p5().child(each(
                    move || {
                        store::workspace_symbol_results()
                            .into_iter()
                            .enumerate()
                            .collect::<Vec<_>>()
                    },
                    |(idx, symbol)| {
                        (
                            *idx,
                            symbol.file.clone(),
                            symbol.range.start.line,
                            symbol.range.start.column,
                            symbol.name.clone(),
                            symbol.kind,
                        )
                    },
                    |item, _| {
                        let (idx, symbol) = item.get_untracked();
                        let file_name = symbol
                            .file
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("file")
                            .to_owned();
                        let location = format!("{}:{}", file_name, symbol.range.start.line + 1);
                        crate::controls::button()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .w_full()
                            .justify_start()
                            .px_2()
                            .py_1p5()
                            .rounded(px(3.0))
                            .hover(|s| s.bg(move || theme().accent))
                            .on_press(move || store::jump_to_workspace_symbol(idx))
                            .child(crate::controls::semantic_icon(
                                crate::icons::symbol_icon(symbol.kind),
                                15.,
                            ))
                            .child(
                                text(symbol.name)
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_left()
                                    .truncate()
                                    .text_size(px(12.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(location)
                                    .max_w(relative(0.5))
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            )
                    },
                )),
            ))
            .child(view().flex_row().justify_end().child(secondary_button(
                tr("modals.cancel"),
                store::close_workspace_symbol_modal,
            ))),
    )
}
