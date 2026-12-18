//! 底部面板：断点调试（步进控制、调用栈、变量/断点列表、表达式求值与调试控制台）。

use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::{DebugBackendKind, DebugSessionStatus};

use crate::controls::{icon_button, lucide_icon, secondary_button, text_field};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store;

pub fn debug_panel() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            super::panel_toolbar()
                .child(super::panel_title(crate::store::BottomTab::Debug))
                .child(
                    view()
                        .min_w(px(0.0))
                        .flex_1()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            icon_button(
                                Lucide::Play,
                                tr("panels.debug_continue"),
                                || false,
                                store::debug_continue,
                            )
                            .disabled(|| !store::can_resume())
                            .style_when(|| !store::can_resume(), |s| s.opacity(0.38)),
                        )
                        .child(
                            icon_button(
                                Lucide::Pause,
                                tr("panels.debug_pause"),
                                || false,
                                store::debug_pause,
                            )
                            .disabled(|| !store::can_pause())
                            .style_when(|| !store::can_pause(), |s| s.opacity(0.38)),
                        )
                        .child(
                            icon_button(
                                Lucide::StepForward,
                                tr("panels.debug_step_over"),
                                || false,
                                store::debug_step_over,
                            )
                            .disabled(|| !store::can_resume())
                            .style_when(|| !store::can_resume(), |s| s.opacity(0.38)),
                        )
                        .child(
                            icon_button(
                                Lucide::ArrowDownToLine,
                                tr("panels.debug_step_into"),
                                || false,
                                store::debug_step_into,
                            )
                            .disabled(|| !store::can_resume())
                            .style_when(|| !store::can_resume(), |s| s.opacity(0.38)),
                        )
                        .child(
                            icon_button(
                                Lucide::ArrowUpFromLine,
                                tr("panels.debug_step_out"),
                                || false,
                                store::debug_step_out,
                            )
                            .disabled(|| !store::can_resume())
                            .style_when(|| !store::can_resume(), |s| s.opacity(0.38)),
                        )
                        .child(
                            icon_button(
                                Lucide::Square,
                                tr("panels.debug_stop"),
                                || false,
                                store::stop_debugging,
                            )
                            .disabled(|| !store::can_stop_debugging())
                            .style_when(|| !store::can_stop_debugging(), |s| s.opacity(0.38)),
                        )
                        .child(
                            text(move || -> SharedString {
                                match store::debug_snapshot() {
                                    Some(snap) => {
                                        let backend = match snap.backend {
                                            DebugBackendKind::ArktsDap => "arkts-dap",
                                            DebugBackendKind::LldbDap => "lldb-dap",
                                            DebugBackendKind::ArkCdp => "ark-cdp",
                                            DebugBackendKind::Plugin => "plugin-dap",
                                        };
                                        let state = match snap.status {
                                            DebugSessionStatus::Starting => {
                                                nsh_core::t!("status.debug_progress").to_string()
                                            }
                                            DebugSessionStatus::Running => {
                                                nsh_core::t!("status.debug_running").to_string()
                                            }
                                            DebugSessionStatus::Paused { reason, .. } => {
                                                format!(
                                                    "{} ({reason})",
                                                    nsh_core::t!("status.debug_paused")
                                                )
                                            }
                                            DebugSessionStatus::Stopped => {
                                                nsh_core::t!("status.debug_stopped").to_string()
                                            }
                                            DebugSessionStatus::Error(e) => format!(
                                                "{} · {e}",
                                                nsh_core::t!("status.debug_failed")
                                            ),
                                        };
                                        format!("[{backend}] {state}").into()
                                    }
                                    None if store::activity() == Some(store::Activity::Debug) => {
                                        store::progress_label()
                                    }
                                    None => nsh_core::t!("panels.debug_idle").into(),
                                }
                            })
                            .min_w(px(0.0))
                            .truncate()
                            .px_2()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .min_w(px(0.0))
                        .max_w(relative(1.0))
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            text_field()
                                .w(px(168.0))
                                .value(store::debug_eval_input)
                                .on_change(move |val: &str| {
                                    store::set_debug_eval_input(val.to_owned())
                                })
                                .placeholder(tr_string("panels.debug_eval_placeholder")),
                        )
                        .child(secondary_button(
                            tr("panels.debug_evaluate"),
                            store::debug_evaluate_expr,
                        )),
                )
                .child(super::hide_tool()),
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
                            resizable_panel().min_size(px(80.0)).child(
                                view()
                                    .w_full()
                                    .h_full()
                                    .min_h(px(0.0))
                                    .flex_col()
                                    .child(
                                        text(tr("panels.debug_frames"))
                                            .w_full()
                                            .truncate()
                                            .px_2p5()
                                            .py_1()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(scroll().flex_1().w_full().min_h(px(0.0)).child(
                                        view().w_full().p_1p5().flex_col().gap_0p5().child(each(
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
                                                        format!("{} ({name}:{})", f.name, f.line)
                                                    }
                                                    None => format!("{} (: {})", f.name, f.line),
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
                                        )),
                                    )),
                            ),
                        )
                        .child(
                            resizable_panel().min_size(px(80.0)).child(
                                view()
                                    .w_full()
                                    .h_full()
                                    .min_h(px(0.0))
                                    .flex_col()
                                    .child(
                                        text(tr("panels.debug_variables"))
                                            .w_full()
                                            .truncate()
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
                                                        .text_color(crate::theme::SUCCESS)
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
                                                    |bp| {
                                                        format!("{}:{}", bp.file.display(), bp.line)
                                                    },
                                                    |item, _| {
                                                        let bp = item.get();
                                                        let name = bp
                                                            .file
                                                            .file_name()
                                                            .and_then(|n| n.to_str())
                                                            .unwrap_or("file")
                                                            .to_owned();
                                                        let label = format!("{name}:{}", bp.line);
                                                        let path = bp.file.clone();
                                                        let line = bp.line;
                                                        nsh_base::button()
                                                            .w_full()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap_1()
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
                                                            .child(lucide_icon(
                                                                Lucide::CircleDot,
                                                                12.0,
                                                                || color(theme().destructive),
                                                            ))
                                                            .child(
                                                                text(label)
                                                                    .text_size(px(11.5))
                                                                    .line_height(LineHeight::Normal)
                                                                    .text_color(move || {
                                                                        theme().destructive
                                                                    }),
                                                            )
                                                    },
                                                )),
                                        ),
                                    ),
                            ),
                        )
                        .child(
                            resizable_panel().min_size(px(80.0)).child(
                                view()
                                    .w_full()
                                    .h_full()
                                    .min_w(px(0.0))
                                    .min_h(px(0.0))
                                    .flex_col()
                                    .child(
                                        text(tr("panels.debug_console"))
                                            .w_full()
                                            .truncate()
                                            .px_2p5()
                                            .py_1()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(scroll().flex_1().w_full().min_h(px(0.0)).child(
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
                                    )),
                            ),
                        ),
                ),
        )
}
