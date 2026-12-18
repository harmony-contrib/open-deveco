//! 底部工具窗口：Profiler 性能采样与设备 FaultLog 异常日志面板。
//!
//! 严格遵守 `AGENTS.md` 模块边界约定：
//! - 仅通过 `crate::services::app_services().profiler` / `.device` 与 `crate::store` 调度采样及日志拉取；
mod analysis;

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsh_base::{button, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::{DeviceState, FaultLogSummary};

use crate::controls::{
    badge_pill, lucide_icon, secondary_icon_button, section_header, version_badge,
};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

use super::{error_banner, hash_str};

type FaultLogOutcome = Result<Vec<FaultLogSummary>, String>;

#[derive(Clone)]
struct ProfilerPanelState {
    faultlogs: Vec<FaultLogSummary>,
    faultlogs_busy: bool,
    faultlogs_error: Option<SharedString>,
    expanded_faultlog: Option<usize>,
    faultlog_rx: Arc<Mutex<Option<Receiver<FaultLogOutcome>>>>,
}

impl Default for ProfilerPanelState {
    fn default() -> Self {
        Self {
            faultlogs: Vec::new(),
            faultlogs_busy: false,
            faultlogs_error: None,
            expanded_faultlog: None,
            faultlog_rx: Arc::new(Mutex::new(None)),
        }
    }
}

fn profiler_state() -> Signal<ProfilerPanelState> {
    global::<ProfilerPanelState>()
}

fn faultlogs() -> Vec<FaultLogSummary> {
    profiler_state().with(|s| s.faultlogs.clone())
}

fn faultlogs_busy() -> bool {
    profiler_state().with(|s| s.faultlogs_busy)
}

fn faultlogs_error() -> Option<SharedString> {
    profiler_state().with(|s| s.faultlogs_error.clone())
}

fn expanded_faultlog() -> Option<usize> {
    profiler_state().with(|s| s.expanded_faultlog)
}

fn toggle_faultlog_expanded(idx: usize) {
    profiler_state().update(|s| {
        s.expanded_faultlog = if s.expanded_faultlog == Some(idx) {
            None
        } else {
            Some(idx)
        };
    });
}

fn trigger_pull_faultlogs() {
    if faultlogs_busy() {
        return;
    }
    let services = app_services();
    let toolchain = store::current_toolchain();
    let device_id = store::selected_device_id()
        .or_else(|| {
            store::devices()
                .into_iter()
                .find(|d| d.state == DeviceState::Online)
                .map(|d| d.id)
        })
        .unwrap_or_default();

    profiler_state().update(|s| {
        s.faultlogs_busy = true;
        s.faultlogs_error = None;
    });

    let (tx, rx) = mpsc::channel();
    let rx_slot = profiler_state().with_untracked(|s| s.faultlog_rx.clone());
    *rx_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);

    std::thread::spawn(move || {
        services.device.configure_toolchain(&toolchain);
        let res = services
            .device
            .pull_fault_logs(&device_id, 10)
            .map_err(|e| e.to_string());
        let _ = tx.send(res);
    });
}

fn poll_faultlog_channel() {
    let rx_slot = profiler_state().with_untracked(|s| s.faultlog_rx.clone());
    let outcome = {
        let mut guard = rx_slot.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rx) = guard.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(res) => {
                *guard = None;
                Some(res)
            }
            Err(TryRecvError::Disconnected) => {
                *guard = None;
                profiler_state().update(|s| s.faultlogs_busy = false);
                return;
            }
            Err(TryRecvError::Empty) => return,
        }
    };

    if let Some(res) = outcome {
        match res {
            Ok(logs) => {
                let count = logs.len();
                profiler_state().update(|s| {
                    s.faultlogs_busy = false;
                    s.faultlogs_error = None;
                    s.expanded_faultlog = (!logs.is_empty()).then_some(0);
                    s.faultlogs = logs;
                });
                let msg = format!("[faultlog] Pulled {count} FaultLog record(s)");
                store::push_workspace_log(msg.clone());
                store::set_status_custom(msg);
            }
            Err(err) => {
                profiler_state().update(|s| {
                    s.faultlogs_busy = false;
                    s.faultlogs_error = Some(err.clone().into());
                });
                store::push_workspace_log(format!("[faultlog] Pull failed: {err}"));
            }
        }
    }
}

pub fn profiler_body() -> impl IntoElement {
    poll_faultlog_channel();
    let _poll = set_interval(Duration::from_millis(80), poll_faultlog_channel);
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_3()
        .child(analysis::body())
        .child(
            secondary_icon_button(
                || {
                    if faultlogs_busy() {
                        Lucide::LoaderCircle
                    } else {
                        Lucide::Bug
                    }
                },
                tr("panels.profiler_faultlog"),
                trigger_pull_faultlogs,
            )
            .disabled(faultlogs_busy),
        )
        .child(faultlog_section())
}

