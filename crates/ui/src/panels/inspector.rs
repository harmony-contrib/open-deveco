//! 右侧辅助栏：ArkUI Inspector 组件树与属性检查器面板。
//!
//! 严格遵守 `AGENTS.md` 模块边界约定：
//! - 仅通过 `crate::services::app_services().device.dump_ui_layout()` 异步抓取设备 UI 树；
//! - 基于 NSH `v_resizable` / `resizable_panel` 实现上下可拖动分栏（层级树 + 属性检查器）。

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsh_base::{button, input, resizable_panel, theme, v_resizable};
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::{DeviceState, UiInspectorNode};

use crate::controls::{
    badge_pill, empty_state_card, lucide_icon, primary_icon_button, section_header, version_badge,
};
use crate::i18n::{tr, tr_string};
use crate::icons;
use crate::services::app_services;
use crate::store;

use super::error_banner;

type InspectorOutcome = Result<(String, Vec<UiInspectorNode>), String>;

#[derive(Clone)]
struct InspectorPanelState {
    filter: String,
    nodes: Vec<UiInspectorNode>,
    selected_idx: Option<usize>,
    busy: bool,
    error: Option<SharedString>,
    device: Option<String>,
    top_size: Points,
    rx: Arc<Mutex<Option<Receiver<InspectorOutcome>>>>,
}

impl Default for InspectorPanelState {
    fn default() -> Self {
        Self {
            filter: String::new(),
            nodes: Vec::new(),
            selected_idx: None,
            busy: false,
            error: None,
            device: None,
            top_size: px(220.0),
            rx: Arc::new(Mutex::new(None)),
        }
    }
}

fn inspector_state() -> Signal<InspectorPanelState> {
    global::<InspectorPanelState>()
}

fn inspector_filter() -> String {
    inspector_state().with(|s| s.filter.clone())
}

fn set_inspector_filter(next: String) {
    inspector_state().update(|s| s.filter = next);
}

fn inspector_selected_idx() -> Option<usize> {
    inspector_state().with(|s| s.selected_idx)
}

fn set_inspector_selected_idx(idx: usize) {
    inspector_state().update(|s| s.selected_idx = Some(idx));
}

fn inspector_busy() -> bool {
    inspector_state().with(|s| s.busy)
}

fn inspector_error() -> Option<SharedString> {
    inspector_state().with(|s| s.error.clone())
}

fn inspector_total_count() -> usize {
    inspector_state().with(|s| s.nodes.len())
}

fn inspector_device_label() -> Option<String> {
    inspector_state().with(|s| s.device.clone())
}

fn inspector_top_size() -> Points {
    inspector_state().with(|s| s.top_size)
}

fn set_inspector_top_size(size: Points) {
    inspector_state().update(|s| s.top_size = size);
}

fn filtered_inspector_nodes() -> Vec<(usize, UiInspectorNode)> {
    inspector_state().with(|s| filter_inspector_nodes(&s.nodes, &s.filter))
}

fn selected_inspector_node() -> Option<UiInspectorNode> {
    inspector_state().with(|s| {
        s.selected_idx
            .and_then(|idx| s.nodes.get(idx))
            .cloned()
    })
}

fn filter_inspector_nodes(
    nodes: &[UiInspectorNode],
    raw_filter: &str,
) -> Vec<(usize, UiInspectorNode)> {
    let query = raw_filter.trim().to_ascii_lowercase();
    nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| {
            if query.is_empty() {
                return true;
            }
            node.widget_type.to_ascii_lowercase().contains(&query)
                || node.id.to_ascii_lowercase().contains(&query)
                || node.text.to_ascii_lowercase().contains(&query)
                || node.bounds.to_ascii_lowercase().contains(&query)
        })
        .map(|(idx, node)| (idx, node.clone()))
        .collect()
}

fn trigger_inspector_capture() {
    if inspector_busy() {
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

    inspector_state().update(|s| {
        s.busy = true;
        s.error = None;
    });

    let (tx, rx) = mpsc::channel();
    let rx_slot = inspector_state().with_untracked(|s| s.rx.clone());
    *rx_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);

    std::thread::spawn(move || {
        services.device.configure_toolchain(&toolchain);
        let res = services
            .device
            .dump_ui_layout(&device_id)
            .map(|nodes| (device_id, nodes))
            .map_err(|e| e.to_string());
        let _ = tx.send(res);
    });
}

