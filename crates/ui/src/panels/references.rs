//! 底部面板：查找引用结果列表（LSP `textDocument/references`）。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{
    context_menu_action, menu_divider, secondary_icon_button, tool_title, with_context_menu,
};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store;

pub fn references_panel() -> impl IntoElement {
    let rows = crate::controls::rows::Rows::new();
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            super::panel_toolbar()
                .child(
                    tool_title(
                        store::BottomTab::References.icon(),
                        move || -> SharedString {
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
                        },
                    )
                    .min_w(px(0.))
                    .flex_1(),
                )
                .child(
                    secondary_icon_button(
                        crate::icons::Lucide::Eraser,
                        tr("panels.references_clear"),
                        store::clear_reference_results,
                    )
                    .disabled(|| store::reference_results().is_empty()),
                )
                .child(super::hide_tool()),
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
        .child(scroll().flex_1().w_full().min_h(px(0.0)).child(
            view().w_full().p_1p5().flex_col().gap_0p5().child(each(
                store::reference_results,
                |loc| {
                    format!(
                        "{}:{}:{}",
                        loc.file.display(),
                        loc.range.start.line,
                        loc.range.start.column
                    )
                },
                move |item, rank| {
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
                    let open_file = loc.file.clone();
                    let copy_file = loc.file.clone();
                    let line = loc.range.start.line + 1;
                    let column = loc.range.start.column + 1;
                    let row_el = rows
                        .leaf(move || rank.get(), 0)
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .justify_start()
                        .px_2()
                        .py_1()
                        .rounded(px(3.0))
                        .hover(|s| s.bg(move || theme().accent))
                        .on_press(move || {
                            store::open_diagnostic_location(file.clone(), line, column);
                        })
                        .child(crate::controls::semantic_icon(
                            crate::icons::file_icon_for_path(&file_name, None),
                            14.,
                        ))
                        .child(
                            text(SharedString::from(label))
                                .min_w(px(0.))
                                .flex_1()
                                .truncate()
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().foreground),
                        );
                    with_context_menu(
                        row_el,
                        [
                            context_menu_action(
                                Some(Lucide::FileCode),
                                tr("context.open"),
                                None,
                                || false,
                                move || {
                                    store::open_diagnostic_location(
                                        open_file.clone(),
                                        line,
                                        column,
                                    );
                                },
                            )
                            .into_element(),
                            context_menu_action(
                                Some(Lucide::Copy),
                                tr("tab_menu.copy_abs"),
                                None,
                                || false,
                                move || store::copy_path(&copy_file, store::CopyPathKind::Absolute),
                            )
                            .into_element(),
                            menu_divider().into_element(),
                            context_menu_action(
                                Some(Lucide::Eraser),
                                tr("panels.references_clear"),
                                None,
                                || false,
                                store::clear_reference_results,
                            )
                            .into_element(),
                        ],
                    )
                },
            )),
        ))
}
