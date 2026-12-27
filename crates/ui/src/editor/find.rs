//! Keep search in the editor so replacements participate in its undo stack.
use crate::{
    controls::{icon_button, secondary_button, text_field_with_ref},
    i18n::{tr, tr_string},
    icons::Lucide,
    plugins::EditorTarget,
    store,
};
use nsh_base::{
    editor::{EditorApi, EditorCommand, EditorSearch, EditorSearchResult},
    theme,
};
use nsh_core::prelude::*;

#[derive(Default, Clone)]
struct Find {
    target: Option<EditorTarget>,
    search: EditorSearch,
    replace: bool,
    value: String,
    focus: u64,
}
fn state() -> Signal<Find> {
    crate::projects::local::<Find>()
}

pub(crate) fn is_open() -> bool {
    state().with(|s| s.target.is_some())
}

pub(crate) fn open(replace: bool) {
    let target = super::editing::target();
    if !target.visible() {
        return;
    }
    let Some((_, api)) = target.api() else { return };
    let selected = api.selected_text();
    state().update(|s| {
        s.target = Some(target);
        s.replace = replace;
        s.focus += 1;
        if !selected.is_empty() && !selected.contains('\n') {
            s.search.query = selected.into();
        }
    });
}
// The native editor claims several search and navigation keys (for
// example Ctrl+H as Backspace on macOS). Override only while it has focus.
pub(super) fn source_focus(target: EditorTarget) -> Signal<bool> {
    let focused = signal(false);
    let scripts = computed(store::source::available);
    let active = computed(move || EditorTarget::active() == target && target.visible());
    let searching = computed(move || state().with(|s| s.target == Some(target)));
    let inline_review = computed(move || store::ai::edit::active(target.split()));
    let inline_question = computed(move || store::ai::question::active(target.split()));
    effect(move || {
        if !focused.get() || !active.get() || crate::workbench::recording() {
            return;
        }
        let options = nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            over_focused: nsh_core::keymap::OverFocused::Always,
            ..Default::default()
        };
        if inline_review.get() {
            nsh_core::element::on_key_with("alt+up", options, move |_| {
                if !crate::modals::is_open() {
                    store::ai::edit::step(-1);
                }
            });
            nsh_core::element::on_key_with("alt+down", options, move |_| {
                if !crate::modals::is_open() {
                    store::ai::edit::step(1);
                }
            });
            nsh_core::element::on_key_with("mod+enter", options, move |_| {
                if !crate::modals::is_open() {
                    store::ai::edit::accept_selected();
                }
            });
            nsh_core::element::on_key_with("escape", options, move |_| {
                if !crate::modals::is_open() {
                    store::ai::edit::cancel();
                }
            });
        }
        if inline_question.get() {
            nsh_core::element::on_key_with("escape", options, move |_| {
                if !crate::modals::is_open() {
                    store::ai::question::cancel();
                }
            });
        }
        if searching.get() {
            nsh_core::element::on_key_with("escape", options, |_| {
                if !crate::modals::is_open() {
                    close();
                }
            });
        }
        let bindings = crate::workbench::bindings();
        if scripts.get() && crate::workbench::contextual_override() {
            nsh_core::element::on_key_with("ctrl+o", options, |_| {
                if !crate::modals::is_open() {
                    store::source::override_or_open();
                }
            });
        }
        for key in crate::workbench::released_editor_keys(&bindings) {
            nsh_core::element::on_key_with(key, options, |_| {});
        }
        for (action, key, _) in bindings {
            if action.id == "source.this" && !scripts.get() {
                continue;
            }
            if !(crate::workbench::editor_only(action.id)
                || action.id.starts_with("navigation.")
                || matches!(
                    action.id,
                    "menu.toggle_bottom_panel"
                        | "window.jump_to_last_tool"
                        | "lookup.find"
                        | "lookup.replace"
                        | "source.super"
                ))
            {
                continue;
            }
            if inline_review.get()
                && matches!(key.as_str(), "alt+up" | "alt+down" | "mod+enter" | "escape")
            {
                continue;
            }
            nsh_core::element::on_key_with(
                &key,
                nsh_core::element::KeyOptions {
                    repeat: matches!(
                        action.id,
                        "editing.duplicate"
                            | "editing.duplicate_up"
                            | "editing.move_up"
                            | "editing.move_down"
                            | "editing.delete"
                            | "editing.join"
                            | "editing.expand"
                            | "editing.shrink"
                            | "editing.add_caret_above"
                            | "editing.add_caret_below"
                            | "editing.subword_left"
                            | "editing.subword_right"
                            | "editing.fold"
                            | "editing.unfold"
                            | "navigation.next_match"
                    ),
                    ..options
                },
                move |_| {
                    if !crate::modals::is_open()
                        && (action.id != "window.jump_to_last_tool"
                            || !crate::controls::any_overlay_open())
                        && (action.enabled)()
                    {
                        (action.run)()
                    }
                },
            );
        }
    });
    focused
}