fn poll_inspector_channel() {
    let rx_slot = inspector_state().with_untracked(|s| s.rx.clone());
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
                inspector_state().update(|s| s.busy = false);
                return;
            }
            Err(TryRecvError::Empty) => return,
        }
    };

    if let Some(res) = outcome {
        match res {
            Ok((dev, nodes)) => {
                let count = nodes.len();
                inspector_state().update(|s| {
                    s.busy = false;
                    s.error = None;
                    s.selected_idx = (!nodes.is_empty()).then_some(0);
                    s.device = if dev.is_empty() { None } else { Some(dev.clone()) };
                    s.nodes = nodes;
                });
                let msg = format!("[inspector] Captured {count} UI node(s)");
                store::push_workspace_log(msg.clone());
                store::set_status_custom(msg);
            }
            Err(err) => {
                inspector_state().update(|s| {
                    s.busy = false;
                    s.error = Some(err.clone().into());
                });
                store::push_workspace_log(format!("[inspector] Dump layout failed: {err}"));
            }
        }
    }
}

/// 渲染右侧辅助栏「Inspector」面板（异步抓取设备 UI 树 + NSH `v_resizable` 上下分栏）。
pub fn inspector_body() -> impl IntoElement {
    poll_inspector_channel();
    let _poll = set_interval(Duration::from_millis(80), poll_inspector_channel);

    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2()
        .child(section_header(
            tr("panels.inspector_title"),
            Some(
                badge_pill(
                    move || {
                        let filtered = filtered_inspector_nodes().len();
                        let total = inspector_total_count();
                        if filtered == total {
                            SharedString::from(format!("{total}"))
                        } else {
                            SharedString::from(format!("{filtered}/{total}"))
                        }
                    },
                    move || theme().primary,
                )
                .into_element(),
            ),
        ))
        // 顶部操作栏：抓取按钮 + 节点过滤输入框
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .gap_1p5()
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .child(primary_icon_button(
                            icons::SCAN_EYE,
                            move || -> SharedString {
                                if inspector_busy() {
                                    format!("{}...", nsh_core::t!("panels.inspector_capture")).into()
                                } else {
                                    nsh_core::t!("panels.inspector_capture").into()
                                }
                            },
                            trigger_inspector_capture,
                        ))
                        .child(when(
                            move || inspector_device_label().is_some(),
                            || {
                                version_badge(move || {
                                    SharedString::from(
                                        inspector_device_label().unwrap_or_default(),
                                    )
                                })
                            },
                        )),
                )
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(lucide_icon(icons::FILTER, 13.0, move || {
                            color(theme().muted_foreground)
                        }))
                        .child(
                            input()
                                .flex_1()
                                .min_w(px(0.0))
                                .h(px(26.0))
                                .px_2()
                                .rounded(move || theme().radius)
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().border)
                                .value(inspector_filter)
                                .on_change(move |val: &str| set_inspector_filter(val.to_owned()))
                                .placeholder(tr_string("panels.inspector_filter_placeholder"))
                                .placeholder_color(|| color(theme().muted_foreground))
                                .caret_color(|| color(theme().primary))
                                .text_size(px(12.0))
                                .text_color(move || theme().foreground),
                        ),
                ),
        )
        .child(when(
            move || inspector_error().is_some(),
            || error_banner(move || inspector_error().unwrap_or_default()),
        ))
        // 上下可拖动分栏：组件树 vs 属性查看器
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .h(move || px((window().height.0 - 266.0).max(260.0)))
                .flex_col()
                .rounded(move || theme().radius)
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().background)
                .overflow_hidden()
                .child(
                    v_resizable()
                        .flex_1()
                        .w_full()
                        .h_full()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .handle_style(|s| {
                            s.h(px(3.0))
                                .bg(move || theme().border)
                                .group_hover(|g| g.bg(move || theme().ring))
                                .group_active(|g| g.bg(move || theme().primary))
                        })
                        .handle_thumb_style(|s| {
                            s.w(px(3.0))
                                .h(px(26.0))
                                .rounded_full()
                                .bg(move || theme().muted_foreground)
                        })
                        .on_resize(|sizes: &Vec<Points>| {
                            if let Some(&top_h) = sizes.first() {
                                set_inspector_top_size(top_h);
                            }
                        })
                        .child(
                            resizable_panel()
                                .size(move || Some(inspector_top_size()))
                                .size_range(px(96.0)..px(480.0))
                                .child(inspector_tree_pane()),
                        )
                        .child(
                            resizable_panel()
                                .size_range(px(96.0)..px(480.0))
                                .child(inspector_props_pane()),
                        ),
                ),
        )
}

