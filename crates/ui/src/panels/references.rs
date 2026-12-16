//! 底部面板：查找引用结果列表（LSP `textDocument/references`）。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::secondary_button;
use crate::i18n::tr;
use crate::store;

pub fn references_panel() -> impl IntoElement {
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .h(px(30.0))
                .w_full()
                .px_3()
                .flex_row()
                .items_center()
                .justify_between()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(move || -> SharedString {
                        let symbol = store::reference_symbol();
                        let count = store::reference_results().len();
                        if symbol.is_empty() {
                            nsh_core::t!("panels.references_title").into()
                        } else {
                            format!(
                                "{} '{}' ({count})",
                                nsh_core::t!("panels.references_title"),
                                symbol
                            )
                            .into()
                        }
                    })
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(12.0))
                    .line_height(LineHeight::Normal)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().foreground),
                )
                .child(secondary_button(
                    tr("panels.references_clear"),
                    store::clear_reference_results,
                )),
        )
        .child(when(
            move || store::reference_results().is_empty(),
            || {
                text(tr("panels.references_empty"))
                    .px_3()
                    .py_4()
                    .text_size(px(12.0))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .child(
                    view()
                        .w_full()
                        .p_1p5()
                        .flex_col()
                        .gap_0p5()
                        .child(each(
                            store::reference_results,
                            |loc| {
                                format!(
                                    "{}:{}:{}",
                                    loc.file.display(),
                                    loc.range.start.line,
                                    loc.range.start.column
                                )
                            },
                            |item, _| {
                                let loc = item.get_untracked();
                                let file_name = loc
                                    .file
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("file")
                                    .to_owned();
                                let label = format!(
                                    "{}:{}:{}  {}",
                                    file_name,
                                    loc.range.start.line + 1,
                                    loc.range.start.column + 1,
                                    loc.file.display()
                                );
                                let file = loc.file.clone();
                                let line = loc.range.start.line + 1;
                                let column = loc.range.start.column + 1;
                                nsh_base::button()
                                    .w_full()
                                    .justify_start()
                                    .px_2()
                                    .py_1()
                                    .rounded(px(3.0))
                                    .hover(|s| s.bg(move || theme().accent))
                                    .on_press(move || {
                                        store::open_diagnostic_location(
                                            file.clone(),
                                            line,
                                            column,
                                        );
                                    })
                                    .child(
                                        text(SharedString::from(label))
                                            .w_full()
                                            .truncate()
                                            .text_size(px(11.5))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().foreground),
                                    )
                            },
                        )),
                ),
        )
}
