//! 左侧工具栏：`$r()` 资源索引面板。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::i18n::tr;
use crate::store;

pub fn resource_index_body() -> impl IntoElement {
    scroll()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_2()
                .flex_col()
                .gap_1()
                .child(
                    text(store::project_modules_summary)
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                )
                .child(when(
                    move || store::indexed_resources().is_empty(),
                    || {
                        text(tr("explorer.no_resources"))
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(each(
                    store::indexed_resources,
                    |item| {
                        format!(
                            "{}:{}:{}:{}",
                            item.module_name, item.qualifier, item.kind, item.name
                        )
                    },
                    |item, _| {
                        let entry = item.get_untracked();
                        let expr = entry.resource_expr.clone();
                        let detail = format!(
                            "{} · {} [{}]",
                            entry.value, entry.qualifier, entry.module_name
                        );
                        let jump = entry.clone();
                        nsh_base::button()
                            .on_press(move || store::open_resource_entry(jump.clone()))
                            .w_full()
                            .min_w(px(0.0))
                            .px_2()
                            .py_1p5()
                            .rounded(px(4.0))
                            .flex_col()
                            .items_start()
                            .gap_0p5()
                            .hover(|s| s.bg(move || theme().sidebar_accent))
                            .child(
                                view()
                                    .w_full()
                                    .min_w(px(0.))
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .child(crate::controls::semantic_icon(
                                        crate::icons::resource_icon(&entry.kind),
                                        14.,
                                    ))
                                    .child(
                                        text(expr)
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_size(px(12.0))
                                            .line_height(LineHeight::Normal)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().sidebar_foreground),
                                    ),
                            )
                            .child(
                                text(detail)
                                    .w_full()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(11.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground),
                            )
                    },
                )),
        )
}
