//! 底部面板：Problems 问题诊断列表与点击跳转定位。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::semantic_icon;
use crate::i18n::tr;
use crate::icons::diagnostic_icon;
use crate::store;

pub fn problems_panel() -> impl IntoElement {
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .child(
            super::panel_toolbar()
                .child(super::panel_title(crate::store::BottomTab::Problems))
                .child(super::hide_tool()),
        )
        .child(diagnostics_list())
}

fn diagnostics_list() -> impl IntoElement {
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
                |(idx, d)| {
                    (
                        *idx,
                        d.file.clone(),
                        d.line,
                        d.column,
                        d.severity as u8,
                        d.message.clone(),
                    )
                },
                |item, _| {
                    let (_, diag) = item.get_untracked();
                    let (icon, sev_key) = diagnostic_icon(diag.severity);
                    let loc_text = format!("{}:{}:{}", diag.file.display(), diag.line, diag.column);
                    let msg_text = diag.message.clone();
                    let file_jump = diag.file.clone();
                    let line_jump = diag.line;
                    let col_jump = diag.column;

                    nsh_base::button()
                        .on_press(move || {
                            store::open_diagnostic_location(file_jump.clone(), line_jump, col_jump)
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
                            view()
                                .accessible(true)
                                .label(tr(sev_key))
                                .tooltip(nsh_base::tooltip().child(text(tr(sev_key))))
                                .child(semantic_icon(icon, 14.)),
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
