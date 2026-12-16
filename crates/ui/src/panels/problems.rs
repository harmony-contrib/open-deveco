//! 底部面板：Problems 问题诊断列表与点击跳转定位。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::DiagnosticSeverity;

use crate::i18n::tr;
use crate::store;

pub fn problems_panel() -> impl IntoElement {
    scroll().flex_1().w_full().min_h(px(0.0)).child(
        view()
            .w_full()
            .p_3()
            .flex_col()
            .gap_1()
            .child(when(
                move || store::diagnostics().is_empty(),
                || {
                    text(tr("panels.problems_empty"))
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().foreground)
                },
            ))
            .child(each(
                move || {
                    store::diagnostics()
                        .into_iter()
                        .enumerate()
                        .collect::<Vec<_>>()
                },
                |(idx, d)| format!("{}:{}:{}:{}", idx, d.file.display(), d.line, d.column),
                |item, _| {
                    let (_, diag) = item.get_untracked();
                    let sev_key = match diag.severity {
                        DiagnosticSeverity::Error => "panels.sev_err",
                        DiagnosticSeverity::Warning => "panels.sev_warn",
                        DiagnosticSeverity::Information => "panels.sev_info",
                        DiagnosticSeverity::Hint => "panels.sev_hint",
                    };
                    let is_err = diag.severity == DiagnosticSeverity::Error;
                    let is_warn = diag.severity == DiagnosticSeverity::Warning;
                    let loc_text = format!(
                        "{}:{}:{}",
                        diag.file.display(),
                        diag.line,
                        diag.column
                    );
                    let msg_text = diag.message.clone();
                    let file_jump = diag.file.clone();
                    let line_jump = diag.line;
                    let col_jump = diag.column;

                    nsh_base::button()
                        .on_press(move || {
                            store::open_diagnostic_location(
                                file_jump.clone(),
                                line_jump,
                                col_jump,
                            )
                        })
                        .w_full()
                        .min_w(px(0.0))
                        .px_2()
                        .py_1()
                        .rounded(px(4.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .hover(|s| s.bg(move || theme().accent))
                        .child(
                            text(tr(sev_key))
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || {
                                    if is_err {
                                        color(theme().destructive)
                                    } else if is_warn {
                                        color(crate::theme::WARNING)
                                    } else {
                                        color(theme().ring)
                                    }
                                }),
                        )
                        .child(
                            text(msg_text)
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(loc_text)
                                .truncate()
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        )
                },
            )),
    )
}
