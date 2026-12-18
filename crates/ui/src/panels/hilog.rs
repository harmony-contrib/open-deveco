//! 底部面板：HiLog 实时设备日志与级别/关键字过滤。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::HiLogLevel;

use crate::controls::{icon_button, scope_chip, secondary_icon_button, text_field};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store;

pub fn hilog_panel() -> impl IntoElement {
    let mut level_buttons = view().flex_row().items_center().gap_1().child(
        scope_chip(
            tr("panels.hilog_all"),
            || store::hilog_min_level() == HiLogLevel::Debug,
            || store::set_hilog_min_level(HiLogLevel::Debug),
        )
        .px_1p5(),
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
            .tooltip(nsh_base::tooltip().child(text(tr(key)))),
        );
    }

    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            super::panel_toolbar()
                .child(super::panel_title(crate::store::BottomTab::HiLog))
                .child(
                    view()
                        .min_w(px(0.0))
                        .max_w(relative(1.0))
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .child(secondary_icon_button(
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
                        ))
                        .child(level_buttons)
                        .child(secondary_icon_button(
                            Lucide::Eraser,
                            tr("panels.hilog_clear"),
                            store::clear_hilog,
                        )),
                )
                .child(view().flex_1())
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(116.0))
                        .max_w(px(210.0))
                        .value(store::hilog_filter)
                        .on_change(move |val: &str| store::set_hilog_filter(val.to_owned()))
                        .placeholder(tr_string("panels.hilog_filter_placeholder")),
                )
                .child(super::hide_tool()),
        )
        .child(
            scroll().flex_1().w_full().min_h(px(0.0)).child(
                view()
                    .w_full()
                    .p_2p5()
                    .flex_col()
                    .gap_0p5()
                    .child(when(
                        move || store::filtered_hilog_entries().is_empty(),
                        || {
                            text(tr("panels.hilog_waiting"))
                                .text_size(px(12.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground)
                        },
                    ))
                    .child(each(
                        move || {
                            store::filtered_hilog_entries()
                                .into_iter()
                                .enumerate()
                                .collect::<Vec<_>>()
                        },
                        |(idx, entry)| format!("{}:{}", idx, entry.raw),
                        |item, _| {
                            let (_, entry) = item.get_untracked();
                            let lvl = entry.level;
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
                            text(line_str)
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || match lvl {
                                    HiLogLevel::Error | HiLogLevel::Fatal => {
                                        color(theme().destructive)
                                    }
                                    HiLogLevel::Warn => color(crate::theme::WARNING),
                                    HiLogLevel::Info => color(theme().foreground),
                                    HiLogLevel::Debug => color(theme().muted_foreground),
                                })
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
    fn level_icons_are_selectable_by_their_accessible_names() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(
            nsh_testing::windowed_root::<HiLogHarness>(),
        ))
        .expect("start HiLog panel");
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
        Ok(())
    }
}
