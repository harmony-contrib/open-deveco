//! 底部面板：HiLog 实时设备日志与级别/关键字过滤。

mod menus;
use super::console;
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{DeviceState, HiLogLevel};

use crate::controls::{
    FloatingMenuItem, config_menu, icon_button, icon_menu, icon_menu_action,
    icon_menu_check_action, icon_menu_radio_action, menu_divider, modal_backdrop, modal_shell,
    primary_button, scope_chip, secondary_button, secondary_icon_button, text_field,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::{self, hilog};
#[cfg(test)]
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
                        icon_menu_radio_action(
                            move || selected.with(|target| target.as_ref() == Some(&id)),
                            label,
                            move || store::select_hilog_device(d.id.clone()),
                        )
                        .disabled(|| hilog::with(|f| f.busy))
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

fn level_color(level: HiLogLevel) -> AdaptiveColor {
    crate::theme::role(match level {
        HiLogLevel::Fatal => "hilog-fatal",
        HiLogLevel::Error => "hilog-error",
        HiLogLevel::Warn => "hilog-warn",
        HiLogLevel::Info => "hilog-info",
        HiLogLevel::Debug => "hilog-debug",
    })
}

pub(crate) fn tabs(primary: Signal<bool>) -> impl IntoElement {
    let titles = computed(hilog::tabs);
    let active = computed(hilog::selected);
    view()
        .flex_row()
        .items_center()
        .child(each(
            move || titles.get(),
            |t| t.0,
            move |t, _| {
                let id = t.with_untracked(|t| t.0);
                let selected = move || primary.get() && active.get() == id;
                let label = move || {
                    t.with(|(_, device, running)| {
                        let name = tr("tabs.hilog")();
                        let state = if *running { "● " } else { "" };
                        match device {
                            Some(value) if id != 1 => {
                                format!("{state}{name} {id} · {value}").into()
                            }
                            Some(value) => format!("{state}{name} · {value}").into(),
                            None if id != 1 => format!("{name} {id}").into(),
                            None => name,
                        }
                    })
                };
                view()
                    .flex_row()
                    .items_center()
                    .h(px(32.))
                    .border_b(px(2.))
                    .border_color(move || {
                        if selected() {
                            theme().ring
                        } else {
                            AdaptiveColor::TRANSPARENT
                        }
                    })
                    .child(
                        crate::controls::button()
                            .test_id(&format!("hilog.tab.{id}"))
                            .accessibility_label(label)
                            .selected(selected)
                            .h(px(30.))
                            .px_2()
                            .justify_center()
                            .max_w(px(232.))
                            .cursor_pointer()
                            .hover(|s| s.bg(|| theme().foreground.opacity(0.05)))
                            .on_press(move || {
                                hilog::select(id);
                                primary.set(true);
                            })
                            .child(text(label).truncate().text_size(px(13.))),
                    )
                    .child(when(
                        move || titles.with(|v| v.len() > 1) || t.with(|t| t.1.is_some()),
                        move || {
                            icon_button(
                                Lucide::X,
                                tr("hilog_sessions.close"),
                                || false,
                                move || hilog::close(id),
                            )
                            .test_id(&format!("hilog.close.{id}"))
                            .size(px(20.))
                        },
                    ))
            },
        ))
        .child(
            icon_button(
                Lucide::Plus,
                tr("hilog_sessions.add"),
                || false,
                move || {
                    hilog::add();
                    primary.set(true);
                },
            )
            .test_id("hilog.add")
            .size(px(24.)),
        )
}

fn format_menu() -> impl IntoElement {
    icon_menu(Lucide::Columns3, "hilog.view_format", 24.)
        .child(icon_menu_action(
            Some(Lucide::LayoutList),
            tr("hilog.format_standard"),
            None,
            || hilog::set_format(|f| *f = hilog::ViewFormat::standard()),
        ))
        .child(icon_menu_action(
            Some(Lucide::Rows2),
            tr("hilog.format_compact"),
            None,
            || hilog::set_format(|f| *f = hilog::ViewFormat::compact()),
        ))
        .child(menu_divider())
        .child(icon_menu_check_action(
            || hilog::with(|f| f.format.clone().unwrap_or_default().show_timestamp),
            tr("hilog.col_timestamp"),
            || hilog::set_format(|f| f.show_timestamp = !f.show_timestamp),
        ))
        .child(icon_menu_check_action(
            || hilog::with(|f| f.format.clone().unwrap_or_default().show_level),
            tr("hilog.col_level"),
            || hilog::set_format(|f| f.show_level = !f.show_level),
        ))
        .child(icon_menu_check_action(
            || hilog::with(|f| f.format.clone().unwrap_or_default().show_pid),
            tr("hilog.col_pid"),
            || hilog::set_format(|f| f.show_pid = !f.show_pid),
        ))
        .child(icon_menu_check_action(
            || hilog::with(|f| f.format.clone().unwrap_or_default().show_tid),
            tr("hilog.col_tid"),
            || hilog::set_format(|f| f.show_tid = !f.show_tid),
        ))
        .child(icon_menu_check_action(
            || hilog::with(|f| f.format.clone().unwrap_or_default().show_domain),
            tr("device_tools.domain"),
            || hilog::set_format(|f| f.show_domain = !f.show_domain),
        ))
        .child(icon_menu_check_action(
            || hilog::with(|f| f.format.clone().unwrap_or_default().show_tag),
            tr("device_tools.tag"),
            || hilog::set_format(|f| f.show_tag = !f.show_tag),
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
        || hilog::with(|f| f.json_modal.is_some()),
        || {
            let Some(modal) = hilog::with(|f| f.json_modal.clone()) else {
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
        || hilog::with(|f| f.diff_modal.is_some()),
        || {
            let Some(modal) = hilog::with(|f| f.diff_modal.clone()) else {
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

fn line_actions(index: usize) -> Vec<FloatingMenuItem> {
    let Some((seq, marked, entry, package, formatted)) = hilog::row(index, |r| {
        let entry = &r.record.entry;
        (
            r.seq,
            r.marked,
            entry.clone(),
            r.package().map(str::to_owned),
            r.json.is_some(),
        )
    }) else {
        return Vec::new();
    };
    let id = hilog::selected();
    let message = &entry.message;
    let tag = entry.tag.clone();
    let domain = entry.domain.clone();
    let pid = entry.pid;
    let regex = hilog::with(|t| t.filters.criteria.regex);
    let selection_text = if entry.raw.is_empty() {
        entry.message.clone()
    } else {
        entry.raw.clone()
    };
    let mut actions = vec![FloatingMenuItem::divider()];
    actions.push(FloatingMenuItem::action(
        Some(Lucide::Star),
        tr(if marked {
            "hilog_sessions.unmark"
        } else {
            "hilog_sessions.mark"
        })(),
        None,
        false,
        move || hilog::bookmark(id, seq),
    ));
    if formatted
        || serde_json::from_str::<serde_json::Value>(message)
            .is_ok_and(|v| v.is_object() || v.is_array())
    {
        actions.push(FloatingMenuItem::action(
            Some(Lucide::Code),
            tr(if formatted {
                "hilog_sessions.original"
            } else {
                "hilog_sessions.json"
            })(),
            None,
            false,
            move || hilog::json(id, seq),
        ));
    }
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
    actions.push(FloatingMenuItem::action(
        Some(Lucide::ListFilter),
        tr("fault.analyze")(),
        None,
        message.is_empty(),
        move || super::faultlog::from_hilog(hilog::stack(id, seq)),
    ));
    if !tag.is_empty() {
        let exclude = tag.clone();
        actions.push(FloatingMenuItem::action(
            Some(Lucide::Funnel),
            tr("context.filter_tag")(),
            None,
            false,
            move || hilog::edit(|f| f.criteria.tag = tag.clone()),
        ));
        actions.push(FloatingMenuItem::action(
            Some(Lucide::Funnel),
            tr("hilog_sessions.exclude")(),
            None,
            regex,
            move || hilog::append_filter_token(&format!("-tag:{exclude}")),
        ));
    }
    if !domain.is_empty() {
        actions.push(FloatingMenuItem::action(
            Some(Lucide::Funnel),
            tr("context.filter_domain")(),
            None,
            false,
            move || hilog::edit(|f| f.criteria.domain = domain.clone()),
        ));
    }
    if pid > 0 {
        actions.push(FloatingMenuItem::action(
            Some(Lucide::Funnel),
            format!("{} (pid:{pid})", nsh_core::t!("hilog.filter_pid")),
            None,
            regex,
            move || hilog::append_filter_token(&format!("pid:{pid}")),
        ));
    }
    actions.push(FloatingMenuItem::divider());
    actions.push(FloatingMenuItem::action(
        Some(Lucide::Pause),
        nsh_core::t!(if hilog::with(|t| t.paused) {
            "hilog.resume_output"
        } else {
            "hilog.pause_output"
        }),
        None,
        false,
        hilog::pause,
    ));
    actions.push(FloatingMenuItem::action(
        Some(Lucide::OctagonX),
        nsh_core::t!("hilog.kill_app"),
        None,
        pid == 0
            || store::hilog_device().is_none()
            || hilog::with(|t| t.archive.is_some())
            || !package.as_ref().is_some_and(|p| p.contains('.')),
        move || {
            if let Some(name) = &package
                && id == hilog::selected()
            {
                hilog::kill_app(pid, name);
            }
        },
    ));
    actions.push(FloatingMenuItem::action(
        Some(Lucide::Eraser),
        tr("panels.hilog_clear")(),
        None,
        false,
        store::clear_hilog,
    ));
    actions.push(FloatingMenuItem::action(
        Some(Lucide::Download),
        tr("device_tools.export")(),
        None,
        false,
        hilog::export,
    ));
    actions
}

pub fn hilog_panel() -> impl IntoElement {
    let selected = computed(hilog::selected);
    dynamic(move || {
        selected.get();
        untracked(content)
    })
}

fn content() -> impl IntoElement {
    let _poll = set_interval(std::time::Duration::from_secs(2), hilog::poll);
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
                            .busy(|| hilog::with(|f| f.busy))
                            .disabled(|| {
                                hilog::with(|f| f.busy || f.archive.is_some())
                                    || (!store::hilog_running() && store::hilog_device().is_none())
                            })
                            .h(px(26.)),
                        )
                        .child(when(
                            || hilog::with(|t| t.archive.is_none()),
                            move || device_picker(narrow),
                        ))
                        .child(
                            icon_button(
                                Lucide::Pause,
                                tr("hilog_sessions.pause"),
                                || hilog::with(|t| t.paused),
                                hilog::pause,
                            )
                            .test_id("hilog.pause")
                            .size(px(24.))
                            .disabled(|| !store::hilog_running()),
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
                            icon_button(
                                Lucide::Eraser,
                                tr("panels.hilog_clear"),
                                || false,
                                store::clear_hilog,
                            )
                            .test_id("hilog.clear")
                            .size(px(24.)),
                        )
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
                        || hilog::with(|f| f.filters.criteria.regex),
                        || hilog::edit(|f| f.criteria.regex = !f.criteria.regex),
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
                    .disabled(move || hilog::count() == 0)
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
                .child(menus::processes())
                .child(
                    text_field()
                        .w(px(130.))
                        .test_id("hilog.domain")
                        .placeholder(tr_string("device_tools.domain"))
                        .value(|| hilog::with(|t| t.filters.criteria.domain.clone()))
                        .on_change(|v: &str| hilog::edit(|f| f.criteria.domain = v.to_string())),
                )
                .child(
                    text_field()
                        .w(px(145.))
                        .test_id("hilog.tag")
                        .placeholder(tr_string("device_tools.tag"))
                        .value(|| hilog::with(|t| t.filters.criteria.tag.clone()))
                        .on_change(|v: &str| hilog::edit(|f| f.criteria.tag = v.to_string())),
                )
                .child(format_menu())
                .child(menus::presets())
                .child(
                    icon_button(
                        Lucide::Star,
                        tr("hilog_sessions.marked"),
                        || hilog::with(|t| t.filters.marked),
                        || hilog::edit(|f| f.marked = !f.marked),
                    )
                    .test_id("hilog.bookmarks")
                    .size(px(24.)),
                )
                .child(when(
                    || hilog::with(|t| t.archive.is_none()),
                    || {
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(menus::acquisition())
                            .child(menus::archives())
                            .child(menus::clear())
                    },
                ))
                .child(when(
                    || hilog::with(|t| t.transfer()),
                    || {
                        crate::controls::secondary_button(
                            tr("modals.cancel"),
                            hilog::cancel_archive,
                        )
                    },
                )),
        )
        .child(when(
            || hilog::error_message().is_some(),
            || super::error_banner(|| hilog::error_message().unwrap_or_default().into()),
        ))
        .child(when(
            move || hilog::count() == 0 && hilog::error_message().is_none(),
            || {
                text(|| tr(hilog::empty_hint())())
                    .px_2()
                    .py_1()
                    .text_size(px(12.5))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(console::hilog_output(
            controls,
            |i| {
                hilog::row(i, |row| level_color(row.record.entry.level))
                    .unwrap_or_else(|| theme().foreground)
            },
            |index| index.map_or_else(Vec::new, line_actions),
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