fn inspector_tree_pane() -> impl IntoElement {
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .overflow_hidden()
        .child(
            view()
                .h(px(28.0))
                .w_full()
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(tr("panels.inspector_tree_title"))
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(version_badge(move || {
                    SharedString::from(format!("{}", filtered_inspector_nodes().len()))
                })),
        )
        .child(
            scroll().flex_1().w_full().min_w(px(0.0)).min_h(px(0.0)).child(
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .p_1p5()
                    .flex_col()
                    .gap_0p5()
                    .child(when(
                        move || filtered_inspector_nodes().is_empty(),
                        || {
                            empty_state_card(
                                icons::LAYERS,
                                tr("panels.inspector_tree_title"),
                                tr("panels.inspector_empty"),
                            )
                        },
                    ))
                    .child(each(
                        filtered_inspector_nodes,
                        |(orig_idx, n)| {
                            format!(
                                "{orig_idx}:{}:{}:{}:{}:{}:{}",
                                n.depth, n.widget_type, n.id, n.text, n.bounds, n.clickable
                            )
                        },
                        |item, _| {
                            let (orig_idx, node) = item.get_untracked();
                            let indent = px((node.depth.min(10) * 12) as f32 + 6.0);
                            let selected = move || inspector_selected_idx() == Some(orig_idx);
                            let type_label = if node.widget_type.is_empty() {
                                "Node".to_owned()
                            } else {
                                node.widget_type.clone()
                            };
                            let text_summary = if !node.text.trim().is_empty() {
                                format!("\"{}\"", node.text.replace('\n', " "))
                            } else if !node.id.trim().is_empty() {
                                format!("#{}", node.id)
                            } else {
                                String::new()
                            };
                            let bounds = node.bounds.clone();
                            let clickable = node.clickable;

                            button()
                                .selected(selected)
                                .on_press(move || set_inspector_selected_idx(orig_idx))
                                .w_full()
                                .min_w(px(0.0))
                                .pl(indent)
                                .pr_2()
                                .py_1()
                                .rounded(px(4.0))
                                .bg(move || {
                                    if selected() {
                                        theme().primary
                                    } else {
                                        theme().background
                                    }
                                })
                                .hover(|s| {
                                    s.bg(move || {
                                        if selected() {
                                            theme().primary
                                        } else {
                                            theme().accent
                                        }
                                    })
                                })
                                .flex_col()
                                .items_start()
                                .gap_0p5()
                                .child(
                                    view()
                                        .w_full()
                                        .min_w(px(0.0))
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            view()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded(px(3.0))
                                                .bg(move || {
                                                    if selected() {
                                                        AdaptiveColor::from(hsla(
                                                            0.60, 0.40, 0.28, 1.0,
                                                        ))
                                                    } else {
                                                        theme().muted
                                                    }
                                                })
                                                .child(
                                                    text(type_label)
                                                        .text_size(px(10.5))
                                                        .line_height(LineHeight::Normal)
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || {
                                                            if selected() {
                                                                theme().primary_foreground
                                                            } else {
                                                                theme().foreground
                                                            }
                                                        }),
                                                ),
                                        )
                                        .when(!text_summary.is_empty(), |v| {
                                            v.child(
                                                text(text_summary)
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .line_height(LineHeight::Normal)
                                                    .text_color(move || {
                                                        if selected() {
                                                            theme().primary_foreground
                                                        } else {
                                                            theme().foreground
                                                        }
                                                    }),
                                            )
                                        })
                                        .when(clickable, |v| {
                                            v.child(
                                                view()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_full()
                                                    .bg(hsla(0.38, 0.56, 0.34, 1.0))
                                                    .child(
                                                        text("Click")
                                                            .text_size(px(9.5))
                                                            .line_height(LineHeight::Normal)
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || {
                                                                theme().primary_foreground
                                                            }),
                                                    ),
                                            )
                                        }),
                                )
                                .when(!bounds.is_empty(), |v| {
                                    v.child(
                                        text(bounds)
                                            .w_full()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_size(px(10.0))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || {
                                                if selected() {
                                                    theme().primary_foreground
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                    )
                                })
                        },
                    )),
            ),
        )
}

