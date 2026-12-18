//! 左侧工具栏：文件结构大纲（Structure）面板。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::i18n::tr;
use crate::store;

pub fn structure_outline_body() -> impl IntoElement {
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
                .child(when(
                    move || store::outline_symbols().is_empty(),
                    || {
                        text(tr("explorer.no_outline"))
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(each(
                    store::outline_symbols,
                    |sym| format!("{}:{}:{}", sym.line, sym.kind, sym.name),
                    |sym, _| {
                        let s = sym.get_untracked();
                        let indent = px((s.depth * 14) as f32 + 6.0);
                        view()
                            .w_full()
                            .min_w(px(0.0))
                            .h(px(24.0))
                            .pl(indent)
                            .pr_2()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .rounded(px(4.0))
                            .hover(|st| st.bg(move || theme().sidebar_accent))
                            .tooltip(nsh_base::tooltip().child(text(s.kind.clone())))
                            .child(crate::controls::semantic_icon(
                                crate::icons::outline_icon(&s.kind),
                                15.,
                            ))
                            .child(
                                text(s.name)
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(12.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().sidebar_foreground),
                            )
                            .child(
                                text(format!(":{}", s.line))
                                    .text_size(px(11.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground),
                            )
                    },
                )),
        )
}
