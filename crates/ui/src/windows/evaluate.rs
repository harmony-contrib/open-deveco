//! Evaluate Expression dialog (Alt+F8). Keeps history and expandable result trees.
use super::{tool_window, window_title_bar};
use crate::{
    controls::{button, icon_button, primary_button, secondary_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    panels::debug::variable_tree_row,
    store,
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::DebugVariable;

const MAX_HISTORY: usize = 30;

#[derive(Default, Clone)]
pub(crate) struct EvalState {
    pub open: bool,
    pub expression: String,
    pub history: Vec<String>,
    pub history_index: Option<usize>,
    pub result: Option<(DebugVariable, u64)>,
    pub error: Option<String>,
    pub pending: bool,
    generation: u64,
    draft: String,
}

impl EvalState {
    fn invalidate(&mut self) {
        self.generation += 1;
        self.pending = false;
        self.result = None;
        self.error = None;
    }

    fn context_changed(&mut self) {
        if self.pending || self.result.is_some() {
            self.invalidate();
            self.error = Some(nsh_core::t!("debugger.eval_expired"));
        }
    }

    fn finish(&mut self, generation: u64, reply: Result<(DebugVariable, u64), String>) {
        if self.open && self.pending && self.generation == generation {
            self.pending = false;
            match reply {
                Ok(pair) => self.result = Some(pair),
                Err(err) => self.error = Some(err),
            }
        }
    }

    fn edit(&mut self, value: &str) {
        self.expression = value.to_owned();
        self.history_index = None;
    }

    pub(crate) fn push_history(&mut self, expr: &str) {
        let trimmed = expr.trim();
        if trimmed.is_empty() {
            return;
        }
        self.history.retain(|h| h != trimmed);
        self.history.insert(0, trimmed.to_owned());
        if self.history.len() > MAX_HISTORY {
            self.history.truncate(MAX_HISTORY);
        }
        self.history_index = None;
    }

    pub(crate) fn step_history(&mut self, older: bool) {
        if self.history.is_empty() {
            return;
        }
        let next = match (self.history_index, older) {
            (None, true) => Some(0),
            (None, false) => None,
            (Some(i), true) => Some((i + 1).min(self.history.len() - 1)),
            (Some(0), false) => None,
            (Some(i), false) => Some(i - 1),
        };
        if self.history_index.is_none() && next.is_some() {
            self.draft.clone_from(&self.expression);
        }
        if next != self.history_index {
            self.expression = next.map_or_else(
                || std::mem::take(&mut self.draft),
                |idx| self.history[idx].clone(),
            );
            self.history_index = next;
        }
    }
}

fn state() -> Signal<EvalState> {
    crate::projects::local::<EvalState>()
}

pub(crate) fn is_open() -> bool {
    state().with(|s| s.open)
}

pub(crate) fn close() {
    state().update(|s| {
        s.open = false;
        s.invalidate();
    });
}

fn initial_expression() -> String {
    let split = store::split_focused();
    let target = if split {
        crate::plugins::EditorTarget::Split
    } else {
        crate::plugins::EditorTarget::Primary
    };
    target
        .api()
        .map(|(_, api)| api.selected_text())
        .filter(|s| !s.trim().is_empty() && !s.contains('\n'))
        .or_else(|| {
            if split {
                None
            } else {
                store::hover_name_at_cursor()
            }
        })
        .unwrap_or_default()
}

pub(crate) fn open() {
    let seed = initial_expression();
    state().update(|s| {
        s.open = true;
        s.invalidate();
        if !seed.is_empty() {
            s.expression = seed;
        }
        s.history_index = None;
    });
}

pub(crate) fn open_expression(expression: impl Into<String>) {
    let expression = expression.into();
    state().update(|s| {
        s.open = true;
        s.invalidate();
        s.expression = expression;
        s.history_index = None;
    });
}

fn run_evaluate() {
    let expr = state().with_untracked(|s| s.expression.trim().to_owned());
    if expr.is_empty() || state().with_untracked(|s| s.pending) {
        return;
    }
    state().update(|s| {
        s.invalidate();
        s.push_history(&expr);
        s.pending = true;
    });
    let generation = state().with_untracked(|s| s.generation);
    store::evaluate_variable_async(expr, move |reply| {
        state().update(|s| s.finish(generation, reply));
    });
}

pub(crate) fn dialog() -> impl IntoElement {
    tool_window(
        "evaluate",
        WindowKind::Dialog,
        (560., 400.),
        tr_string("debugger.evaluate_title"),
        is_open,
        |show| {
            if !show {
                close()
            }
        },
        || {
            crate::modals::dismiss_on_escape(close);
            // A debugger may disconnect before the adapter replies. Invalidate
            // the request as soon as the paused frame disappears.
            let frame = computed(|| {
                store::read_debug(|s| {
                    matches!(
                        s.status,
                        open_deveco_core::DebugSessionStatus::Paused { .. }
                    )
                    .then(|| (s.session_id.clone(), s.selected_frame_id))
                })
                .flatten()
            });
            let field = element_ref();
            let editing = signal(false);
            field.on_focus_in(move || editing.set(true));
            field.on_focus_out(move || editing.set(false));
            effect(move || {
                if editing.get() {
                    for (key, older) in [("up", true), ("down", false)] {
                        nsh_core::element::on_key_with(
                            key,
                            nsh_core::element::KeyOptions {
                                when: nsh_core::keymap::When::Always,
                                over_focused: nsh_core::keymap::OverFocused::Always,
                                repeat: true,
                                ..Default::default()
                            },
                            move |_| state().update(|s| s.step_history(older)),
                        );
                    }
                }
            });
            let previous = stored(frame.get_untracked());
            effect(move || {
                let current = frame.get();
                if previous.replace(current.clone()) != current {
                    state().update(EvalState::context_changed);
                }
            });
            view()
                .w_full()
                .h_full()
                .flex_col()
                .bg(|| theme().sidebar)
                .text_color(|| theme().foreground)
                .child(window_title_bar(
                    Lucide::Calculator,
                    tr("debugger.evaluate_title"),
                    None,
                ))
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.))
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    text_field()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .auto_focus(true)
                                        .test_id("debugger.eval_dialog_input")
                                        .placeholder(tr_string("debugger.expression"))
                                        .value(|| state().with(|s| s.expression.clone()))
                                        .element_ref(&field)
                                        .on_change(|v: &str| state().update(|s| s.edit(v)))
                                        .on_submit(|_: &str| run_evaluate()),
                                )
                                .child(
                                    primary_button(tr("panels.debug_evaluate"), run_evaluate)
                                        .test_id("debugger.eval_dialog_run")
                                        .disabled(|| {
                                            state().with(|s| {
                                                s.pending || s.expression.trim().is_empty()
                                            })
                                        }),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    text(tr("debugger.eval_result"))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            secondary_button(tr("debugger.add_watch"), || {
                                                let expr = state().with_untracked(|s| {
                                                    s.expression.trim().to_owned()
                                                });
                                                if !expr.is_empty() {
                                                    store::add_watch(expr);
                                                }
                                            })
                                            .test_id("debugger.eval_add_watch")
                                            .disabled(|| {
                                                state().with(|s| s.expression.trim().is_empty())
                                            }),
                                        )
                                        .child(
                                            icon_button(
                                                Lucide::Copy,
                                                tr("context.copy"),
                                                || false,
                                                || {
                                                    if let Some((var, _)) =
                                                        state().with_untracked(|s| s.result.clone())
                                                    {
                                                        drop(set_clipboard_text(var.value));
                                                    }
                                                },
                                            )
                                            .disabled(|| state().with(|s| s.result.is_none())),
                                        ),
                                ),
                        )
                        .child(
                            scroll()
                                .flex_1()
                                .min_h(px(0.))
                                .border_1()
                                .border_color(|| theme().border)
                                .rounded(px(4.))
                                .bg(|| theme().background)
                                .child(dynamic(|| {
                                    let (pending, error, result) = state()
                                        .with(|s| (s.pending, s.error.clone(), s.result.clone()));
                                    let mut body = view().w_full().flex_col().p_1p5();
                                    if pending {
                                        body = body.child(
                                            text(tr("debugger.evaluating"))
                                                .text_size(px(12.))
                                                .text_color(|| theme().muted_foreground),
                                        );
                                    } else if let Some(err) = error {
                                        body = body.child(
                                            text(err)
                                                .text_size(px(12.))
                                                .text_color(|| theme().destructive),
                                        );
                                    } else if let Some((var, revision)) = result {
                                        body = body.child(variable_tree_row(var, revision, 0));
                                    } else {
                                        body = body.child(
                                            text(tr("debugger.eval_empty"))
                                                .text_size(px(12.))
                                                .text_color(|| theme().muted_foreground),
                                        );
                                    }
                                    body
                                })),
                        )
                        .child(when(
                            || state().with(|s| !s.history.is_empty()),
                            || {
                                view()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        text(tr("debugger.eval_history"))
                                            .text_size(px(11.5))
                                            .text_color(|| theme().muted_foreground),
                                    )
                                    .child(scroll().horizontal().w_full().child(dynamic(|| {
                                        let items = state().with(|s| s.history.clone());
                                        let mut row = view().flex_row().gap_1();
                                        for expr in items.into_iter().take(10) {
                                            let pick = expr.clone();
                                            row = row.child(
                                                button()
                                                    .px_2()
                                                    .h(px(22.))
                                                    .rounded(px(4.))
                                                    .border_1()
                                                    .border_color(|| theme().border)
                                                    .hover(|s| s.bg(|| theme().accent))
                                                    .disabled(|| state().with(|s| s.pending))
                                                    .on_press(move || {
                                                        state().update(|s| s.edit(&pick));
                                                        run_evaluate();
                                                    })
                                                    .child(
                                                        text(expr)
                                                            .text_size(px(11.5))
                                                            .max_w(px(160.))
                                                            .truncate(),
                                                    ),
                                            );
                                        }
                                        row
                                    })))
                            },
                        )),
                )
                .child(
                    view()
                        .w_full()
                        .px_3()
                        .pb_3()
                        .flex_row()
                        .justify_end()
                        .child(
                            secondary_button(tr("debugger.done"), close)
                                .test_id("debugger.eval_close"),
                        ),
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn EvaluateHost() -> impl IntoElement {
        use open_deveco_core::DebugSessionStatus;
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::simulate(
            None,
            Some(DebugSessionStatus::Paused {
                thread_id: 1,
                reason: "breakpoint".into(),
            }),
        );
        nsh_core::element::on_key("f8", |_| {
            store::simulate(None, Some(DebugSessionStatus::Stopped));
        });
        view()
            .size_full()
            .child(
                super::super::project_page().child(primary_button("Inspect", || {
                    open();
                    state().update(|s| {
                        s.push_history("counter");
                        s.pending = true;
                    });
                })),
            )
            .child(dialog())
    }

    #[test]
    fn stopped_session_cancels_evaluation_and_returns_the_input_draft() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EvaluateHost>());
        config.viewport = nsh_engine::Size::new(px(920.), px(640.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("Inspect")?;
        ui.press("Inspect")?;
        ui.wait_for("Evaluating…")?;
        let input = "id:debugger.eval_dialog_input";
        ui.type_text(input, "unsent")?;
        assert!(!ui.screen().enabled("id:debugger.eval_dialog_run")?);
        ui.press_key("f8")?;
        ui.wait_for("The paused frame is no longer available.")?;
        assert!(ui.screen().enabled("id:debugger.eval_dialog_run")?);
        ui.press_key("up")?;
        assert_eq!(ui.screen().input_text(input)?, Some("counter"));
        ui.press_key("down")?;
        assert_eq!(ui.screen().input_text(input)?, Some("unsent"));
        ui.press_key("escape")?;
        ui.wait_for_gone(input, std::time::Duration::from_secs(1))
    }

    #[test]
    fn closed_or_superseded_dialog_drops_late_results() {
        let mut s = EvalState {
            open: true,
            pending: true,
            ..Default::default()
        };
        let first = s.generation;
        s.invalidate();
        s.pending = true;
        s.finish(first, Err("old".into()));
        assert!(s.pending && s.error.is_none());
        s.finish(s.generation, Err("new".into()));
        assert!(!s.pending);
        assert_eq!(s.error.as_deref(), Some("new"));
        s.invalidate();
        s.open = false;
        s.finish(s.generation, Err("closed".into()));
        assert!(s.error.is_none());
    }

    #[test]
    fn eval_history_deduplicates_caps_and_steps() {
        let mut s = EvalState::default();
        s.push_history("a + b");
        s.push_history("obj.count");
        s.push_history("a + b");
        assert_eq!(s.history, vec!["a + b", "obj.count"]);
        s.step_history(true);
        assert_eq!(s.expression, "a + b");
        s.step_history(true);
        assert_eq!(s.expression, "obj.count");
        s.step_history(false);
        assert_eq!(s.expression, "a + b");
        s.step_history(false);
        assert!(s.expression.is_empty());
        s.edit("unsent");
        s.step_history(true);
        s.step_history(false);
        assert_eq!(s.expression, "unsent");
        for i in 0..40 {
            s.push_history(&format!("expr_{i}"));
        }
        assert_eq!(s.history.len(), MAX_HISTORY);
        assert_eq!(s.history[0], "expr_39");
    }
}
