//! 底部面板：HiLog 实时设备日志与级别/关键字过滤。

use super::console;
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{DeviceState, HiLogEntry, HiLogLevel};

use crate::controls::{
    FloatingMenuItem, config_menu, icon_button, icon_menu, icon_menu_action,
    icon_menu_check_action, menu_divider, modal_backdrop, modal_shell, option_checkbox,
    primary_button, scope_chip, secondary_button, secondary_icon_button, text_field,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::{
    self,
    hilog::{self, filters},
};
use std::time::Duration;

fn device_picker(narrow: Signal<bool>) -> impl IntoElement {
    let devices = computed(store::devices);
    let selected = computed(store::hilog_device);
    config_menu(
        Lucide::Smartphone,
        move || {
            let current = selected.get();
            devices.with(|all| {
                all.iter()
                    .find(|d| Some(&d.id) == current.as_ref())
                    .map(|d| store::device_label(&d.name, &d.id))
                    .unwrap_or_else(tr("status.no_device"))
            })
        },
        move || px(if narrow.get() { 148. } else { 226. }),
        vec![
            dynamic(move || {
                devices
                    .get()
                    .into_iter()
                    .filter(|d| d.state == DeviceState::Online)
                    .map(|d| {
                        let label = store::device_label(&d.name, &d.id);
                        let id = d.id.clone();
                        icon_menu_check_action(
                            move || selected.with(|target| target.as_ref() == Some(&id)),
                            label,
                            move || store::select_hilog_device(d.id.clone()),
                        )
                        .disabled(|| filters().with(|f| f.busy))
                        .into_element()
                    })
                    .collect::<Vec<_>>()
            })
            .into_element(),
            when(
                move || devices.with(|d| d.iter().any(|d| d.state == DeviceState::Online)),
                menu_divider,
            )
            .into_element(),
            icon_menu_action(
                Some(Lucide::RefreshCw),
                tr("panels.refresh_devices"),
                None,
                store::refresh_devices,
            )
            .disabled(store::devices_refreshing)
            .into_element(),
        ],
    )
}

fn display(entry: &HiLogEntry) -> SharedString {
    filters().with(|f| f.format.format_entry(entry))
}

fn level_color(level: HiLogLevel) -> AdaptiveColor {
    crate::theme::role(match level {
        HiLogLevel::Fatal => "hilog-fatal",
        HiLogLevel::Error => "hilog-error",
        HiLogLevel::Warn => "hilog-warn",
        HiLogLevel::Info => "hilog-info",
        HiLogLevel::Debug => "hilog-debug",
    })
}

fn line_actions(entries: Memo<Vec<HiLogEntry>>, index: usize) -> Vec<FloatingMenuItem> {
    let Some(entry) = entries.with_untracked(|v| v.get(index).cloned()) else {
        return Vec::new();
    };
    let tag = entry.tag.clone();
    let domain = entry.domain.clone();
    let pid = entry.pid;
    let selection_text = if entry.raw.is_empty() {
        entry.message.clone()
    } else {
        entry.raw.clone()
    };
    let mut actions = vec![FloatingMenuItem::divider()];
    if let Some(json) = hilog::extract_json(&entry.message) {
        let title = if tag.is_empty() {
            nsh_core::t!("hilog.show_json")
        } else {
            format!("{} ({tag})", nsh_core::t!("hilog.show_json"))
        };
        actions.push(FloatingMenuItem::action(
            Some(Lucide::Braces),
            nsh_core::t!("hilog.show_json"),
            None,
            false,
            move || hilog::open_json(title.clone(), json.clone()),
        ));
    }
    actions.push(FloatingMenuItem::action(
        Some(Lucide::Bug),
        nsh_core::t!("hilog.analyze_faultlog"),
        None,
        false,
        move || hilog::analyze_in_faultlog(index),
    ));
    if let Some(code) = hilog::extract_error_code(&entry.message) {
        let label = format!("{} ({code})", nsh_core::t!("hilog.search_error"));
        actions.push(FloatingMenuItem::action(
            Some(Lucide::BookOpen),
            label,
            None,
            false,
            move || store::source::reference::open_query(code.clone()),
        ));
    }
    if let Some(url) = hilog::extract_url(&entry.message) {
        actions.push(FloatingMenuItem::action(
            Some(Lucide::Link),
            nsh_core::t!("hilog.copy_url"),
            None,
            false,
            move || store::copy_text_to_clipboard("URL", url.clone()),
        ));
    }
    actions.push(FloatingMenuItem::action(
        Some(Lucide::GitCompareArrows),
        nsh_core::t!("hilog.compare_clipboard"),
        None,
        false,
        move || hilog::open_compare_clipboard(selection_text.clone()),
    ));
    let ai_entry = entry.clone();
    actions.push(FloatingMenuItem::action(
        Some(Lucide::Sparkles),
        nsh_core::t!("hilog.explain_ai"),
        None,
        false,
        move || hilog::explain_with_ai(&ai_entry),
    ));
    actions.push(FloatingMenuItem::divider());
    if !tag.is_empty() {
        let inc = tag.clone();
        let exc = tag;
        actions.push(FloatingMenuItem::action(
            Some(Lucide::Funnel),
            nsh_core::t!("context.filter_tag"),
            None,
            false,
            move || filters().update(|f| f.tag = inc.clone()),
        ));
        actions.push(FloatingMenuItem::action(
            Some(Lucide::FunnelX),
            format!("{} (-tag:{exc})", nsh_core::t!("hilog.exclude_tag")),
            None,
            false,
            move || hilog::append_filter_token(&format!("-tag:{exc}")),
        ));
    }
    if !domain.is_empty() {
        actions.push(FloatingMenuItem::action(
            Some(Lucide::Funnel),
            nsh_core::t!("context.filter_domain"),
            None,
            false,
            move || filters().update(|f| f.domain = domain.clone()),
        ));
    }
    if pid > 0 {
        actions.push(FloatingMenuItem::action(
            Some(Lucide::Funnel),
            format!("{} (pid:{pid})", nsh_core::t!("hilog.filter_pid")),
            None,
            false,
            move || hilog::append_filter_token(&format!("pid:{pid}")),
        ));
    }
    actions.push(FloatingMenuItem::divider());
    actions.push(FloatingMenuItem::action(
        Some(Lucide::Pause),
        nsh_core::t!(if filters().with_untracked(|f| f.paused) {
            "hilog.resume_output"
        } else {
            "hilog.pause_output"
        }),
        None,
        false,
        hilog::toggle_pause,
    ));
    actions.push(FloatingMenuItem::action(
        Some(Lucide::OctagonX),
        nsh_core::t!("hilog.kill_app"),
        None,
        store::hilog_device().is_none(),
        move || hilog::kill_app((pid > 0).then_some(pid)),
    ));
    actions.push(FloatingMenuItem::action(
        Some(Lucide::Eraser),
        nsh_core::t!("panels.hilog_clear"),
        None,
        false,
        store::clear_hilog,
    ));
    actions.push(FloatingMenuItem::action(
        Some(Lucide::Download),
        nsh_core::t!("device_tools.export"),
        None,
        false,
        hilog::export,
    ));
    actions
}

fn format_menu() -> impl IntoElement {
    icon_menu(Lucide::Columns3, "hilog.view_format", 24.)
        .child(icon_menu_action(
            Some(Lucide::LayoutList),
            tr("hilog.format_standard"),
            None,
            || filters().update(|f| f.format = hilog::ViewFormat::standard()),
        ))
        .child(icon_menu_action(
            Some(Lucide::Rows2),
            tr("hilog.format_compact"),
            None,
            || filters().update(|f| f.format = hilog::ViewFormat::compact()),
        ))
        .child(menu_divider())
        .child(icon_menu_check_action(
            || filters().with(|f| f.format.show_timestamp),
            tr("hilog.col_timestamp"),
            || filters().update(|f| f.format.show_timestamp = !f.format.show_timestamp),
        ))
        .child(icon_menu_check_action(
            || filters().with(|f| f.format.show_level),
            tr("hilog.col_level"),
            || filters().update(|f| f.format.show_level = !f.format.show_level),
        ))
        .child(icon_menu_check_action(
            || filters().with(|f| f.format.show_pid),
            tr("hilog.col_pid"),
            || filters().update(|f| f.format.show_pid = !f.format.show_pid),
        ))
        .child(icon_menu_check_action(
            || filters().with(|f| f.format.show_tid),
            tr("hilog.col_tid"),
            || filters().update(|f| f.format.show_tid = !f.format.show_tid),
        ))
        .child(icon_menu_check_action(
            || filters().with(|f| f.format.show_domain),
            tr("device_tools.domain"),
            || filters().update(|f| f.format.show_domain = !f.format.show_domain),
        ))
        .child(icon_menu_check_action(
            || filters().with(|f| f.format.show_tag),
            tr("device_tools.tag"),
            || filters().update(|f| f.format.show_tag = !f.format.show_tag),
        ))
}

fn json_tree(key: Option<String>, value: serde_json::Value, depth: usize) -> AnyElement {
    use serde_json::Value;
    let pad = px(depth as f32 * 14.);
    match value {
        Value::Object(map) => {
            let open = signal(depth < 2);
            let count = map.len();
            let header_label = match key {
                Some(k) => format!("{k}: {{{count}}}"),
                None => format!("{{{count}}}"),
            };
            view()
                .w_full()
                .pl(pad)
                .flex_col()
                .child(
                    crate::controls::button()
                        .w_full()
                        .justify_start()
                        .px_1()
                        .py_0p5()
                        .on_press(move || open.set(!open.get()))
                        .child(
                            text(SharedString::from(header_label))
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        ),
                )
                .child(when(
                    move || open.get(),
                    move || {
                        let mut children = view().w_full().flex_col();
                        for (k, v) in map.clone() {
                            children = children.child(json_tree(Some(k), v, depth + 1));
                        }
                        children
                    },
                ))
                .into_element()
        }
        Value::Array(items) => {
            let open = signal(depth < 2);
            let count = items.len();
            let header_label = match key {
                Some(k) => format!("{k}: [{count}]"),
                None => format!("[{count}]"),
            };
            view()
                .w_full()
                .pl(pad)
                .flex_col()
                .child(
                    crate::controls::button()
                        .w_full()
                        .justify_start()
                        .px_1()
                        .py_0p5()
                        .on_press(move || open.set(!open.get()))
                        .child(
                            text(SharedString::from(header_label))
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        ),
                )
                .child(when(
                    move || open.get(),
                    move || {
                        let mut children = view().w_full().flex_col();
                        for (i, v) in items.clone().into_iter().enumerate() {
                            children =
                                children.child(json_tree(Some(format!("[{i}]")), v, depth + 1));
                        }
                        children
                    },
                ))
                .into_element()
        }
        leaf => {
            let line = match key {
                Some(k) => format!("{k}: {leaf}"),
                None => leaf.to_string(),
            };
            text(SharedString::from(line))
                .pl(pad)
                .py_0p5()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
                .into_element()
        }
    }
}

fn json_modal() -> impl IntoElement {
    when(
        || filters().with(|f| f.json_modal.is_some()),
        || {
            let Some(modal) = filters().with_untracked(|f| f.json_modal.clone()) else {
                return view().into_element();
            };
            crate::modals::dismiss_on_escape(hilog::close_json);
            let copy_text = modal.pretty.clone();
            let title = modal.title.clone();
            modal_backdrop(
                SharedString::from(title.clone()),
                modal_shell(680.)
                    .test_id("hilog.json-modal")
                    .h(px(460.))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(SharedString::from(title))
                                    .flex_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(14.)),
                            )
                            .child(secondary_button(tr("menu.copy"), move || {
                                store::copy_text_to_clipboard("JSON", copy_text.clone())
                            }))
                            .child(primary_button(tr("modals.close"), hilog::close_json)),
                    )
                    .child(
                        scroll()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .p_2()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(|| theme().border)
                            .bg(|| theme().card)
                            .child(json_tree(None, modal.value, 0)),
                    ),
            )
            .into_element()
        },
    )
}