fn inspector_props_pane() -> impl IntoElement {
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .overflow_hidden()
        .child(
            view()
                .h(px(28.0))
                .w_full()
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(tr("panels.inspector_props_title"))
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(when(
                    move || selected_inspector_node().is_some(),
                    || {
                        version_badge(move || -> SharedString {
                            selected_inspector_node()
                                .map(|n| n.widget_type)
                                .unwrap_or_default()
                                .into()
                        })
                    },
                )),
        )
        .child(
            scroll().flex_1().w_full().min_w(px(0.0)).min_h(px(0.0)).child(
                dynamic(move || match selected_inspector_node() {
                    None => view()
                        .w_full()
                        .p_3()
                        .child(
                            text(tr("panels.inspector_desc"))
                                .w_full()
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        )
                        .into_element(),
                    Some(node) => {
                        let core_rows = vec![
                            ("id".to_owned(), display_or_dash(&node.id)),
                            ("widget_type".to_owned(), display_or_dash(&node.widget_type)),
                            ("text".to_owned(), display_or_dash(&node.text)),
                            ("bounds".to_owned(), display_or_dash(&node.bounds)),
                            ("clickable".to_owned(), node.clickable.to_string()),
                            ("visible".to_owned(), node.visible.to_string()),
                        ];

                        let mut col = view().w_full().min_w(px(0.0)).p_2().flex_col().gap_1();
                        for (k, v) in core_rows {
                            col = col.child(inspector_kv_row(k, v, true));
                        }
                        if !node.attributes.is_empty() {
                            col = col.child(
                                view()
                                    .w_full()
                                    .pt_1()
                                    .pb_0p5()
                                    .child(
                                        text("attributes")
                                            .text_size(px(10.5))
                                            .line_height(LineHeight::Normal)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().muted_foreground),
                                    ),
                            );
                            for (k, v) in node.attributes {
                                col = col.child(inspector_kv_row(k, v, false));
                            }
                        }
                        col.into_element()
                    }
                }),
            ),
        )
}

fn display_or_dash(val: &str) -> String {
    if val.trim().is_empty() {
        "-".to_owned()
    } else {
        val.to_owned()
    }
}

fn inspector_kv_row(key: String, val: String, highlight_key: bool) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .px_2()
        .py_1()
        .rounded(px(4.0))
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .flex_row()
        .items_start()
        .justify_between()
        .gap_2()
        .child(
            text(key)
                .w(px(88.0))
                .flex_shrink_0()
                .truncate()
                .text_size(px(11.0))
                .line_height(LineHeight::Normal)
                .font_weight(if highlight_key {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(move || {
                    if highlight_key {
                        theme().ring
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
        .child(
            text(val)
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().foreground),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_inspector_nodes_across_type_id_text_and_bounds() {
        let nodes = vec![
            UiInspectorNode {
                id: "root_col".to_owned(),
                widget_type: "Column".to_owned(),
                text: String::new(),
                bounds: "[0,0][1080,2400]".to_owned(),
                clickable: false,
                visible: true,
                depth: 0,
                attributes: Vec::new(),
            },
            UiInspectorNode {
                id: "submit_btn".to_owned(),
                widget_type: "Button".to_owned(),
                text: "Confirm".to_owned(),
                bounds: "[48,300][400,380]".to_owned(),
                clickable: true,
                visible: true,
                depth: 1,
                attributes: Vec::new(),
            },
        ];

        assert_eq!(filter_inspector_nodes(&nodes, "").len(), 2);
        let by_text = filter_inspector_nodes(&nodes, "confirm");
        assert_eq!(by_text.len(), 1);
        assert_eq!(by_text[0].0, 1);
        let by_id = filter_inspector_nodes(&nodes, "root_col");
        assert_eq!(by_id.len(), 1);
        assert_eq!(by_id[0].0, 0);
    }
}
