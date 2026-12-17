//! 右侧辅助栏：Profiler 性能采样与设备 FaultLog 异常日志面板。
//!
//! 严格遵守 `AGENTS.md` 模块边界约定：
//! - 仅通过 `crate::services::app_services().profiler` / `.device` 与 `crate::store` 调度采样及日志拉取；
//! - 支持 CPU / Heap / Trace 采样切换、`.cpuprofile` 导入解析、热点排行进度条与 FaultLog 展开查看。

use std::fs;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsh_base::{button, theme};
use nsh_core::LineHeight;
use nsh_core::file_dialog::{FileFilter, OpenDialog};
use nsh_core::prelude::*;
use open_deveco_core::{DeviceState, FaultLogSummary, ProfileReport, ProfileSampleKind};

use crate::controls::{
    badge_pill, empty_state_card, lucide_icon, primary_icon_button, progress_bar, scope_chip,
    secondary_icon_button, section_header, version_badge,
};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

use super::{error_banner, hash_str};

type FaultLogOutcome = Result<Vec<FaultLogSummary>, String>;

#[derive(Clone)]
struct ProfilerPanelState {
    kind: ProfileSampleKind,
    capturing: bool,
    report: Option<ProfileReport>,
    error: Option<SharedString>,
    faultlogs: Vec<FaultLogSummary>,
    faultlogs_busy: bool,
    faultlogs_error: Option<SharedString>,
    expanded_faultlog: Option<usize>,
    faultlog_rx: Arc<Mutex<Option<Receiver<FaultLogOutcome>>>>,
}