pub(super) fn query(target: EditorTarget) -> Option<EditorSearch> {
    state().with(|s| (s.target == Some(target)).then(|| s.search.clone()))
}
pub(super) fn result(target: EditorTarget, r: &EditorSearchResult) {
    if state().with_untracked(|s| s.target == Some(target)) {
        crate::projects::local::<EditorSearchResult>().set(r.clone());
    }
}
fn act(task: impl FnOnce(&EditorApi)) {
    if let Some(target) = state().with_untracked(|s| s.target)
        && target.visible()
        && let Some((_, api)) = target.api()
    {
        target.focused();
        task(&api)
    }
}
fn next() {
    act(|a| a.run(EditorCommand::FindNext))
}
fn previous() {
    act(|a| a.run(EditorCommand::FindPrevious))
}
fn replace(all: bool) {
    if state()
        .with_untracked(|s| s.target)
        .is_none_or(EditorTarget::locked)
    {
        return;
    }
    let value = state().with_untracked(|s| s.value.clone());
    act(|api| {
        if all {
            api.replace_all(value);
        } else {
            if crate::projects::local::<EditorSearchResult>()
                .with_untracked(|r| r.current.is_none())
            {
                api.run(EditorCommand::FindNext);
            }
            api.replace(value);
        }
    });
}
fn clear() {
    crate::projects::local::<EditorSearchResult>().set(Default::default());
    state().update(|s| s.target = None);
}
pub(super) fn clear_split() {
    if state().with_untracked(|s| s.target.is_some_and(|target| !target.group().is_primary())) {
        clear();
    }
}
fn close() {
    let target = state().with_untracked(|s| s.target);
    if let Some(target) = target.filter(|t| t.visible()) {
        target.focused();
        // Clearing the search unmounts the Close button synchronously.
        // Capture its project scope while the handler still has an owner.
        crate::projects::after_render(move || {
            if state().with_untracked(|s| s.target.is_none()) && target == EditorTarget::active() {
                target.focus_source();
            }
        });
    }
    clear();
}
fn row() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .items_center()
        .flex_row()
        .flex_wrap()
        .gap_1()
}

// In a Find or Replace input DevEco still opens Refactor This, but no
// source action applies. Keep other text-editing gestures with the field.
fn refactor_in_field(field: ElementRef) {
    let focused = signal(false);
    field.on_focus_in(move || focused.set(true));
    field.on_focus_out(move || focused.set(false));
    effect(move || {
        if !focused.get()
            || !crate::workbench::editor_only("source.this")
            || crate::workbench::recording()
            || crate::workbench::shortcut("source.this").as_deref() != Some("ctrl+t")
        {
            return;
        }
        nsh_core::element::on_key_with(
            "ctrl+t",
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                over_focused: nsh_core::keymap::OverFocused::Always,
                ..Default::default()
            },
            move |_| {
                if !crate::modals::is_open() {
                    store::source::empty_refactor(field);
                }
            },
        );
    });
}

