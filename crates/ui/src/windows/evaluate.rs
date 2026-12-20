//! Evaluate Expression dialog (Alt+F8). Keeps history and expandable result trees.
use super::{tool_window, window_title_bar};
use crate::{
    controls::{icon_button, primary_button, secondary_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    panels::debug::variable_tree_row,
    store,
};
use nsh_base::{button, theme};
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
}

impl EvalState {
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
        self.history_index = next;
        if let Some(idx) = next {
            self.expression = self.history[idx].clone();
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
        s.pending = false;
    });
}

fn initial_expression() -> String {
    crate::plugins::EditorTarget::Primary
        .api()
        .map(|(_, api)| api.selected_text())
        .filter(|s| !s.trim().is_empty() && !s.contains('\n'))
        .or_else(store::hover_name_at_cursor)
        .unwrap_or_default()
}

pub(crate) fn open() {
    let seed = initial_expression();
    state().update(|s| {
        s.open = true;
        s.error = None;
        s.pending = false;
        if !seed.is_empty() {
            s.expression = seed;
        }
        s.history_index = None;
    });
}

fn run_evaluate() {
    let expr = state().with_untracked(|s| s.expression.trim().to_owned());
    if expr.is_empty() || state().with_untracked(|s| s.pending) {
        return;
    }
    state().update(|s| {
        s.push_history(&expr);
        s.pending = true;
        s.error = None;
    });
    store::evaluate_variable_async(expr, |reply| {
        state().update(|s| {
            s.pending = false;
            match reply {
                Ok(pair) => {
                    s.result = Some(pair);
                    s.error = None;
                }
                Err(err) => {
                    s.result = None;
                    s.error = Some(err);
                }
            }
        });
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
            view()
                .w_full()
                .h_full()
                .flex_col()
                .bg(|| theme().sidebar)
                .text_color(|| theme().foreground)
                .on_key_down(|e: &nsh_core::KeyEvent| match e.key.as_ref() {
                    "ArrowUp" => state().update(|s| s.step_history(true)),
                    "ArrowDown" => state().update(|s| s.step_history(false)),
                    _ => {}
                })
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
                                        .on_change(|v: &str| {
                                            state().update(|s| {
                                                s.expression = v.to_owned();
                                                s.history_index = None;
                                            })
                                        })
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
                                                        let _ = set_clipboard_text(var.value);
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
                                            text(tr("debugger.starting"))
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
                                                    .on_press(move || {
                                                        state().update(|s| {
                                                            s.expression = pick.clone();
                                                            s.history_index = None;
                                                        });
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
        for i in 0..40 {
            s.push_history(&format!("expr_{i}"));
        }
        assert_eq!(s.history.len(), MAX_HISTORY);
        assert_eq!(s.history[0], "expr_39");
    }
}
