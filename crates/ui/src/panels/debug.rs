//! 底部面板：断点调试（步进控制、调用栈、变量/断点列表、表达式求值与调试控制台）。

use nsh_base::{h_resizable, input, resizable_panel, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::{DebugBackendKind, DebugSessionStatus};

use crate::controls::{icon_button, secondary_button};
use crate::i18n::{tr, tr_string};
use crate::icons;
use crate::store;

pub fn debug_panel() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .h(px(30.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(icon_button(
                            icons::PLAY,
                            tr("panels.debug_continue"),
                            || false,
                            store::debug_continue,
                        ))
                        .child(icon_button(
                            icons::PAUSE,
                            tr("panels.debug_pause"),
                            || false,
                            store::debug_pause,
                        ))
                        .child(icon_button(
                            icons::STEP_FORWARD,
                            tr("panels.debug_step_over"),
                            || false,
                            store::debug_step_over,
                        ))
                        .child(icon_button(
                            icons::ARROW_DOWN_TO_LINE,
                            tr("panels.debug_step_into"),
                            || false,
                            store::debug_step_into,
                        ))
                        .child(icon_button(
                            icons::ARROW_UP_FROM_LINE,
                            tr("panels.debug_step_out"),
                            || false,
                            store::debug_step_out,
                        ))
                        .child(icon_button(
                            icons::SQUARE,
                            tr("panels.debug_stop"),
                            || false,
                            store::debug_stop,
                        ))
                        .child(
                            text(move || -> SharedString {
                                match store::debug_snapshot() {
                                    Some(snap) => {
                                        let backend = match snap.backend {
                                            DebugBackendKind::ArktsDap => "arkts-dap",
                                            DebugBackendKind::LldbDap => "lldb-dap",
                                            DebugBackendKind::ArkCdp => "ark-cdp",
                                        };
                                        let state = match snap.status {
                                            DebugSessionStatus::Starting => "Starting".to_owned(),
                                            DebugSessionStatus::Running => "Running".to_owned(),
                                            DebugSessionStatus::Paused { reason, .. } => {
                                                format!("Paused ({reason})")
                                            }
                                            DebugSessionStatus::Stopped => "Stopped".to_owned(),
                                            DebugSessionStatus::Error(e) => format!("Error: {e}"),
                                        };
                                        format!("[{backend}] {state}").into()
                                    }
                                    None => nsh_core::t!("panels.debug_idle").into(),
                                }
                            })
                            .px_2()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            input()
                                .w(px(210.0))
                                .h(px(22.0))
                                .px_2()
                                .rounded(px(3.0))
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().border)
                                .value(store::debug_eval_input)
                                .on_change(move |val: &str| store::set_debug_eval_input(val.to_owned()))
                                .placeholder(tr_string("panels.debug_eval_placeholder")),
                        )
                        .child(secondary_button(
                            tr("panels.debug_evaluate"),
                            store::debug_evaluate_expr,
                        )),
                ),
        )
        .child(
            view()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(
                    h_resizable()
                        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                        .child(
                            resizable_panel()
                                .fixed(true)
                                .size(px(230.0))
                                .size_range(px(140.0)..px(420.0))
                                .child(
                                    view()
                                        .w_full()
                                        .h_full()
                                        .min_h(px(0.0))
                                        .flex_col()
                                        .child(
                                            text(tr("panels.debug_frames"))
                                                .px_2p5()
                                                .py_1()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().muted_foreground),
                                        )
                                        .child(
                                            scroll().flex_1().w_full().min_h(px(0.0)).child(
                                                view().w_full().p_1p5().flex_col().gap_0p5().child(
                                                    each(
                                                        move || {
                                                            store::debug_snapshot()
                                                                .map(|s| s.frames)
                                                                .unwrap_or_default()
                                                        },
                                                        |f| f.id,
                                                        |item, _| {
                                                            let f = item.get();
                                                            let label = match &f.file {
                                                                Some(p) => {
                                                                    let name = p
                                                                        .file_name()
                                                                        .and_then(|n| n.to_str())
                                                                        .unwrap_or("");
                                                                    format!(
                                                                        "{} ({name}:{})",
                                                                        f.name, f.line
                                                                    )
                                                                }
                                                                None => format!(
                                                                    "{} (: {})",
                                                                    f.name, f.line
                                                                ),
                                                            };
                                                            let fid = f.id;
                                                            let file = f.file.clone();
                                                            let line = f.line;
                                                            let col = f.column;
                                                            nsh_base::button()
                                                                .w_full()
                                                                .justify_start()
                                                                .px_2()
                                                                .py_0p5()
                                                                .rounded(px(3.0))
                                                                .hover(|s| s.bg(move || theme().accent))
                                                                .on_press(move || {
                                                                    store::debug_select_frame(
                                                                        fid,
                                                                        file.clone(),
                                                                        line,
                                                                        col,
                                                                    );
                                                                })
                                                                .child(
                                                                    text(label)
                                                                        .truncate()
                                                                        .text_size(px(11.5))
                                                                        .line_height(LineHeight::Normal)
                                                                        .text_color(move || theme().foreground),
                                                                )
                                                        },
                                                    ),
                                                ),
                                            ),
                                        ),
                                ),
                        )
                        .child(
                            resizable_panel()
                                .fixed(true)
                                .size(px(260.0))
                                .size_range(px(160.0)..px(480.0))
                                .child(
                                    view()
                                        .w_full()
                                        .h_full()
                                        .min_h(px(0.0))
                                        .flex_col()
                                        .child(
                                            text(tr("panels.debug_variables"))
                                                .px_2p5()
                                                .py_1()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().muted_foreground),
                                        )
                                        .child(
                                            scroll().flex_1().w_full().min_h(px(0.0)).child(
                                                view()
                                                    .w_full()
                                                    .p_2()
                                                    .flex_col()
                                                    .gap_0p5()
                                                    .child(when(
                                                        move || store::debug_eval_result().is_some(),
                                                        || {
                                                            text(move || {
                                                                store::debug_eval_result()
                                                                    .unwrap_or_default()
                                                            })
                                                            .text_size(px(11.5))
                                                            .line_height(LineHeight::Normal)
                                                            .text_color(hsla(0.38, 0.65, 0.55, 1.0))
                                                        },
                                                    ))
                                                    .child(each(
                                                        move || {
                                                            store::debug_snapshot()
                                                                .map(|s| s.variables)
                                                                .unwrap_or_default()
                                                        },
                                                        |v| v.name.clone(),
                                                        |item, _| {
                                                            let v = item.get();
                                                            let row = match &v.var_type {
                                                                Some(ty) => format!(
                                                                    "{} ({ty}) = {}",
                                                                    v.name, v.value
                                                                ),
                                                                None => {
                                                                    format!("{} = {}", v.name, v.value)
                                                                }
                                                            };
                                                            text(row)
                                                                .text_size(px(11.5))
                                                                .line_height(LineHeight::Normal)
                                                                .text_color(move || theme().foreground)
                                                        },
                                                    ))
                                                    .child(each(
                                                        store::all_breakpoints,
                                                        |bp| format!("{}:{}", bp.file.display(), bp.line),
                                                        |item, _| {
                                                            let bp = item.get();
                                                            let name = bp
                                                                .file
                                                                .file_name()
                                                                .and_then(|n| n.to_str())
                                                                .unwrap_or("file")
                                                                .to_owned();
                                                            let label = format!("● {name}:{}", bp.line);
                                                            let path = bp.file.clone();
                                                            let line = bp.line;
                                                            nsh_base::button()
                                                                .w_full()
                                                                .justify_start()
                                                                .px_1()
                                                                .py_0p5()
                                                                .rounded(px(3.0))
                                                                .hover(|s| s.bg(move || theme().accent))
                                                                .on_press(move || {
                                                                    store::open_diagnostic_location(
                                                                        path.clone(),
                                                                        line,
                                                                        1,
                                                                    );
                                                                })
                                                                .child(
                                                                    text(label)
                                                                        .text_size(px(11.5))
                                                                        .line_height(LineHeight::Normal)
                                                                        .text_color(hsla(0.0, 0.72, 0.60, 1.0)),
                                                                )
                                                        },
                                                    )),
                                            ),
                                        ),
                                ),
                        )
                        .child(
                            resizable_panel().min_size(px(160.0)).child(
                                view()
                                    .w_full()
                                    .h_full()
                                    .min_w(px(0.0))
                                    .min_h(px(0.0))
                                    .flex_col()
                                    .child(
                                        text(tr("panels.debug_console"))
                                            .px_2p5()
                                            .py_1()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(
                                        scroll().flex_1().w_full().min_h(px(0.0)).child(
                                            view().w_full().p_2().flex_col().gap_0p5().child(each(
                                                move || {
                                                    store::debug_console_logs()
                                                        .into_iter()
                                                        .enumerate()
                                                        .collect::<Vec<_>>()
                                                },
                                                |(idx, _)| *idx,
                                                |item, _| {
                                                    text(move || item.get().1)
                                                        .text_size(px(11.5))
                                                        .line_height(LineHeight::Normal)
                                                        .text_color(move || theme().muted_foreground)
                                                },
                                            )),
                                        ),
                                    ),
                            ),
                        ),
                ),
        )
}