impl Default for ProfilerPanelState {
    fn default() -> Self {
        Self {
            kind: ProfileSampleKind::Cpu,
            capturing: false,
            report: None,
            error: None,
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

fn profiler_kind() -> ProfileSampleKind {
    profiler_state().with(|s| s.kind)
}

fn set_profiler_kind(kind: ProfileSampleKind) {
    profiler_state().update(|s| s.kind = kind);
}

fn profiler_capturing() -> bool {
    profiler_state().with(|s| s.capturing)
}

fn profiler_report() -> Option<ProfileReport> {
    profiler_state().with(|s| s.report.clone())
}

fn profiler_error() -> Option<SharedString> {
    profiler_state().with(|s| s.error.clone())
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

fn active_device_id_or_local() -> String {
    store::selected_device_id()
        .or_else(|| {
            store::devices()
                .into_iter()
                .find(|d| d.state == DeviceState::Online)
                .map(|d| d.id)
        })
        .unwrap_or_else(|| "local".to_owned())
}

fn toggle_profiler_capture() {
    let services = app_services();
    let device_id = active_device_id_or_local();
    let (capturing, kind) = profiler_state().with_untracked(|s| (s.capturing, s.kind));

    if capturing {
        match services.profiler.stop_capture(&device_id) {
            Ok(()) => {
                let report = services.profiler.latest_report();
                let summary_note = report
                    .as_ref()
                    .map(|r| r.summary.clone())
                    .unwrap_or_else(|| "Profiler capture stopped".to_owned());
                profiler_state().update(|s| {
                    s.capturing = false;
                    s.error = None;
                    if let Some(rep) = report {
                        s.report = Some(rep);
                    }
                });
                store::push_workspace_log(format!("[profiler] {summary_note}"));
                store::set_status_custom(summary_note);
            }
            Err(err) => {
                let msg = err.to_string();
                profiler_state().update(|s| {
                    s.capturing = false;
                    s.error = Some(msg.clone().into());
                });
                store::push_workspace_log(format!("[profiler] Stop capture failed: {msg}"));
            }
        }
    } else {
        match services.profiler.start_capture(&device_id, kind) {
            Ok(()) => {
                profiler_state().update(|s| {
                    s.capturing = true;
                    s.error = None;
                });
                let msg = format!("[profiler] Started {kind:?} capture on {device_id}");
                store::push_workspace_log(msg.clone());
                store::set_status_custom(msg);
            }
            Err(err) => {
                let msg = err.to_string();
                profiler_state().update(|s| {
                    s.capturing = false;
                    s.error = Some(msg.clone().into());
                });
                store::push_workspace_log(format!("[profiler] Start capture failed: {msg}"));
            }
        }
    }
}

fn import_cpuprofile_dialog() {
    spawn(async move {
        let picked = pick_paths(
            OpenDialog::files()
                .title(nsh_core::t!("panels.profiler_import"))
                .button_label(nsh_core::t!("modals.ok"))
                .filter(FileFilter::new("CPU Profile", ["cpuprofile", "json"])),
        )
        .await;

        match picked {
            Ok(Some(paths)) => {
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                match fs::read_to_string(&path) {
                    Ok(raw) => match app_services().profiler.parse_cpuprofile(&raw) {
                        Ok(report) => {
                            let summary = report.summary.clone();
                            profiler_state().update(|s| {
                                s.report = Some(report);
                                s.error = None;
                            });
                            store::push_workspace_log(format!(
                                "[profiler] Imported {}: {summary}",
                                path.display()
                            ));
                            store::set_status_custom(summary);
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            profiler_state().update(|s| s.error = Some(msg.clone().into()));
                            store::push_workspace_log(format!("[profiler] Parse failed: {msg}"));
                        }
                    },
                    Err(err) => {
                        let msg = err.to_string();
                        profiler_state().update(|s| s.error = Some(msg.clone().into()));
                        store::push_workspace_log(format!(
                            "[profiler] Failed to read {}: {msg}",
                            path.display()
                        ));
                    }
                }
            }
            Ok(None) => {}
            Err(err) => {
                profiler_state().update(|s| s.error = Some(err.into()));
            }
        }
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

/// 渲染右侧辅助栏「Profiler」面板（采样切换、采集控制、`.cpuprofile` 导入、热点进度条与 FaultLog 查看）。
pub fn profiler_body() -> impl IntoElement {
    poll_faultlog_channel();
    let _poll = set_interval(Duration::from_millis(80), poll_faultlog_channel);

    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_3()
        .child(section_header(
            tr("panels.profiler_title"),
            Some(
                when(profiler_capturing, || {
                    view()
                        .accessible(true)
                        .label(tr("panels.profiler_recording"))
                        .tooltip(nsh_base::tooltip().child(text(tr("panels.profiler_recording"))))
                        .child(lucide_icon(Lucide::Disc, 16.0, || {
                            color(theme().destructive)
                        }))
                })
                .otherwise(|| {
                    version_badge(move || match profiler_kind() {
                        ProfileSampleKind::Cpu => "CPU",
                        ProfileSampleKind::Heap => "Heap",
                        ProfileSampleKind::Trace => "Trace",
                    })
                })
                .into_element(),
            ),
        ))
        // 采样类型切换胶囊（CPU / Heap / Trace）
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(scope_chip(
                    "CPU",
                    move || profiler_kind() == ProfileSampleKind::Cpu,
                    || set_profiler_kind(ProfileSampleKind::Cpu),
                ))
                .child(scope_chip(
                    "Heap",
                    move || profiler_kind() == ProfileSampleKind::Heap,
                    || set_profiler_kind(ProfileSampleKind::Heap),
                ))
                .child(scope_chip(
                    "Trace",
                    move || profiler_kind() == ProfileSampleKind::Trace,
                    || set_profiler_kind(ProfileSampleKind::Trace),
                )),
        )
        // 操作按钮栏：采集启停 / 导入 .cpuprofile / 拉取 FaultLog
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    when(profiler_capturing, || {
                        primary_icon_button(
                            Lucide::Square,
                            tr("panels.profiler_stop"),
                            toggle_profiler_capture,
                        )
                    })
                    .otherwise(|| {
                        primary_icon_button(
                            Lucide::Activity,
                            tr("panels.capture_cpu"),
                            toggle_profiler_capture,
                        )
                    }),
                )
                .child(secondary_icon_button(
                    Lucide::Upload,
                    tr("panels.profiler_import"),
                    import_cpuprofile_dialog,
                ))
                .child(secondary_icon_button(
                    || {
                        if faultlogs_busy() {
                            Lucide::LoaderCircle
                        } else {
                            Lucide::Bug
                        }
                    },
                    tr("panels.profiler_faultlog"),
                    trigger_pull_faultlogs,
                )),
        )
        .child(when(
            move || profiler_error().is_some(),
            || error_banner(move || profiler_error().unwrap_or_default()),
        ))
        // 报告摘要与热点排行
        .child(when(
            move || profiler_report().is_none(),
            || {
                empty_state_card(
                    Lucide::Gauge,
                    tr("panels.profiler_title"),
                    tr("panels.profiler_no_report"),
                )
            },
        ))
        .child(when(
            move || profiler_report().is_some(),
            profiler_report_section,
        ))
        // 设备 FaultLog 列表
        .child(faultlog_section())
}

fn profiler_report_section() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2p5()
        // 耗时与内存摘要卡片
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .gap_2()
                .child(metric_card(
                    Lucide::Clock,
                    "Duration",
                    move || -> SharedString {
                        profiler_report()
                            .map(|r| format!("{} ms", r.duration_ms))
                            .unwrap_or_else(|| "0 ms".to_owned())
                            .into()
                    },
                ))
                .child(metric_card(
                    Lucide::MemoryStick,
                    "Memory",
                    move || -> SharedString {
                        profiler_report()
                            .map(|r| format!("{:.1} MB", r.memory_mb))
                            .unwrap_or_else(|| "0.0 MB".to_owned())
                            .into()
                    },
                )),
        )
        .child(when(
            move || profiler_report().is_some_and(|r| !r.summary.is_empty()),
            || {
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .p_2()
                    .rounded(move || theme().radius)
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text(move || {
                            profiler_report()
                                .map(|r| r.summary)
                                .unwrap_or_default()
                        })
                        .w_full()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        // 热点排行
        .child(section_header(
            tr("panels.profiler_hotspots"),
            Some(
                version_badge(move || -> SharedString {
                    profiler_report()
                        .map(|r| format!("{}", r.hotspots.len()))
                        .unwrap_or_else(|| "0".to_owned())
                        .into()
                })
                .into_element(),
            ),
        ))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .gap_1p5()
                .child(each(
                    move || {
                        profiler_report()
                            .map(|r| {
                                r.hotspots
                                    .into_iter()
                                    .take(30)
                                    .enumerate()
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default()
                    },
                    |(idx, h)| {
                        format!(
                            "{idx}:{}:{}:{:.2}:{:.2}:{:.2}",
                            h.symbol, h.module_name, h.self_ms, h.total_ms, h.percent
                        )
                    },
                    |item, _| {
                        let (_, hotspot) = item.get_untracked();
                        let pct = hotspot.percent;
                        let metrics_line = format!(
                            "self {:.2} ms · total {:.2} ms · {:.1}%",
                            hotspot.self_ms, hotspot.total_ms, hotspot.percent
                        );
                        let bar_color = if pct >= 50.0 {
                            AdaptiveColor::from(hsla(0.0, 0.72, 0.50, 1.0))
                        } else if pct >= 20.0 {
                            AdaptiveColor::from(hsla(0.10, 0.80, 0.52, 1.0))
                        } else {
                            AdaptiveColor::from(hsla(0.60, 0.74, 0.56, 1.0))
                        };

                        view()
                            .w_full()
                            .min_w(px(0.0))
                            .p_2()
                            .rounded(move || theme().radius)
                            .bg(move || theme().background)
                            .border_1()
                            .border_color(move || theme().border)
                            .flex_col()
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
                                        text(hotspot.symbol)
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_size(px(12.0))
                                            .line_height(LineHeight::Normal)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(format!("{pct:.1}%"))
                                            .text_size(px(11.0))
                                            .line_height(LineHeight::Normal)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().ring),
                                    ),
                            )
                            .when(!hotspot.module_name.is_empty(), |v| {
                                v.child(
                                    text(hotspot.module_name)
                                        .w_full()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(px(10.5))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().muted_foreground),
                                )
                            })
                            .child(progress_bar(move || pct, bar_color))
                            .child(
                                text(metrics_line)
                                    .w_full()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(10.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground),
                            )
                    },
                )),
        )
}

fn metric_card(
    icon: Lucide,
    label: &'static str,
    value: impl Fn() -> SharedString + 'static,
) -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(0.0))
        .p_2p5()
        .rounded(move || theme().radius)
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().border)
        .flex_col()
        .gap_1()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(lucide_icon(icon, 12.0, move || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(label)
                        .text_size(px(11.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            text(value)
                .truncate()
                .text_size(px(14.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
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
                    .child(text(move || format!("active={:?}", profiler_kind())))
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
        app.wait_for("导入 .cpuprofile")?;
        app.wait_for("拉取 FaultLog")?;
        app.wait_for("active=Cpu")?;

        app.press("Heap")?;
        app.wait_for("active=Heap")?;
        app.press("Trace")?;
        app.wait_for("active=Trace")?;
        app.press("CPU")?;
        app.wait_for("active=Cpu")?;
        Ok(())
    }
}