pub(super) fn bar(target: EditorTarget) -> impl IntoElement {
    when(
        move || state().with(|s| s.target == Some(target)),
        move || {
            let field = element_ref();
            refactor_in_field(field);
            let section = element_ref();
            let editing = signal(false);
            section.on_focus_in(move || {
                target.focused();
                editing.set(true);
            });
            section.on_focus_out(move || editing.set(false));
            let focus = computed(|| state().with(|s| s.focus));
            effect(move || {
                let _ = focus.get();
                nsh_core::element::after_render(move || {
                    field.focus();
                });
            });
            effect(move || {
                if editing.get() {
                    crate::bind_main_shortcut("escape", close);
                    crate::bind_main_shortcut("shift+enter", previous);
                }
            });
            let empty = || crate::projects::local::<EditorSearchResult>().with(|s| s.count == 0);
            let show = || state().with(|s| s.replace);
            let locked = move || target.locked();
            let replace_from_button = move |all| {
                replace(all);
                // The last match disables the pressed button. Wait for that
                // change before handing the keyboard back to this pane.
                crate::projects::after_render(move || {
                    if state().with_untracked(|s| s.target == Some(target))
                        && target == EditorTarget::active()
                    {
                        target.focus_source();
                    }
                });
            };
            view()
                .element_ref(&section)
                .flex_col()
                .w_full()
                .min_w(px(0.))
                .flex_shrink_0()
                .px_2()
                .py_1()
                .gap_1()
                .bg(|| theme().card)
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    row()
                        .child(dynamic(move || {
                            icon_button(
                                if show() {
                                    Lucide::ChevronUp
                                } else {
                                    Lucide::ChevronDown
                                },
                                tr("lookup.replace"),
                                show,
                                || state().update(|s| s.replace = !s.replace),
                            )
                        }))
                        .child(
                            text_field_with_ref(field)
                                .test_id("find.query")
                                .max_w(px(380.))
                                .auto_focus(true)
                                .min_w(px(116.))
                                .flex_1()
                                .placeholder(tr_string("lookup.find"))
                                .value(|| state().with(|s| s.search.query.to_string()))
                                .on_change(|v: &str| {
                                    state().update(|s| s.search.query = v.to_owned().into())
                                })
                                .on_submit(|_: &str| next()),
                        )
                        .child(icon_button(
                            Lucide::CaseSensitive,
                            tr("panels.search_case"),
                            || state().with(|s| s.search.case_sensitive),
                            || {
                                state()
                                    .update(|s| s.search.case_sensitive = !s.search.case_sensitive)
                            },
                        ))
                        .child(icon_button(
                            Lucide::WholeWord,
                            tr("lookup.word"),
                            || state().with(|s| s.search.whole_word),
                            || state().update(|s| s.search.whole_word = !s.search.whole_word),
                        ))
                        .child(
                            icon_button(
                                Lucide::Regex,
                                tr("lookup.regex"),
                                || state().with(|s| s.search.regex),
                                || state().update(|s| s.search.regex = !s.search.regex),
                            )
                            .test_id("find.regex"),
                        )
                        .child(
                            text(|| {
                                crate::projects::local::<EditorSearchResult>().with(|s| {
                                    format!("{} / {}", s.current.map_or(0, |i| i + 1), s.count)
                                })
                            })
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            icon_button(Lucide::ArrowUp, tr("lookup.prev"), || false, previous)
                                .disabled(empty)
                                .test_id("find.prev"),
                        )
                        .child(
                            icon_button(Lucide::ArrowDown, tr("lookup.next"), || false, next)
                                .disabled(empty)
                                .test_id("find.next"),
                        )
                        .child(view().flex_1().min_w(px(0.)))
                        .child(
                            icon_button(Lucide::X, tr("modals.close"), || false, close)
                                .test_id("find.close"),
                        ),
                )
                .child(when(show, move || {
                    let value = element_ref();
                    refactor_in_field(value);
                    row()
                        .pl_7()
                        .child(
                            text_field_with_ref(value)
                                .test_id("find.value")
                                .max_w(px(380.))
                                .min_w(px(116.))
                                .flex_1()
                                .placeholder(tr_string("lookup.replace"))
                                .value(|| state().with(|s| s.value.clone()))
                                .on_change(|v: &str| state().update(|s| s.value = v.into()))
                                .on_submit(|_: &str| replace(false)),
                        )
                        .child(
                            secondary_button(tr("lookup.replace"), move || {
                                replace_from_button(false)
                            })
                            .disabled(move || empty() || locked())
                            .test_id("find.one"),
                        )
                        .child(
                            secondary_button(tr("lookup.all"), move || replace_from_button(true))
                                .disabled(move || empty() || locked())
                                .test_id("find.all"),
                        )
                }))
                .child(when(
                    || crate::projects::local::<EditorSearchResult>().with(|r| r.error.is_some()),
                    || {
                        text(|| {
                            crate::projects::local::<EditorSearchResult>()
                                .with(|r| r.error.clone().unwrap_or_default())
                        })
                        .truncate()
                        .text_color(|| theme().destructive)
                        .text_size(px(12.))
                    },
                ))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[component]
    fn Harness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("fox fox fox");
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| format!("Buffer {}", store::active_content())))
            .child(text(|| {
                format!(
                    "Panes {} | {} {:?}",
                    store::pane_content(false),
                    store::pane_content(true),
                    EditorTarget::active()
                )
            }))
            .child(
                view()
                    .flex_row()
                    .child(secondary_button("Split files", || {
                        store::format::toggle_lock();
                        store::split_tab(1, store::SplitDirection::Right);
                    }))
                    .child(secondary_button("Lock", store::format::toggle_lock))
                    .child(secondary_button("Unsplit", store::close_split)),
            )
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn split_search_uses_its_own_lock_and_survives_focus_changes() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::Linux;
        config.viewport = nsh_engine::Size::new(px(684.), px(640.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:workspace-editor")?;
        app.press("Split files")?;
        app.wait_for("Panes fox fox fox | abc Split")?;
        app.press_key("ctrl+f")?;
        app.wait_for("id:find.close")?;
        app.press("id:editor-tab-0")?;
        app.press("id:find.close")?;
        app.press_key("x")?;
        app.wait_for("Panes fox fox fox | xabc Split")?;
        app.press_key("ctrl+z")?;
        app.wait_for("Panes fox fox fox | abc Split")?;
        app.press_key("ctrl+r")?;
        app.wait_for("id:find.query")?;
        app.type_text("id:find.query", "abc")?;
        app.type_text("id:find.value", "right")?;
        app.wait_for("0 / 1")?;
        for selector in ["id:find.all", "id:find.close"] {
            let bounds = app.screen().layout(selector)?.unwrap().bounds;
            assert!(bounds.right() <= px(684.) && bounds.size.width > px(0.));
        }
        assert!(app.screen().enabled("id:find.all")?);
        app.press("Lock")?;
        assert!(!app.screen().enabled("id:find.all")?);
        app.press("Lock")?;
        app.press("id:editor-tab-0")?;
        app.wait_for("Panes fox fox fox | abc Primary")?;
        app.press("id:find.all")?;
        app.wait_for("Panes fox fox fox | right Split")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:find.query", std::time::Duration::from_secs(1))?;
        app.press_key("ctrl+f")?;
        app.wait_for("id:find.query")?;
        app.press("Unsplit")?;
        app.wait_for("Panes fox fox fox |  Primary")?;
        app.wait_for_gone("id:find.query", std::time::Duration::from_secs(1))?;
        app.press_key("ctrl+f")?;
        app.wait_for("id:find.query")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:find.query", std::time::Duration::from_secs(1))
    }

    #[test]
    fn shortcuts_navigate_replace_and_close() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(1024.), px(540.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Buffer fox fox fox")?;
        app.press_key("ctrl+f")?;
        app.type_text("id:find.query", "fox")?;
        app.wait_for("0 / 3")?;
        app.press("id:find.next")?;
        app.wait_for("1 / 3")?;
        app.press("id:find.prev")?;
        app.wait_for("3 / 3")?;
        app.press("id:find.close")?;
        app.press_key("mod+r")?;
        app.type_text("id:find.value", "cat")?;
        app.press("id:find.one")?;
        app.wait_for("Buffer fox fox cat")?;
        app.press("id:find.all")?;
        app.wait_for("Buffer cat cat cat")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:find.query", std::time::Duration::from_secs(1))?;
        Ok(())
    }
}