fn faultlog_section() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2()
        .child(section_header(
            tr("panels.profiler_faultlogs_title"),
            Some(
                version_badge(move || SharedString::from(format!("{}", faultlogs().len())))
                    .into_element(),
            ),
        ))
        .child(when(
            move || faultlogs_error().is_some(),
            || error_banner(move || faultlogs_error().unwrap_or_default()),
        ))
        .child(when(
            move || faultlogs().is_empty(),
            || {
                view()
                    .w_full()
                    .p_2p5()
                    .rounded(move || theme().radius)
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text(tr("panels.profiler_desc"))
                            .w_full()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .gap_1p5()
                .child(each(
                    move || faultlogs().into_iter().enumerate().collect::<Vec<_>>(),
                    |(idx, f)| {
                        format!(
                            "{idx}:{}:{}:{}:{}:{}",
                            f.name,
                            f.kind,
                            f.timestamp,
                            f.summary,
                            hash_str(&f.raw_excerpt)
                        )
                    },
                    |item, _| {
                        let (idx, entry) = item.get_untracked();
                        let expanded = move || expanded_faultlog() == Some(idx);
                        let kind_lower = entry.kind.to_ascii_lowercase();
                        let kind_color = if kind_lower.contains("crash") {
                            theme().destructive
                        } else if kind_lower.contains("freeze") {
                            crate::theme::WARNING
                        } else {
                            theme().muted_foreground
                        };
                        let kind_text = if entry.kind.is_empty() {
                            "faultlog".to_owned()
                        } else {
                            entry.kind.clone()
                        };
                        let excerpt = entry.raw_excerpt.clone();

                        view()
                            .w_full()
                            .min_w(px(0.0))
                            .flex_col()
                            .gap_1()
                            .child(
                                button()
                                    .on_press(move || toggle_faultlog_expanded(idx))
                                    .w_full()
                                    .min_w(px(0.0))
                                    .p_2()
                                    .rounded(move || theme().radius)
                                    .bg(move || theme().background)
                                    .border_1()
                                    .border_color(move || {
                                        if expanded() {
                                            theme().ring
                                        } else {
                                            theme().border
                                        }
                                    })
                                    .hover(|s| s.bg(move || theme().accent))
                                    .flex_col()
                                    .items_start()
                                    .gap_1()
                                    .child(
                                        view()
                                            .w_full()
                                            .min_w(px(0.0))
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_1p5()
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(badge_pill(kind_text, move || {
                                                        kind_color
                                                    }))
                                                    .when(!entry.timestamp.is_empty(), |v| {
                                                        v.child(
                                                            text(entry.timestamp)
                                                                .text_size(px(10.5))
                                                                .line_height(LineHeight::Normal)
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                        )
                                                    }),
                                            )
                                            .child(lucide_icon(
                                                move || {
                                                    if expanded() {
                                                        Lucide::ChevronDown
                                                    } else {
                                                        Lucide::ChevronRight
                                                    }
                                                },
                                                12.5,
                                                move || color(theme().muted_foreground),
                                            )),
                                    )
                                    .child(
                                        text(entry.name)
                                            .w_full()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_size(px(11.5))
                                            .line_height(LineHeight::Normal)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(entry.summary)
                                            .w_full()
                                            .min_w(px(0.0))
                                            .text_size(px(11.0))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().muted_foreground),
                                    ),
                            )
                            .child(when(expanded, move || {
                                let excerpt_text = if excerpt.trim().is_empty() {
                                    "(no raw excerpt)".to_owned()
                                } else {
                                    excerpt.clone()
                                };
                                view()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .p_2()
                                    .rounded(move || theme().radius)
                                    .bg(move || theme().muted)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .selectable(true)
                                    .child(
                                        text(excerpt_text)
                                            .w_full()
                                            .min_w(px(0.0))
                                            .text_size(px(10.5))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().foreground),
                                    )
                            }))
                    },
                )),
        )
}

#[cfg(test)]
mod tests {
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;

    use super::*;
    use crate::i18n::LanguageOption;

    #[component]
    fn ProfilerPanelHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        scroll()
            .w(px(320.0))
            .h_full()
            .bg(move || theme().card)
            .child(
                view()
                    .w_full()
                    .p_3()
                    .flex_col()
                    .child(text(move || {
                        format!("active={:?}", analysis::profiler_kind())
                    }))
                    .child(profiler_body()),
            )
    }

    #[test]
    fn profiler_panel_renders_and_switches_sample_kinds_in_headless() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(360.0), Points(640.0)),
            ..EngineConfig::new(Root::of::<ProfilerPanelHarness>())
        })
        .expect("headless profiler panel should start");

        app.wait_for("采集 CPU")?;
        app.wait_for("导入文件…")?;
        app.wait_for("拉取 FaultLog")?;
        app.wait_for("active=Cpu")?;

        app.press("Heap")?;
        app.wait_for("active=Heap")?;
        app.wait_for("抓取快照")?;
        app.press("内存")?;
        app.wait_for("active=Memory")?;
        app.press("帧分析")?;
        app.wait_for("active=Frame")?;
        app.press("应用启动")?;
        app.wait_for("active=Launch")?;
        app.press("网络")?;
        app.wait_for("active=Network")?;
        app.press("原生 CPU")?;
        app.wait_for("active=NativeCpu")?;
        app.press("Trace")?;
        app.wait_for("active=Trace")?;
        app.press("CPU")?;
        app.wait_for("active=Cpu")?;
        Ok(())
    }
}