fn diff_modal() -> impl IntoElement {
    when(
        || filters().with(|f| f.diff_modal.is_some()),
        || {
            let Some(modal) = filters().with_untracked(|f| f.diff_modal.clone()) else {
                return view().into_element();
            };
            crate::modals::dismiss_on_escape(hilog::close_diff);
            let same = modal.clipboard == modal.selection;
            modal_backdrop(
                tr("hilog.compare_clipboard"),
                modal_shell(720.)
                    .test_id("hilog.diff-modal")
                    .h(px(420.))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(tr("hilog.compare_clipboard"))
                                    .flex_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(14.)),
                            )
                            .child(primary_button(tr("modals.close"), hilog::close_diff)),
                    )
                    .child(when(
                        move || same,
                        || {
                            text(tr("hilog.diff_identical"))
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground)
                        },
                    ))
                    .child(
                        view()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .flex_row()
                            .gap_2()
                            .child(
                                scroll()
                                    .flex_1()
                                    .h_full()
                                    .p_2()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(|| theme().border)
                                    .child(
                                        text(SharedString::from(modal.clipboard))
                                            .text_size(px(12.))
                                            .text_color(|| theme().foreground),
                                    ),
                            )
                            .child(
                                scroll()
                                    .flex_1()
                                    .h_full()
                                    .p_2()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(|| theme().border)
                                    .child(
                                        text(SharedString::from(modal.selection))
                                            .text_size(px(12.))
                                            .text_color(|| theme().foreground),
                                    ),
                            ),
                    ),
            )
            .into_element()
        },
    )
}

