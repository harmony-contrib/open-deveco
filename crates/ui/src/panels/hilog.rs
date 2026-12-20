//! 底部面板：HiLog 实时设备日志与级别/关键字过滤。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::HiLogLevel;

use crate::controls::{
    FloatingMenuItem, context_menu_action, icon_button, menu_divider, option_checkbox, scope_chip,
    secondary_icon_button, show_floating_context_menu, text_field, with_context_menu,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::{
    self,
    hilog::{self, filters},
};
use std::time::Duration;

pub fn hilog_panel() -> impl IntoElement {
    let _poll = set_interval(Duration::from_secs(1), hilog::poll);
    let entries = computed(store::filtered_hilog_entries);
    let narrow = signal(false);
    let mut level_buttons = view().flex_row().items_center().gap_1().child(
        scope_chip(
            tr("panels.hilog_all"),
            || store::hilog_min_level() == HiLogLevel::Debug,
            || store::set_hilog_min_level(HiLogLevel::Debug),
        )
        .px_1p5()
        .h(px(24.)),
    );
    for (level, icon, key) in [
        (HiLogLevel::Info, Lucide::Info, "panels.hilog_info"),
        (
            HiLogLevel::Warn,
            Lucide::TriangleExclamationPoint,
            "panels.hilog_warn",
        ),
        (HiLogLevel::Error, Lucide::CircleX, "panels.hilog_error"),
        (HiLogLevel::Fatal, Lucide::OctagonX, "panels.hilog_fatal"),
    ] {
        level_buttons = level_buttons.child(
            icon_button(
                icon,
                tr(key),
                move || store::hilog_min_level() == level,
                move || store::set_hilog_min_level(level),
            )
            .size(px(24.)),
        );
    }

    view()
        .on_layout(move |b: &Bounds<Points>| narrow.set(b.size.width.0 < 720.))
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .w_full()
                .px_2p5()
                .py_1()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    view()
                        .min_w(px(0.0))
                        .max_w(relative(1.0))
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .child(
                            secondary_icon_button(
                                || {
                                    if store::hilog_running() {
                                        Lucide::Square
                                    } else {
                                        Lucide::Play
                                    }
                                },
                                move || -> SharedString {
                                    if store::hilog_running() {
                                        nsh_core::t!("panels.hilog_stop").into()
                                    } else {
                                        nsh_core::t!("panels.hilog_start").into()
                                    }
                                },
                                store::toggle_hilog,
                            )
                            .busy(|| filters().with(|f| f.busy))
                            .disabled(|| filters().with(|f| f.busy))
                            .h(px(26.)),
                        )
                        .child(when(
                            move || narrow.get(),
                            || {
                                crate::controls::compact_select(
                                    "hilog-level",
                                    "inline.levels",
                                    128.,
                                    [
                                        (HiLogLevel::Debug, "panels.hilog_all"),
                                        (HiLogLevel::Info, "panels.hilog_info"),
                                        (HiLogLevel::Warn, "panels.hilog_warn"),
                                        (HiLogLevel::Error, "panels.hilog_error"),
                                        (HiLogLevel::Fatal, "panels.hilog_fatal"),
                                    ],
                                    store::hilog_min_level,
                                    store::set_hilog_min_level,
                                )
                            },
                        ))
                        .child(level_buttons.style_when(move || narrow.get(), |s| s.hidden()))
                        .child(
                            secondary_icon_button(
                                Lucide::Eraser,
                                tr("panels.hilog_clear"),
                                store::clear_hilog,
                            )
                            .h(px(26.)),
                        ),
                )
                .child(view().flex_1())
                .child(
                    text_field()
                        .h(px(26.))
                        .flex_1()
                        .min_w(px(116.0))
                        .max_w(px(210.0))
                        .test_id("hilog.query")
                        .value(store::hilog_filter)
                        .on_change(move |val: &str| store::set_hilog_filter(val.to_owned()))
                        .placeholder(tr_string("panels.hilog_filter_placeholder")),
                )
                .child(
                    icon_button(
                        Lucide::Regex,
                        tr("device_tools.regex"),
                        || filters().with(|f| f.regex),
                        || {
                            filters().update(|f| f.regex = !f.regex);
                            hilog::compile()
                        },
                    )
                    .test_id("hilog.regex")
                    .size(px(24.)),
                )
                .child(
                    icon_button(
                        Lucide::Download,
                        tr("device_tools.export"),
                        || false,
                        hilog::export,
                    )
                    .test_id("hilog.export")
                    .disabled(move || entries.with(Vec::is_empty))
                    .size(px(24.)),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(|| theme().border)
                .child(option_checkbox(
                    "device_tools.current",
                    || filters().with(|f| f.current),
                    hilog::switch_app,
                ))
                .child(
                    text_field()
                        .w(px(130.))
                        .test_id("hilog.domain")
                        .placeholder(tr_string("device_tools.domain"))
                        .value(|| filters().with(|f| f.domain.clone()))
                        .on_change(|v: &str| filters().update(|f| f.domain = v.to_string())),
                )
                .child(
                    text_field()
                        .w(px(145.))
                        .test_id("hilog.tag")
                        .placeholder(tr_string("device_tools.tag"))
                        .value(|| filters().with(|f| f.tag.clone()))
                        .on_change(|v: &str| filters().update(|f| f.tag = v.to_string())),
                )
                .child(
                    text(hilog::message)
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .on_context_menu(move |ev: &ContextMenuEvent| {
                    show_floating_context_menu(
                        ev.page_position,
                        vec![
                            FloatingMenuItem::action(
                                Some(Lucide::Eraser),
                                nsh_core::t!("panels.hilog_clear"),
                                None,
                                false,
                                store::clear_hilog,
                            ),
                            FloatingMenuItem::action(
                                Some(Lucide::Download),
                                nsh_core::t!("device_tools.export"),
                                None,
                                entries.with(Vec::is_empty),
                                hilog::export,
                            ),
                        ],
                    );
                })
                .child(
                    view()
                        .w_full()
                        .p_2p5()
                        .flex_col()
                        .gap_0p5()
                        .child(when(
                            move || entries.with(Vec::is_empty),
                            || {
                                text(tr("panels.hilog_waiting"))
                                    .text_size(px(12.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(each(
                            move || entries.get().into_iter().enumerate().collect::<Vec<_>>(),
                            |(idx, entry)| format!("{}:{}", idx, entry.raw),
                            move |item, _| {
                                let (_, entry) = item.get_untracked();
                                let lvl = entry.level;
                                let tag = entry.tag.clone();
                                let domain = entry.domain.clone();
                                let line_str = if entry.timestamp.is_empty() {
                                    entry.raw
                                } else {
                                    format!(
                                        "{} {} [{}] {}/{}: {}",
                                        entry.timestamp,
                                        lvl.as_char(),
                                        entry.pid,
                                        entry.domain,
                                        entry.tag,
                                        entry.message
                                    )
                                };
                                let line_copy = line_str.clone();
                                let link = hilog::location(&line_str);
                                let label = text(line_str)
                                    .text_size(px(11.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || match lvl {
                                        HiLogLevel::Fatal => {
                                            color(crate::theme::role("hilog-fatal"))
                                        }
                                        HiLogLevel::Error => {
                                            color(crate::theme::role("hilog-error"))
                                        }
                                        HiLogLevel::Warn => color(crate::theme::role("hilog-warn")),
                                        HiLogLevel::Info => color(crate::theme::role("hilog-info")),
                                        HiLogLevel::Debug => {
                                            color(crate::theme::role("hilog-debug"))
                                        }
                                    });
                                let row_el = if let Some(link) = link {
                                    nsh_base::button()
                                        .on_press(move || hilog::jump(&link))
                                        .w_full()
                                        .items_start()
                                        .hover(|s| s.bg(|| theme().accent))
                                        .child(label.text_color(|| theme().primary))
                                        .into_element()
                                } else {
                                    view()
                                        .w_full()
                                        .rounded(px(3.))
                                        .hover(|s| s.bg(|| theme().accent))
                                        .child(label)
                                        .into_element()
                                };
                                let mut menu = vec![
                                    context_menu_action(
                                        Some(Lucide::Copy),
                                        tr("context.copy_line"),
                                        None,
                                        || false,
                                        move || {
                                            store::copy_text_to_clipboard(
                                                &nsh_core::t!("context.copy_line"),
                                                line_copy.clone(),
                                            )
                                        },
                                    )
                                    .into_element(),
                                ];
                                if !tag.is_empty() {
                                    menu.push(
                                        context_menu_action(
                                            Some(Lucide::Funnel),
                                            tr("context.filter_tag"),
                                            None,
                                            || false,
                                            move || {
                                                filters().update(|f| f.tag = tag.clone());
                                                hilog::compile();
                                            },
                                        )
                                        .into_element(),
                                    );
                                }
                                if !domain.is_empty() {
                                    menu.push(
                                        context_menu_action(
                                            Some(Lucide::Funnel),
                                            tr("context.filter_domain"),
                                            None,
                                            || false,
                                            move || {
                                                filters().update(|f| f.domain = domain.clone());
                                                hilog::compile();
                                            },
                                        )
                                        .into_element(),
                                    );
                                }
                                menu.push(menu_divider().into_element());
                                menu.push(
                                    context_menu_action(
                                        Some(Lucide::Eraser),
                                        tr("panels.hilog_clear"),
                                        None,
                                        || false,
                                        store::clear_hilog,
                                    )
                                    .into_element(),
                                );
                                menu.push(
                                    context_menu_action(
                                        Some(Lucide::Download),
                                        tr("device_tools.export"),
                                        None,
                                        move || entries.with(Vec::is_empty),
                                        hilog::export,
                                    )
                                    .into_element(),
                                );
                                with_context_menu(row_el, menu).into_element()
                            },
                        )),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;

    #[component]
    fn HiLogHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
        hilog_panel()
    }

    #[test]
    fn regular_expression_errors_follow_the_toggle() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(
            nsh_testing::windowed_root::<HiLogHarness>(),
        ))
        .unwrap();
        app.wait_for("id:hilog.query")?;
        app.press("id:hilog.regex")?;
        app.type_text("id:hilog.query", "[")?;
        app.wait_for("正则表达式无效")?;
        app.press("id:hilog.regex")?;
        app.wait_for_gone("正则表达式无效", Duration::from_secs(1))?;
        app.type_text("id:hilog.domain", "a03D00")?;
        app.type_text("id:hilog.tag", "JSApp")?;
        Ok(())
    }

    #[test]
    fn level_icons_are_selectable_by_their_accessible_names() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(
            nsh_testing::windowed_root::<HiLogHarness>(),
        ))
        .expect("start HiLog panel");
        app.set_viewport(nsh_engine::Size::new(px(1040.), px(560.)))?;
        app.wait_for("信息及以上")?;
        let levels = ["信息及以上", "警告及以上", "错误及以上", "仅致命错误"];
        for selected in levels {
            app.press(selected)?;
            for label in levels {
                assert_eq!(app.screen().selected(label)?, label == selected, "{label}");
            }
        }
        app.press("全部")?;
        for label in levels {
            assert!(!app.screen().selected(label)?);
        }
        app.set_viewport(nsh_engine::Size::new(px(510.), px(500.)))?;
        app.wait_for("id:hilog-level")?;
        app.press("id:hilog-level")?;
        app.wait_for("仅致命错误")?;
        app.press("仅致命错误")?;
        app.wait_for_gone("信息及以上", Duration::from_secs(1))?;
        app.set_viewport(nsh_engine::Size::new(px(1040.), px(560.)))?;
        app.wait_for("仅致命错误")?;
        assert!(app.screen().selected("仅致命错误")?);
        Ok(())
    }
}
