//! Cursor-anchored editor operations and workspace symbol search.
use crate::controls::{
    lucide_icon, modal_layer, modal_shell, popup_key, popup_selection, popup_tabs, primary_button,
    secondary_button, selected_input, spinner_icon, text_field_with_ref,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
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
    let query_field = element_ref();
    let selected = signal(0usize);
    let status = computed(store::workspace_symbol_status);
    let results_len = computed(move || store::workspace_symbol_results().len());
    let active_index = move || selected.get().min(results_len.get().saturating_sub(1));
    let jump_selected = move || {
        let len = results_len.get_untracked();
        if len > 0 {
            store::jump_to_workspace_symbol(selected.get_untracked().min(len - 1));
        }
    };
    // Clamp selection if results shrink without editing the query (e.g., background refresh).
    effect(move || {
        let max = results_len.get().saturating_sub(1);
        if selected.get_untracked() > max {
            selected.set(max);
        }
    });
    for (key, forward) in [("up", false), ("down", true)] {
        nsh_core::element::on_key_with(
            key,
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                over_focused: nsh_core::keymap::OverFocused::Always,
                repeat: true,
                ..Default::default()
            },
            move |_| {
                let len = results_len.get_untracked();
                if len == 0 {
                    return;
                }
                let current = selected.get_untracked().min(len - 1);
                let next = (current + if forward { 1 } else { len - 1 }) % len;
                selected.set(next);
            },
        );
    }
    popup_key("enter", jump_selected);
    modal_layer(
        tr("modals.workspace_symbol_title"),
        140,
        modal_shell(680.0)
            .test_id("workspace-symbol-modal")
            .child(
                text(tr("modals.workspace_symbol_title"))
                    .text_size(px(14.0))
                    .line_height(LineHeight::Normal)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().popover_foreground),
            )
            .child(
                text_field_with_ref(query_field)
                    .test_id("workspace-symbol-query")
                    .auto_focus(true)
                    .submit_behavior(SubmitBehavior::Submit)
                    .hover(|s| s.border_color(|| theme().ring.opacity(0.65)))
                    .on_submit(move |_: &str| jump_selected())
                    .w_full()
                    .h(px(32.0))
                    .value(store::workspace_symbol_query)
                    .on_change(move |val: &str| {
                        selected.set(0);
                        store::set_workspace_symbol_query(val.to_owned());
                    })
                    .placeholder(tr_string("modals.workspace_symbol_placeholder")),
            )
            .child(when(
                move || {
                    results_len.get() == 0
                        && matches!(status.get(), store::WorkspaceSymbolStatus::Loading)
                },
                || {
                    view()
                        .test_id("workspace-symbol-loading")
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .py_1()
                        .child(spinner_icon(14.0, || color(theme().ring)))
                        .child(
                            text(tr("modals.workspace_symbol_loading"))
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        )
                },
            ))
            .child(when(
                move || {
                    results_len.get() == 0
                        && matches!(status.get(), store::WorkspaceSymbolStatus::Failed(_))
                },
                move || {
                    view()
                        .test_id("workspace-symbol-error")
                        .w_full()
                        .min_w(px(0.0))
                        .px_3()
                        .py_2()
                        .rounded(px(4.0))
                        .bg(move || theme().destructive.opacity(0.08))
                        .border_1()
                        .border_color(move || theme().destructive.opacity(0.45))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(lucide_icon(
                            Lucide::CircleExclamationPoint,
                            13.5,
                            move || color(theme().destructive),
                        ))
                        .child(
                            text(move || match status.get() {
                                store::WorkspaceSymbolStatus::Failed(msg) => msg,
                                _ => SharedString::default(),
                            })
                            .flex_1()
                            .min_w(px(0.0))
                            .whitespace_normal()
                            .text_size(px(12.0))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().destructive),
                        )
                        .child(
                            secondary_button(tr("modals.workspace_symbol_retry"), move || {
                                store::retry_workspace_symbol_search();
                                query_field.focus();
                            })
                            .test_id("workspace-symbol-retry"),
                        )
                },
            ))
            .child(when(
                move || {
                    results_len.get() == 0
                        && !matches!(
                            status.get(),
                            store::WorkspaceSymbolStatus::Loading
                                | store::WorkspaceSymbolStatus::Failed(_)
                        )
                },
                || {
                    text(tr("modals.workspace_symbol_empty"))
                        .test_id("workspace-symbol-empty")
                        .text_size(px(12.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground)
                },
            ))
            .child(when(
                move || results_len.get() > 0,
                move || {
                    scroll().max_h(px(354.0)).w_full().child(
                        view().w_full().flex_col().gap_0p5().child(each(
                            move || {
                                let root = store::current_project_root();
                                let modules = store::project_modules();
                                store::workspace_symbol_results()
                                    .into_iter()
                                    .enumerate()
                                    .map(|(idx, symbol)| {
                                        let location = store::workspace_symbol_location(
                                            &symbol, &root, &modules,
                                        );
                                        (idx, symbol, location)
                                    })
                                    .collect::<Vec<_>>()
                            },
                            |(idx, symbol, location)| {
                                (
                                    *idx,
                                    symbol.file.clone(),
                                    symbol.range.start.line,
                                    symbol.range.start.column,
                                    symbol.name.clone(),
                                    symbol.kind,
                                    symbol.container.clone(),
                                    location.full.clone(),
                                )
                            },
                            move |item, _| {
                                let (idx, symbol, location) = item.get_untracked();
                                let is_selected = move || active_index() == idx;
                                let detail_color = move || {
                                    if is_selected() {
                                        theme().sidebar_primary_foreground.opacity(0.82)
                                    } else {
                                        theme().muted_foreground
                                    }
                                };
                                let row = element_ref();
                                effect(move || {
                                    if is_selected() {
                                        row.reveal(Default::default());
                                    }
                                });
                                let code_label = store::workspace_symbol_code_label(idx);
                                let display_label = code_label
                                    .as_ref()
                                    .map(|label| label.text())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| symbol.name.clone());
                                let container = symbol
                                    .container
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|c| !c.is_empty() && *c != symbol.name)
                                    .map(str::to_owned);
                                let a11y_label = match &container {
                                    Some(c) => {
                                        format!("{display_label} ({c}) — {}", location.full)
                                    }
                                    None => format!("{display_label} — {}", location.full),
                                };
                                let label_view = {
                                    let default_fg = move || {
                                        if is_selected() {
                                            theme().sidebar_primary_foreground
                                        } else {
                                            theme().popover_foreground
                                        }
                                    };
                                    let spans = code_label
                                        .as_ref()
                                        .map(|l| l.rendered_spans())
                                        .unwrap_or_default();
                                    if spans.is_empty() {
                                        view().min_w(px(0.)).flex_shrink(1.).child(
                                            text(symbol.name)
                                                .min_w(px(0.))
                                                .flex_shrink(1.)
                                                .truncate()
                                                .text_left()
                                                .text_size(px(12.5))
                                                .line_height(LineHeight::Normal)
                                                .text_color(default_fg),
                                        )
                                    } else {
                                        let mut row_text = view()
                                            .min_w(px(0.))
                                            .flex_shrink(1.)
                                            .flex_row()
                                            .items_center()
                                            .overflow_hidden();
                                        for (fragment, highlight_name) in spans {
                                            row_text = row_text.child(
                                                text(fragment)
                                                    .text_size(px(12.5))
                                                    .line_height(LineHeight::Normal)
                                                    .text_color(move || {
                                                        store::code_label_highlight_color(
                                                            highlight_name.as_deref(),
                                                            is_selected(),
                                                            default_fg(),
                                                        )
                                                    }),
                                            );
                                        }
                                        row_text
                                    }
                                };
                                let prefix = location.prefix;
                                let file_line = location.file_line;
                                let mut loc = view()
                                    .max_w(relative(0.58))
                                    .min_w(px(0.))
                                    .flex_shrink(1.)
                                    .flex_row()
                                    .items_center();
                                if !prefix.is_empty() {
                                    loc = loc.child(
                                        text(prefix)
                                            .min_w(px(0.))
                                            .flex_shrink(1.)
                                            .truncate()
                                            .text_size(px(12.))
                                            .line_height(LineHeight::Normal)
                                            .text_color(detail_color),
                                    );
                                }
                                loc = loc.child(
                                    text(file_line)
                                        .flex_shrink_0()
                                        .text_size(px(12.))
                                        .line_height(LineHeight::Normal)
                                        .text_color(detail_color),
                                );
                                view()
                                    .element_ref(&row)
                                    .test_id(&format!("workspace-symbol-item-{idx}"))
                                    .w_full()
                                    .min_w(px(0.))
                                    .child(
                                        crate::controls::button()
                                            .test_id(&format!("workspace-symbol-row-{idx}"))
                                            .selected(is_selected)
                                            .accessibility_label(SharedString::from(a11y_label))
                                            .tooltip(crate::controls::hint_tooltip(
                                                SharedString::from(location.full),
                                            ))
                                            .cursor_pointer()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .w_full()
                                            .min_w(px(0.))
                                            .justify_start()
                                            .px_2()
                                            .py_1p5()
                                            .rounded(px(3.0))
                                            .bg(move || {
                                                crate::controls::item_background(
                                                    is_selected(),
                                                    false,
                                                )
                                            })
                                            .hover(move |s| {
                                                s.bg(move || {
                                                    crate::controls::item_background(
                                                        is_selected(),
                                                        true,
                                                    )
                                                })
                                            })
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .on_press(move || store::jump_to_workspace_symbol(idx))
                                            .child(crate::controls::semantic_icon(
                                                crate::icons::symbol_icon(symbol.kind),
                                                15.,
                                            ))
                                            .child(
                                                view()
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(label_view)
                                                    .when_some(container, |v, c| {
                                                        v.child(
                                                            text(format!("({c})"))
                                                                .min_w(px(0.))
                                                                .flex_shrink(1.)
                                                                .truncate()
                                                                .text_size(px(11.5))
                                                                .line_height(LineHeight::Normal)
                                                                .text_color(detail_color),
                                                        )
                                                    }),
                                            )
                                            .child(loc),
                                    )
                            },
                        )),
                    )
                },
            ))
            .child(
                view().flex_row().justify_end().child(
                    secondary_button(tr("modals.cancel"), store::close_workspace_symbol_modal)
                        .test_id("workspace-symbol-cancel"),
                ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{LanguageOption, init_i18n};
    use crate::services::{app_services, set_app_services};
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CompletionKind, CoreResult, Diagnostic, LanguageId, LspService, ModuleInfo,
        ModuleKind, TextPosition, TextRange, WorkspaceSymbol,
    };
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct SymbolProvider {
        symbols: Vec<WorkspaceSymbol>,
        limit: Arc<AtomicUsize>,
    }

    impl LspService for SymbolProvider {
        fn name(&self) -> &'static str {
            "symbol-provider"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.to_owned())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
        fn workspace_symbols(&self, query: &str) -> CoreResult<Vec<WorkspaceSymbol>> {
            let needle = query.trim().to_ascii_lowercase();
            let limit = self.limit.load(Ordering::Relaxed);
            Ok(self
                .symbols
                .iter()
                .filter(|s| needle.is_empty() || s.name.to_ascii_lowercase().contains(&needle))
                .take(limit)
                .cloned()
                .collect())
        }
    }

    struct RestoreServices(AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    fn project_root() -> PathBuf {
        PathBuf::from("/workspace/demo")
    }

    fn file_a() -> PathBuf {
        project_root()
            .join("moduleA")
            .join("src")
            .join("main")
            .join("ets")
            .join("pages")
            .join("Index.ets")
    }

    fn file_b() -> PathBuf {
        project_root()
            .join("moduleB")
            .join("src")
            .join("main")
            .join("ets")
            .join("pages")
            .join("Index.ets")
    }

    fn install_symbol_provider() -> RestoreServices {
        let old = app_services();
        let range = TextRange {
            start: TextPosition { line: 9, column: 2 },
            end: TextPosition {
                line: 9,
                column: 10,
            },
        };
        let provider = SymbolProvider {
            symbols: vec![
                WorkspaceSymbol {
                    name: "HomePage".into(),
                    kind: CompletionKind::Struct,
                    container: Some("EntryStage".into()),
                    file: file_a(),
                    range,
                },
                WorkspaceSymbol {
                    name: "HomePage".into(),
                    kind: CompletionKind::Struct,
                    container: Some("FeatureStage".into()),
                    file: file_b(),
                    range,
                },
            ],
            limit: Arc::new(AtomicUsize::new(usize::MAX)),
        };
        set_app_services(AppServices {
            lsp: Arc::new(provider),
            ..old.clone()
        });
        RestoreServices(old)
    }

    #[component]
    fn WorkspaceSymbolHarness() -> impl IntoElement {
        untracked(|| {
            crate::theme::apply_ide_theme();
            init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            let root = project_root();
            let mut files = vec![file_a(), file_b()];
            if let Ok(symbols) = app_services().lsp.workspace_symbols("") {
                for symbol in symbols {
                    if !files.contains(&symbol.file) {
                        files.push(symbol.file);
                    }
                }
            }
            store::seed_workspace_symbol_fixture(
                root.clone(),
                vec![
                    ModuleInfo {
                        name: "moduleA".into(),
                        kind: ModuleKind::Entry,
                        root: root.join("moduleA"),
                        targets: Vec::new(),
                        abilities: Vec::new(),
                        device_types: Vec::new(),
                    },
                    ModuleInfo {
                        name: "moduleB".into(),
                        kind: ModuleKind::Feature,
                        root: root.join("moduleB"),
                        targets: Vec::new(),
                        abilities: Vec::new(),
                        device_types: Vec::new(),
                    },
                ],
                files,
            );
        });
        nsh_core::element::on_key_with(
            "f5",
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                over_focused: nsh_core::keymap::OverFocused::Always,
                ..Default::default()
            },
            move |_| store::set_workspace_symbol_query(store::workspace_symbol_query()),
        );
        view()
            .size_full()
            .flex_col()
            .child(secondary_button(
                "Open Symbols",
                store::open_workspace_symbol_modal,
            ))
            .child(text(|| {
                let path = store::active_file_path()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|| "none".into());
                format!("Active {path}")
            }))
            .child(when(
                store::show_workspace_symbol_modal,
                workspace_symbol_modal,
            ))
    }

    #[test]
    fn duplicate_symbols_on_same_line_across_modules_show_distinct_paths_and_navigate()
    -> Result<(), String> {
        let _guard = install_symbol_provider();
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<WorkspaceSymbolHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(900.), px(640.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("Open Symbols")?;
        app.press("Open Symbols")?;
        app.wait_for("id:workspace-symbol-query")?;
        app.type_text("id:workspace-symbol-query", "HomePage")?;

        app.wait_for("moduleA/src/main/ets/pages/")?;
        app.wait_for("moduleB/src/main/ets/pages/")?;
        app.wait_for("(EntryStage)")?;
        app.wait_for("(FeatureStage)")?;
        app.wait_for("text:Index.ets:10")?;

        let row_bg = |app: &Headless, selector: &str| {
            app.screen()
                .view_style(selector)
                .ok()
                .flatten()
                .and_then(|s| s.background_color)
        };
        assert!(app.screen().selected("id:workspace-symbol-row-0")?);
        assert!(!app.screen().selected("id:workspace-symbol-row-1")?);
        let selected_bg = row_bg(&app, "id:workspace-symbol-row-0");
        let idle_bg = row_bg(&app, "id:workspace-symbol-row-1");
        assert_ne!(selected_bg, idle_bg);
        app.hover("id:workspace-symbol-row-1")?;
        let hover_bg = row_bg(&app, "id:workspace-symbol-row-1");
        assert_ne!(idle_bg, hover_bg);

        let row0 = app
            .screen()
            .accessibility(Some("id:workspace-symbol-row-0"))?
            .ok_or_else(|| "missing workspace-symbol-row-0".to_string())?;
        let row0 = row0.label.filter(|s| !s.is_empty()).unwrap_or(row0.name);
        let row1 = app
            .screen()
            .accessibility(Some("id:workspace-symbol-row-1"))?
            .ok_or_else(|| "missing workspace-symbol-row-1".to_string())?;
        let row1 = row1.label.filter(|s| !s.is_empty()).unwrap_or(row1.name);
        assert_ne!(row0, row1);
        assert!(row0.contains("moduleA/src/main/ets/pages/Index.ets:10"));
        assert!(row1.contains("moduleB/src/main/ets/pages/Index.ets:10"));

        app.press("id:workspace-symbol-row-0")?;
        app.wait_for_gone("id:workspace-symbol-modal", gone)?;
        app.wait_for("Active /workspace/demo/moduleA/src/main/ets/pages/Index.ets")?;

        app.press("Open Symbols")?;
        app.wait_for("id:workspace-symbol-query")?;
        app.clear("id:workspace-symbol-query")?;
        app.type_text("id:workspace-symbol-query", "HomePage")?;
        app.wait_for("id:workspace-symbol-row-1")?;
        app.press("id:workspace-symbol-row-1")?;
        app.wait_for_gone("id:workspace-symbol-modal", gone)?;
        app.wait_for("Active /workspace/demo/moduleB/src/main/ets/pages/Index.ets")?;

        app.press("Open Symbols")?;
        app.wait_for("id:workspace-symbol-modal")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workspace-symbol-modal", gone)
    }

    fn install_many_symbol_provider(count: usize) -> (RestoreServices, Arc<AtomicUsize>) {
        let old = app_services();
        let range = TextRange {
            start: TextPosition { line: 3, column: 1 },
            end: TextPosition {
                line: 3,
                column: 10,
            },
        };
        let limit = Arc::new(AtomicUsize::new(usize::MAX));
        let symbols = (0..count)
            .map(|i| {
                let file = if i % 2 == 0 { file_a() } else { file_b() };
                let label = if i % 2 == 0 { "Alpha" } else { "Beta" };
                WorkspaceSymbol {
                    name: format!("{label}{i:02}"),
                    kind: CompletionKind::Function,
                    container: Some(format!("Group{}", i / 4)),
                    file: file.parent().unwrap().join(format!("Sym{i:02}.ets")),
                    range,
                }
            })
            .collect();
        set_app_services(AppServices {
            lsp: Arc::new(SymbolProvider {
                symbols,
                limit: limit.clone(),
            }),
            ..old.clone()
        });
        (RestoreServices(old), limit)
    }

    #[test]
    fn keyboard_navigation_scrolls_clamps_and_jumps_while_input_keeps_focus() -> Result<(), String>
    {
        let (_guard, limit) = install_many_symbol_provider(16);
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<WorkspaceSymbolHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(900.), px(640.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        // 1. Open modal with overflowing 16-row list, wrap upward onto off-screen row 15 and confirm it scrolls into view.
        app.wait_for("Open Symbols")?;
        app.press("Open Symbols")?;
        app.wait_for("id:workspace-symbol-row-15")?;
        assert!(app.screen().selected("id:workspace-symbol-row-0")?);
        assert!(!app.screen().selected("id:workspace-symbol-row-15")?);
        assert!(
            app.screen()
                .layout("id:workspace-symbol-row-15")?
                .is_some_and(|l| l.clipped)
        );

        app.press_key("up")?;
        assert!(!app.screen().selected("id:workspace-symbol-row-0")?);
        assert!(app.screen().selected("id:workspace-symbol-row-15")?);
        app.wait_until(
            "off-screen selected row scrolled into view",
            gone,
            |screen| {
                screen
                    .layout("id:workspace-symbol-row-15")
                    .ok()
                    .flatten()
                    .is_some_and(|l| !l.clipped && !l.hidden)
            },
        )?;

        // Wrap back down to row 0 (scrolls back into view), then move Down to row 1 while query input retains focus.
        app.press_key("down")?;
        assert!(app.screen().selected("id:workspace-symbol-row-0")?);
        app.wait_until("wrapped row 0 scrolled into view", gone, |screen| {
            screen
                .layout("id:workspace-symbol-row-0")
                .ok()
                .flatten()
                .is_some_and(|l| !l.clipped && !l.hidden)
        })?;
        app.press_key("down")?;
        assert!(app.screen().selected("id:workspace-symbol-row-1")?);
        app.press_keys(&["shift+b", "e", "t", "a"])?;
        app.wait_until("filtered query", gone, |screen| {
            screen.input_field_text("id:workspace-symbol-query") == Ok(Some("Beta"))
        })?;
        app.wait_for_gone("Alpha00", gone)?;
        app.wait_for("Beta01")?;
        app.wait_for("id:workspace-symbol-row-1")?;

        // 2. Select non-first item ("Beta03", index 1) via Down + Enter.
        app.press_key("down")?;
        assert!(app.screen().selected("id:workspace-symbol-row-1")?);
        app.press_key("enter")?;
        app.wait_for_gone("id:workspace-symbol-modal", gone)?;
        app.wait_for("Active /workspace/demo/moduleB/src/main/ets/pages/Sym03.ets")?;

        // 3. Narrow filtered query while a later row is selected, then shrink results in-place without input edits.
        app.press("Open Symbols")?;
        app.wait_for("id:workspace-symbol-row-5")?;
        for _ in 0..5 {
            app.press_key("down")?;
        }
        assert!(app.screen().selected("id:workspace-symbol-row-5")?);

        // Typing narrows the list and resets cleanly to row 0.
        app.press_keys(&["shift+a", "l", "p", "h", "a"])?;
        app.wait_for_gone("Beta01", gone)?;
        app.wait_for("Alpha00")?;
        app.wait_for("id:workspace-symbol-row-0")?;
        assert!(app.screen().selected("id:workspace-symbol-row-0")?);

        // Move to row 5 ("Alpha10"), then shrink results from 8 down to 2 without editing input -> clamps to row 1 ("Alpha02").
        for _ in 0..5 {
            app.press_key("down")?;
        }
        assert!(app.screen().selected("id:workspace-symbol-row-5")?);
        limit.store(2, Ordering::Relaxed);
        app.press_key("f5")?;
        app.wait_for_gone("id:workspace-symbol-row-2", gone)?;
        app.wait_for("Alpha02")?;
        app.wait_for("id:workspace-symbol-row-1")?;
        assert!(app.screen().selected("id:workspace-symbol-row-1")?);
        app.press_key("enter")?;
        app.wait_for_gone("id:workspace-symbol-modal", gone)?;
        app.wait_for("Active /workspace/demo/moduleA/src/main/ets/pages/Sym02.ets")?;

        // 4. Empty results: Up/Down/Enter do not close or lose focus; Esc closes cleanly.
        app.press("Open Symbols")?;
        app.wait_for("id:workspace-symbol-query")?;
        app.type_text("id:workspace-symbol-query", "DoesNotExist")?;
        app.wait_for("id:workspace-symbol-empty")?;
        app.press_key("down")?;
        app.press_key("up")?;
        app.press_key("enter")?;
        assert!(app.screen().matches("id:workspace-symbol-modal")?);
        app.press_key("x")?;
        app.wait_until("input kept focus on empty Enter", gone, |screen| {
            screen
                .input_field_text("id:workspace-symbol-query")
                .is_ok_and(|t| t.is_some_and(|s| s.ends_with('x')))
        })?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workspace-symbol-modal", gone)?;
        app.wait_for("Active /workspace/demo/moduleA/src/main/ets/pages/Sym02.ets")
    }

    #[derive(Clone)]
    enum DelayedReply {
        Immediate(Result<Vec<WorkspaceSymbol>, String>),
        Blocked {
            gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
            outcome: Result<Vec<WorkspaceSymbol>, String>,
        },
    }

    struct DelayedSymbolProvider {
        reply: std::sync::Mutex<DelayedReply>,
    }

    impl LspService for DelayedSymbolProvider {
        fn name(&self) -> &'static str {
            "delayed-symbol-provider"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.to_owned())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
        fn workspace_symbols(&self, _: &str) -> CoreResult<Vec<WorkspaceSymbol>> {
            let reply = self.reply.lock().unwrap().clone();
            let result = match reply {
                DelayedReply::Immediate(res) => res,
                DelayedReply::Blocked { gate, outcome } => {
                    let (lock, cvar) = &*gate;
                    let guard = lock.lock().unwrap();
                    let _ = cvar.wait_timeout_while(guard, Duration::from_secs(5), |open| !*open);
                    outcome
                }
            };
            result.map_err(open_deveco_core::CoreError::Internal)
        }
    }

    #[test]
    fn loading_empty_and_error_states_are_distinct_with_retry_and_clear_on_new_query()
    -> Result<(), String> {
        let old = app_services();
        let _restore = RestoreServices(old.clone());
        let gate1 = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let provider = Arc::new(DelayedSymbolProvider {
            reply: std::sync::Mutex::new(DelayedReply::Immediate(Ok(Vec::new()))),
        });
        set_app_services(AppServices {
            lsp: provider.clone(),
            ..old
        });

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<WorkspaceSymbolHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(900.), px(640.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        // 1. Slow open stays in Loading (must not show Empty or Error prematurely).
        app.wait_for("Open Symbols")?;
        *provider.reply.lock().unwrap() = DelayedReply::Blocked {
            gate: gate1.clone(),
            outcome: Ok(Vec::new()),
        };
        app.press("Open Symbols")?;
        app.wait_for("id:workspace-symbol-loading")?;
        app.wait_for("Searching workspace symbols…")?;
        assert!(!app.screen().matches("id:workspace-symbol-empty")?);
        assert!(!app.screen().matches("id:workspace-symbol-error")?);

        // Release -> Empty success result renders Empty only.
        *gate1.0.lock().unwrap() = true;
        gate1.1.notify_all();
        app.wait_for("id:workspace-symbol-empty")?;
        app.wait_for("No matching workspace symbols")?;
        assert!(!app.screen().matches("id:workspace-symbol-loading")?);
        assert!(!app.screen().matches("id:workspace-symbol-error")?);

        // 2. Failing query surfaces localized error + Retry button, not Empty.
        *provider.reply.lock().unwrap() =
            DelayedReply::Immediate(Err("server offline\ntry again".to_owned()));
        app.type_text("id:workspace-symbol-query", "fail")?;
        app.wait_for("id:workspace-symbol-error")?;
        app.wait_for("Failed to load workspace symbols: internal error: server offline try again")?;
        app.wait_for("id:workspace-symbol-retry")?;
        assert!(!app.screen().matches("id:workspace-symbol-empty")?);
        assert!(!app.screen().matches("id:workspace-symbol-loading")?);

        // 3. Clicking Retry clears the error, shows Loading while delayed, then loads symbols and restores input focus.
        let gate2 = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let sym_a = WorkspaceSymbol {
            name: "RecoveredSymbol".into(),
            kind: CompletionKind::Function,
            container: Some("Service".into()),
            file: file_a(),
            range: TextRange {
                start: TextPosition { line: 4, column: 0 },
                end: TextPosition { line: 4, column: 8 },
            },
        };
        *provider.reply.lock().unwrap() = DelayedReply::Blocked {
            gate: gate2.clone(),
            outcome: Ok(vec![sym_a]),
        };
        app.press("id:workspace-symbol-retry")?;
        app.wait_for_gone("id:workspace-symbol-error", gone)?;
        app.wait_for("id:workspace-symbol-loading")?;
        assert!(!app.screen().matches("id:workspace-symbol-empty")?);

        *gate2.0.lock().unwrap() = true;
        gate2.1.notify_all();
        app.wait_for_gone("id:workspace-symbol-loading", gone)?;
        app.wait_for("RecoveredSymbol")?;
        assert!(app.screen().selected("id:workspace-symbol-row-0")?);
        assert!(!app.screen().matches("id:workspace-symbol-error")?);
        app.press_key("enter")?;
        app.wait_for_gone("id:workspace-symbol-modal", gone)?;
        app.wait_for("Active /workspace/demo/moduleA/src/main/ets/pages/Index.ets")?;

        // 4. Typing a new query after an error clears the previous error immediately while loading.
        *provider.reply.lock().unwrap() = DelayedReply::Immediate(Err("stale error".to_owned()));
        app.press("Open Symbols")?;
        app.wait_for("id:workspace-symbol-error")?;
        app.wait_for("Failed to load workspace symbols: internal error: stale error")?;

        let gate3 = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let sym_b = WorkspaceSymbol {
            name: "FreshSymbol".into(),
            kind: CompletionKind::Struct,
            container: None,
            file: file_b(),
            range: TextRange {
                start: TextPosition { line: 2, column: 0 },
                end: TextPosition { line: 2, column: 6 },
            },
        };
        *provider.reply.lock().unwrap() = DelayedReply::Blocked {
            gate: gate3.clone(),
            outcome: Ok(vec![sym_b]),
        };
        app.type_text("id:workspace-symbol-query", "fresh")?;
        app.wait_for_gone("id:workspace-symbol-error", gone)?;
        app.wait_for("id:workspace-symbol-loading")?;

        *gate3.0.lock().unwrap() = true;
        gate3.1.notify_all();
        app.wait_for("FreshSymbol")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:workspace-symbol-modal", gone)?;
        app.wait_for("Active /workspace/demo/moduleB/src/main/ets/pages/Index.ets")
    }

    struct LabeledSymbolProvider;
    impl LspService for LabeledSymbolProvider {
        fn name(&self) -> &'static str {
            "labeled-symbol-provider"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.to_owned())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
        fn workspace_symbols_labeled(
            &self,
            _: &str,
        ) -> CoreResult<Vec<(WorkspaceSymbol, Option<open_deveco_core::CodeLabel>)>> {
            let sym = WorkspaceSymbol {
                name: "StyledWidget".into(),
                kind: CompletionKind::Struct,
                container: Some("moduleA".into()),
                file: file_a(),
                range: TextRange {
                    start: TextPosition { line: 2, column: 0 },
                    end: TextPosition {
                        line: 2,
                        column: 12,
                    },
                },
            };
            let label = open_deveco_core::CodeLabel {
                code: "struct StyledWidget".into(),
                spans: vec![
                    open_deveco_core::CodeLabelSpan::Literal {
                        text: "struct ".into(),
                        highlight_name: Some("keyword".into()),
                    },
                    open_deveco_core::CodeLabelSpan::Literal {
                        text: "StyledWidget".into(),
                        highlight_name: Some("type".into()),
                    },
                ],
                filter_range: open_deveco_core::CodeLabelRange { start: 7, end: 19 },
            };
            Ok(vec![(sym, Some(label))])
        }
    }

    #[test]
    fn workspace_symbols_render_styled_code_labels_in_light_and_dark_themes() -> Result<(), String>
    {
        let old = app_services();
        let _restore = RestoreServices(old.clone());
        set_app_services(AppServices {
            lsp: Arc::new(LabeledSymbolProvider),
            ..old
        });
        for dark in [false, true] {
            let mut config = EngineConfig::new(if dark {
                nsh_testing::windowed_root::<DarkWorkspaceSymbolHarness>()
            } else {
                nsh_testing::windowed_root::<LightWorkspaceSymbolHarness>()
            });
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.viewport = Size::new(px(900.), px(640.));
            let mut app = Headless::start(config).unwrap();
            let gone = Duration::from_secs(1);

            app.wait_for("Open Symbols")?;
            app.press("Open Symbols")?;
            app.wait_for("id:workspace-symbol-row-0")?;
            app.wait_for("struct ")?;
            app.wait_for("StyledWidget")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:workspace-symbol-modal", gone)?;
        }
        assert_ne!(
            crate::theme::role("syntax-keyword").light,
            crate::theme::role("syntax-keyword").dark
        );
        Ok(())
    }

    fn themed_workspace_symbol_harness(dark: bool) -> impl IntoElement {
        untracked(|| {
            crate::theme::apply_ide_theme();
            crate::theme::preview(
                open_deveco_core::ThemeSettings {
                    editor: if dark {
                        open_deveco_core::ColorScheme::Dark
                    } else {
                        open_deveco_core::ColorScheme::Light
                    },
                    ..Default::default()
                },
                None,
            );
            init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            store::seed_workspace_symbol_fixture(project_root(), Vec::new(), vec![file_a()]);
        });
        nsh_core::element::cleanup(crate::theme::restore);
        view()
            .size_full()
            .flex_col()
            .child(secondary_button(
                "Open Symbols",
                store::open_workspace_symbol_modal,
            ))
            .child(when(
                store::show_workspace_symbol_modal,
                workspace_symbol_modal,
            ))
    }

    #[component]
    fn LightWorkspaceSymbolHarness() -> impl IntoElement {
        themed_workspace_symbol_harness(false)
    }

    #[component]
    fn DarkWorkspaceSymbolHarness() -> impl IntoElement {
        themed_workspace_symbol_harness(true)
    }
}