pub fn hilog_panel() -> impl IntoElement {
    let _poll = set_interval(Duration::from_secs(1), hilog::poll);
    let entries = hilog::entries();
    let lines = computed(move || entries.with(|v| v.iter().map(display).collect::<Vec<_>>()));
    let query = element_ref();
    let controls = console::Controls::new()
        .prefix("hilog")
        .external_search(query);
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
        .on_layout(move |b: &Bounds<Points>| narrow.set(b.size.width.0 < 840.))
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
                            .disabled(|| {
                                filters().with(|f| f.busy)
                                    || (!store::hilog_running() && store::hilog_device().is_none())
                            })
                            .h(px(26.)),
                        )
                        .child(device_picker(narrow))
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
                            icon_button(
                                Lucide::Pause,
                                || {
                                    tr(if filters().with(|f| f.paused) {
                                        "hilog.resume_output"
                                    } else {
                                        "hilog.pause_output"
                                    })()
                                },
                                || filters().with(|f| f.paused),
                                hilog::toggle_pause,
                            )
                            .test_id("hilog.pause")
                            .size(px(24.)),
                        )
                        .child(
                            icon_button(
                                Lucide::OctagonX,
                                tr("hilog.kill_app"),
                                || false,
                                || hilog::kill_app(None),
                            )
                            .test_id("hilog.kill")
                            .disabled(|| store::hilog_device().is_none())
                            .size(px(24.)),
                        )
                        .child(
                            icon_button(
                                Lucide::Eraser,
                                tr("panels.hilog_clear"),
                                || false,
                                store::clear_hilog,
                            )
                            .test_id("hilog.clear")
                            .size(px(24.)),
                        )
                        .child(format_menu())
                        .child(console::view_controls(controls)),
                )
                .child(view().flex_1())
                .child(
                    text_field()
                        .h(px(26.))
                        .flex_1()
                        .min_w(px(116.0))
                        .max_w(px(210.0))
                        .test_id("hilog.query")
                        .element_ref(&query)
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
                .children(
                    [
                        "tag:",
                        "-tag:",
                        "domain:",
                        "pid:",
                        "level:error",
                        "package:mine",
                    ]
                    .into_iter()
                    .map(|hint| {
                        scope_chip(hint, || false, move || hilog::append_filter_token(hint))
                            .px_1p5()
                            .h(px(22.))
                    }),
                ),
        )
        .child(when(
            || hilog::error_message().is_some(),
            || super::error_banner(|| hilog::error_message().unwrap_or_default().into()),
        ))
        .child(when(
            move || entries.with(Vec::is_empty) && hilog::error_message().is_none(),
            || {
                text(|| tr(hilog::empty_hint())())
                    .px_2()
                    .py_1()
                    .text_size(px(12.5))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(console::output_with(
            lines,
            controls,
            move |index| {
                entries.with(|v| {
                    v.get(index)
                        .map_or_else(|| theme().foreground, |e| level_color(e.level))
                })
            },
            move |index| index.map_or_else(Vec::new, |i| line_actions(entries, i)),
        ))
        .child(json_modal())
        .child(diff_modal())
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
