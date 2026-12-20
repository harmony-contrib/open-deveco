//! 左侧工具栏：文件结构大纲（Structure）面板。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{context_menu_action, with_context_menu};
use crate::i18n::tr;
use crate::icons::Lucide;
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
                        let line = s.line;
                        let name = s.name.clone();
                        let copy_name = s.name.clone();
                        let btn = nsh_base::button()
                            .accessibility_label(SharedString::from(name.clone()))
                            .on_press(move || store::navigation::jump(line, 1))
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
                            .focus_visible(|st| {
                                st.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .tooltip(crate::controls::hint_tooltip(SharedString::from(
                                s.kind.clone(),
                            )))
                            .child(crate::controls::semantic_icon(
                                crate::icons::outline_icon(&s.kind),
                                15.,
                            ))
                            .child(
                                text(name)
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(12.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().sidebar_foreground),
                            )
                            .child(
                                text(format!(":{}", line))
                                    .text_size(px(11.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground),
                            );
                        with_context_menu(
                            btn,
                            [
                                context_menu_action(
                                    Some(Lucide::FileCode),
                                    tr("context.open"),
                                    None,
                                    || false,
                                    move || store::navigation::jump(line, 1),
                                )
                                .into_element(),
                                context_menu_action(
                                    Some(Lucide::Copy),
                                    tr("context.copy_symbol"),
                                    None,
                                    || false,
                                    move || {
                                        store::copy_text_to_clipboard(
                                            &nsh_core::t!("context.copy_symbol"),
                                            copy_name.clone(),
                                        )
                                    },
                                )
                                .into_element(),
                            ],
                        )
                    },
                )),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn OutlineHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
        crate::store::seed_plugin_editor();
        crate::store::seed_outline_symbols(vec![open_deveco_core::OutlineSymbol {
            name: "build".into(),
            kind: "method".into(),
            line: 24,
            depth: 0,
        }]);
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(structure_outline_body())
            .child(text(move || {
                let (line, col) = store::editor_cursor_pos();
                format!("cursor={line}:{col}")
            }))
    }

    #[test]
    fn clicking_outline_symbol_jumps_to_line() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OutlineHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(320.0), px(400.0));
        let mut app = Headless::start(config).expect("start outline harness");

        app.wait_for("build")?;
        app.press("build")?;
        app.wait_for("cursor=24:1")?;
        Ok(())
    }
}
