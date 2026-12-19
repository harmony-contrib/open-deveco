//! 右侧辅助栏：ArkUI Inspector 设备截屏画布、组件树与属性检查器面板。
//!
//! 遵守 `AGENTS.md` 模块边界约定：
//! - 只通过 `app_services().device.capture_ui_inspector()` 异步抓取布局树与截屏快照；
//! - 画布、叠加框、组件树折叠与盒模型检查全部消费 `UiInspectorSnapshot`；
//! - 定位源码时通过 `ProjectService::search_workspace_text` 查询工程 `.ets` 文件后
//!   调用 `store::open_diagnostic_location` 跳转，不在 UI 中直接访问文件系统。

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use nsh_base::{button, resizable_panel, theme, v_resizable};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use nsh_core::{LineHeight, PointerEvents, PressEvent};
use open_deveco_core::{
    DeviceState, UiInspectorNode, UiInspectorSnapshot, UiRect, WorkspaceSearchMatch,
};

use crate::controls::{
    badge_pill, empty_state_card, icon_button, item_background, lucide_icon, primary_icon_button,
    secondary_icon_button, section_header, text_field, version_badge,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

use super::error_banner;

const MAX_OVERLAY_RECTS: usize = 160;

type InspectorOutcome = Result<(String, UiInspectorSnapshot), String>;
type SourceLookupOutcome = Result<Option<WorkspaceSearchMatch>, String>;

#[derive(Clone)]
struct InspectorPanelState {
    filter: String,
    nodes: Vec<UiInspectorNode>,
    selected_idx: Option<usize>,
    busy: bool,
    error: Option<SharedString>,
    device: Option<String>,
    top_size: Points,
    snapshot: Option<UiInspectorSnapshot>,
    screenshot_uri: Option<SharedString>,
    collapsed: HashSet<usize>,
    zoom: f32,
    fit: f32,
    viewport: (f32, f32),
    source_busy: bool,
    source_error: Option<SharedString>,
    rx: Arc<Mutex<Option<Receiver<InspectorOutcome>>>>,
    source_rx: Arc<Mutex<Option<Receiver<SourceLookupOutcome>>>>,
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
            snapshot: None,
            screenshot_uri: None,
            collapsed: HashSet::new(),
            zoom: 0.0,
            fit: 0.0,
            viewport: (0.0, 0.0),
            source_busy: false,
            source_error: None,
            rx: Arc::new(Mutex::new(None)),
            source_rx: Arc::new(Mutex::new(None)),
        }
    }
}

fn inspector_state() -> Signal<InspectorPanelState> {
    global::<InspectorPanelState>()
}

pub(super) fn inspect_quality_node(snapshot: &UiInspectorSnapshot, index: usize) {
    let screenshot_uri = snapshot
        .screenshot_png
        .as_deref()
        .map(|png| SharedString::from(screenshot_data_uri(png)));
    inspector_state().set(InspectorPanelState {
        selected_idx: Some(index),
        nodes: snapshot.nodes.clone(),
        snapshot: Some(snapshot.clone()),
        screenshot_uri,
        ..Default::default()
    });
    store::select_right_stripe_tab(store::RightPanelTab::Inspector);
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
    inspector_state().update(|s| {
        s.selected_idx = Some(idx);
        s.source_error = None;
    });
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

fn inspector_effective_scale() -> f32 {
    inspector_state().with(|s| {
        let scale = if s.zoom <= 0.0 { s.fit } else { s.zoom };
        scale.clamp(0.02, 4.0)
    })
}

fn set_inspector_zoom(zoom: f32) {
    inspector_state().update(|s| {
        let next = if zoom <= 0.0 { s.fit } else { zoom };
        s.zoom = next.clamp(0.05, 4.0);
    });
}

fn zoom_inspector_by(factor: f32) {
    let current = inspector_effective_scale();
    set_inspector_zoom(current * factor);
}

fn inspector_collapsed(idx: usize) -> bool {
    inspector_state().with(|s| s.collapsed.contains(&idx))
}

fn toggle_inspector_collapsed(idx: usize) {
    inspector_state().update(|s| {
        if !s.collapsed.remove(&idx) {
            s.collapsed.insert(idx);
        }
    });
}

fn children_of(nodes: &[UiInspectorNode], idx: usize) -> Vec<usize> {
    let Some(node) = nodes.get(idx) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut i = idx + 1;
    while let Some(child) = nodes.get(i) {
        if child.depth <= node.depth {
            break;
        }
        if child.depth == node.depth + 1 {
            out.push(i);
        }
        i += 1;
    }
    out
}

fn parent_index(nodes: &[UiInspectorNode], idx: usize) -> Option<usize> {
    let target_depth = nodes.get(idx)?.depth;
    if target_depth == 0 {
        return None;
    }
    for i in (0..idx).rev() {
        let depth = nodes[i].depth;
        if depth < target_depth {
            return Some(i);
        }
    }
    None
}

fn hidden_by_collapsed_parent(
    nodes: &[UiInspectorNode],
    idx: usize,
    collapsed: &HashSet<usize>,
) -> bool {
    let mut current = parent_index(nodes, idx);
    while let Some(parent) = current {
        if collapsed.contains(&parent) {
            return true;
        }
        current = parent_index(nodes, parent);
    }
    false
}

fn filtered_inspector_nodes() -> Vec<(usize, UiInspectorNode)> {
    inspector_state().with(|s| filter_inspector_nodes(&s.nodes, &s.filter, &s.collapsed))
}

fn filter_inspector_nodes(
    nodes: &[UiInspectorNode],
    raw_filter: &str,
    collapsed: &HashSet<usize>,
) -> Vec<(usize, UiInspectorNode)> {
    let query = raw_filter.trim().to_ascii_lowercase();
    let filtering = !query.is_empty();
    nodes
        .iter()
        .enumerate()
        .filter(|(idx, node)| {
            if !filtering && hidden_by_collapsed_parent(nodes, *idx, collapsed) {
                return false;
            }
            node.widget_type.to_ascii_lowercase().contains(&query)
                || node.id.to_ascii_lowercase().contains(&query)
                || node.text.to_ascii_lowercase().contains(&query)
                || node.bounds.to_ascii_lowercase().contains(&query)
        })
        .map(|(idx, node)| (idx, node.clone()))
        .collect()
}

fn selected_inspector_node() -> Option<UiInspectorNode> {
    inspector_state().with(|s| s.selected_idx.and_then(|idx| s.nodes.get(idx)).cloned())
}

fn compute_fit(avail_w: f32, avail_h: f32, sw: u32, sh: u32) -> f32 {
    ((avail_w - 16.0).max(40.0) / sw.max(1) as f32)
        .min((avail_h - 16.0).max(40.0) / sh.max(1) as f32)
        .clamp(0.05, 1.0)
}

fn update_inspector_fit(avail_w: f32, avail_h: f32) {
    inspector_state().update(|s| {
        s.viewport = (avail_w, avail_h);
        let Some(snap) = s.snapshot.as_ref() else {
            return;
        };
        let (sw, sh) = snapshot_screen_size(snap);
        let fit = compute_fit(avail_w, avail_h, sw, sh);
        if (s.fit - fit).abs() > 0.001 {
            s.fit = fit;
        }
    });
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
        s.source_error = None;
    });

    let (tx, rx) = mpsc::channel();
    let rx_slot = inspector_state().with_untracked(|s| s.rx.clone());
    *rx_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);

    std::thread::spawn(move || {
        services.device.configure_toolchain(&toolchain);
        let res = services
            .device
            .capture_ui_inspector(&device_id)
            .map(|snap| (device_id, snap))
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
            Ok((dev, snapshot)) => {
                let count = snapshot.nodes.len();
                let has_shot = snapshot.screenshot_png.is_some();
                let screenshot_uri = snapshot
                    .screenshot_png
                    .as_deref()
                    .map(|png| SharedString::from(screenshot_data_uri(png)));
                let previous = inspector_state()
                    .with_untracked(|s| (s.zoom, s.fit, s.viewport, s.snapshot.is_some()));
                let (sw, sh) = snapshot_screen_size(&snapshot);
                let fit = if previous.2.0 > 0.0 && previous.2.1 > 0.0 {
                    compute_fit(previous.2.0, previous.2.1, sw, sh)
                } else if previous.3 && previous.1 > 0.0 {
                    previous.1
                } else {
                    1.0
                };
                inspector_state().update(|s| {
                    s.busy = false;
                    s.error = None;
                    s.selected_idx = (!snapshot.nodes.is_empty()).then_some(0);
                    s.device = if dev.is_empty() {
                        None
                    } else {
                        Some(dev.clone())
                    };
                    s.nodes = snapshot.nodes.clone();
                    s.snapshot = Some(snapshot);
                    s.screenshot_uri = screenshot_uri;
                    s.collapsed.clear();
                    // Keep a manual zoom; fit mode recomputes for the new screen size.
                    s.zoom = previous.0;
                    s.fit = fit;
                });
                let msg = format!("[inspector] Captured {count} UI node(s)");
                store::push_workspace_log(msg.clone());
                store::set_status_custom(msg);
                log::info!("[inspector] Captured {count} node(s), screenshot={has_shot}");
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

fn locate_selected_source() {
    if inspector_state().with(|s| s.source_busy) {
        return;
    }
    let Some(node) = selected_inspector_node() else {
        return;
    };
    let root = store::current_project_root();
    let queries = source_lookup_queries(&node);
    if queries.is_empty() {
        inspector_state().update(|s| {
            s.source_error = Some(tr("panels.inspector_no_source")().to_string().into());
        });
        return;
    }

    inspector_state().update(|s| {
        s.source_busy = true;
        s.source_error = None;
    });
    let services = app_services();
    let (tx, rx) = mpsc::channel();
    let rx_slot = inspector_state().with_untracked(|s| s.source_rx.clone());
    *rx_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);

    std::thread::spawn(move || {
        let mut best: Option<(usize, WorkspaceSearchMatch)> = None;
        for (query, bonus) in &queries {
            let Ok(matches) = services
                .project
                .search_workspace_text(&root, query, false, 64)
            else {
                continue;
            };
            if let Some(found) = matches
                .into_iter()
                .filter(|m| is_ets_source(&m.relative_path))
                .max_by_key(|m| source_match_score(m, query))
            {
                let score = source_match_score(&found, query) + bonus;
                if best
                    .as_ref()
                    .is_none_or(|(best_score, _)| score > *best_score)
                {
                    best = Some((score, found));
                }
            }
        }
        let _ = tx.send(Ok(best.map(|(_, m)| m)));
    });
}

fn is_ets_source(relative_path: &str) -> bool {
    relative_path.to_ascii_lowercase().ends_with(".ets")
}

fn source_lookup_queries(node: &UiInspectorNode) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for (candidate, bonus) in [
        (node.id.trim(), 20_000),
        (node.text.trim(), 10_000),
        (node.widget_type.trim(), 5_000),
    ] {
        let cleaned = candidate.trim_matches(['"', '\'', '`']);
        if cleaned.len() < 2 || cleaned.contains('\n') {
            continue;
        }
        if let Some(existing) = out.iter_mut().find(|(query, _)| query == cleaned) {
            existing.1 = existing.1.max(bonus);
        } else {
            out.push((cleaned.to_owned(), bonus));
        }
    }
    out
}

fn source_match_score(match_item: &WorkspaceSearchMatch, query: &str) -> usize {
    let preview = match_item.preview.to_ascii_lowercase();
    let needle = query.to_ascii_lowercase();
    let mut score = 0usize;
    if preview.contains(&format!(".id(\"{needle}\")"))
        || preview.contains(&format!(".id('{needle}')"))
    {
        score += 4_000;
    }
    if preview.contains(&format!("text(\"{needle}\")"))
        || preview.contains(&format!("text('{needle}')"))
    {
        score += 3_000;
    }
    if preview.contains("build()") {
        score += 40;
    }
    if match_item.relative_path.contains("/pages/") {
        score += 20;
    }
    if preview.contains("extend(") || preview.contains("struct ") {
        score += 10;
    }
    score.saturating_sub(match_item.line as usize)
}

fn poll_source_lookup() {
    let rx_slot = inspector_state().with_untracked(|s| s.source_rx.clone());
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
                inspector_state().update(|s| {
                    s.source_busy = false;
                    s.source_error =
                        Some(tr("panels.inspector_source_missing")().to_string().into());
                });
                return;
            }
            Err(TryRecvError::Empty) => return,
        }
    };
    let Some(outcome) = outcome else {
        return;
    };
    match outcome {
        Ok(Some(found)) => {
            inspector_state().update(|s| {
                s.source_busy = false;
                s.source_error = None;
            });
            let label = format!("{}:{}:{}", found.relative_path, found.line, found.column);
            store::set_status_custom(
                tr("panels.inspector_source_found")().to_string() + " " + &label,
            );
            store::open_diagnostic_location(found.full_path, found.line, found.column);
        }
        Ok(None) => {
            inspector_state().update(|s| {
                s.source_busy = false;
                s.source_error = Some(tr("panels.inspector_source_missing")().to_string().into());
            });
        }
        Err(err) => {
            inspector_state().update(|s| {
                s.source_busy = false;
                s.source_error = Some(err.into());
            });
        }
    }
}

fn hit_test_canvas(x: i32, y: i32) -> Option<usize> {
    inspector_state().with(|s| open_deveco_core::hit_test_ui_nodes(&s.nodes, x, y))
}

/// 渲染右侧辅助栏「Inspector」面板（截屏画布 + 可折叠组件树 + 盒模型检查器）。
pub fn inspector_body() -> impl IntoElement {
    poll_inspector_channel();
    poll_source_lookup();
    let _poll = set_interval(Duration::from_millis(80), || {
        poll_inspector_channel();
        poll_source_lookup();
    });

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
                    move || theme().ring,
                )
                .into_element(),
            ),
        ))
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
                            || {
                                if inspector_busy() {
                                    Lucide::LoaderCircle
                                } else {
                                    Lucide::ScanEye
                                }
                            },
                            tr("panels.inspector_capture"),
                            trigger_inspector_capture,
                        ))
                        .child(when(
                            move || inspector_device_label().is_some(),
                            || {
                                version_badge(move || {
                                    SharedString::from(inspector_device_label().unwrap_or_default())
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
                        .child(lucide_icon(Lucide::Funnel, 13.0, move || {
                            color(theme().muted_foreground)
                        }))
                        .child(
                            text_field()
                                .flex_1()
                                .value(inspector_filter)
                                .on_change(move |val: &str| set_inspector_filter(val.to_owned()))
                                .placeholder(tr_string("panels.inspector_filter_placeholder")),
                        ),
                ),
        )
        .child(when(
            move || inspector_error().is_some(),
            || error_banner(move || inspector_error().unwrap_or_default()),
        ))
        .child(inspector_canvas())
        .child(super::quality::graphics_button())
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .h(move || px((window().height.0 - 420.0).max(260.0)))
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

pub(super) fn screenshot_data_uri(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", BASE64.encode(png))
}

pub(super) fn overlay_box(
    rect: UiRect,
    screen_w: u32,
    screen_h: u32,
    selected: bool,
) -> impl IntoElement {
    let width = screen_w.max(1) as f32;
    let height = screen_h.max(1) as f32;
    let left = (rect.left as f32 / width).clamp(0.0, 1.0);
    let top = (rect.top as f32 / height).clamp(0.0, 1.0);
    let right = (rect.right as f32 / width).clamp(0.0, 1.0);
    let bottom = (rect.bottom as f32 / height).clamp(0.0, 1.0);
    let w = (right - left).max(0.0);
    let h = (bottom - top).max(0.0);
    view()
        .absolute()
        .left(relative(left))
        .top(relative(top))
        .w(relative(w))
        .h(relative(h))
        .border_1()
        .border_color(move || {
            if selected {
                theme().primary
            } else {
                crate::theme::WARNING.opacity(0.75)
            }
        })
        .bg(move || {
            if selected {
                theme().primary.opacity(0.15)
            } else {
                crate::theme::WARNING.opacity(0.04)
            }
        })
        .pointer_events(PointerEvents::None)
}

fn canvas_size_input() -> String {
    inspector_state().with(|s| {
        let Some(snap) = s.snapshot.as_ref() else {
            return "0×0".to_owned();
        };
        let (w, h) = snapshot_screen_size(snap);
        format!("{w}×{h}")
    })
}

fn inspector_canvas() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .h(px(220.0))
        .flex_col()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .overflow_hidden()
        .child(
            view()
                .w_full()
                .h(px(28.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(tr("panels.inspector_canvas_title"))
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(icon_button(
                            Lucide::ZoomOut,
                            tr("panels.preview_minus"),
                            || false,
                            move || zoom_inspector_by(0.8),
                        ))
                        .child(icon_button(
                            Lucide::ZoomIn,
                            tr("panels.preview_plus"),
                            || false,
                            move || zoom_inspector_by(1.25),
                        ))
                        .child(icon_button(
                            Lucide::Scan,
                            tr("panels.preview_fit"),
                            || false,
                            move || {
                                inspector_state().update(|s| {
                                    s.zoom = 0.0;
                                })
                            },
                        ))
                        .child(version_badge(move || {
                            SharedString::from(canvas_size_input())
                        })),
                ),
        )
        .child(
            view()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .overflow_hidden()
                .on_layout(move |bounds: &Bounds<Points>| {
                    update_inspector_fit(bounds.size.width.0, bounds.size.height.0);
                })
                .child(
                    scroll().flex_1().w_full().min_h(px(0.0)).child(
                        view()
                            .w_full()
                            .min_h(px(200.0))
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .p_2()
                            .child(dynamic(move || {
                                let data = inspector_state().with(|s| {
                                    let snap = s.snapshot.as_ref()?;
                                    let (screen_w, screen_h) = snapshot_screen_size(snap);
                                    let scale = if s.zoom <= 0.0 { s.fit } else { s.zoom };
                                    let scale = scale.clamp(0.02, 4.0);
                                    let mut boxes = Vec::new();
                                    if let Some(rect) = s
                                        .selected_idx
                                        .and_then(|idx| s.nodes.get(idx))
                                        .and_then(|node| node.rect)
                                    {
                                        boxes.push((rect, true));
                                    }
                                    for (idx, node) in s.nodes.iter().enumerate() {
                                        if boxes.len() >= MAX_OVERLAY_RECTS {
                                            break;
                                        }
                                        if Some(idx) == s.selected_idx {
                                            continue;
                                        }
                                        if node.visible
                                            && let Some(rect) = node.rect
                                        {
                                            boxes.push((rect, false));
                                        }
                                    }
                                    Some((
                                        screen_w,
                                        screen_h,
                                        scale,
                                        boxes,
                                        s.screenshot_uri.clone(),
                                    ))
                                });
                                let Some((screen_w, screen_h, scale, boxes, screenshot_uri)) = data
                                else {
                                    return view()
                                        .w_full()
                                        .py_4()
                                        .justify_center()
                                        .items_center()
                                        .child(
                                            view()
                                                .flex_col()
                                                .items_center()
                                                .gap_1()
                                                .child(lucide_icon(Lucide::ScanEye, 26.0, || {
                                                    color(theme().muted_foreground)
                                                }))
                                                .child(
                                                    text(tr("panels.inspector_canvas_empty"))
                                                        .text_size(px(11.5))
                                                        .line_height(LineHeight::Normal)
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                ),
                                        )
                                        .into_element();
                                };

                                let mut canvas = view()
                                    .relative()
                                    .w(px(screen_w as f32 * scale))
                                    .h(px(screen_h as f32 * scale))
                                    .bg(|| hsla(0., 0., 1., 1.))
                                    .rounded(px(4.0))
                                    .overflow_hidden();

                                if let Some(uri) = screenshot_uri {
                                    canvas = canvas.child(
                                        image(ImageSrc::from(uri))
                                            .absolute()
                                            .inset_0()
                                            .w_full()
                                            .h_full()
                                            .object_fit(ResizeMode::Contain)
                                            .pointer_events(PointerEvents::None),
                                    );
                                } else {
                                    canvas = canvas.child(
                                        view()
                                            .absolute()
                                            .inset_0()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                text(tr("panels.inspector_no_screenshot"))
                                                    .text_size(px(11.0))
                                                    .text_color(|| hsla(0., 0., 1., 1.)),
                                            ),
                                    );
                                }

                                for (rect, is_selected) in boxes {
                                    canvas = canvas.child(overlay_box(
                                        rect,
                                        screen_w,
                                        screen_h,
                                        is_selected,
                                    ));
                                }

                                canvas = canvas.child(
                                    view()
                                        .test_id("inspector-canvas")
                                        .absolute()
                                        .inset_0()
                                        .on_press(move |e: &PressEvent| {
                                            let (sw, sh) = inspector_state().with(|s| {
                                                s.snapshot
                                                    .as_ref()
                                                    .map(snapshot_screen_size)
                                                    .unwrap_or((1, 1))
                                            });
                                            let scale = inspector_effective_scale().max(0.01);
                                            let x =
                                                (e.position.x.0 / scale).floor().max(0.0) as i32;
                                            let y =
                                                (e.position.y.0 / scale).floor().max(0.0) as i32;
                                            if x >= sw as i32 || y >= sh as i32 {
                                                return;
                                            }
                                            let Some(idx) = hit_test_canvas(x, y) else {
                                                return;
                                            };
                                            inspector_state().update(|s| {
                                                s.selected_idx = Some(idx);
                                                s.source_error = None;
                                                if let Some(depth) =
                                                    s.nodes.get(idx).map(|node| node.depth)
                                                {
                                                    s.collapsed.retain(|collapsed_idx| {
                                                        s.nodes
                                                            .get(*collapsed_idx)
                                                            .is_none_or(|node| node.depth >= depth)
                                                    });
                                                }
                                            });
                                        }),
                                );

                                canvas.into_element()
                            })),
                    ),
                ),
        )
}

fn snapshot_screen_size(snapshot: &UiInspectorSnapshot) -> (u32, u32) {
    if snapshot.screen_width > 0 && snapshot.screen_height > 0 {
        return (snapshot.screen_width, snapshot.screen_height);
    }
    let rect = snapshot.nodes.first().and_then(|n| n.rect);
    match rect {
        Some(rect) if rect.right > 0 && rect.bottom > 0 => {
            (rect.right.max(0) as u32, rect.bottom.max(0) as u32)
        }
        _ => (1, 1),
    }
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
            scroll()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(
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
                                    Lucide::Layers,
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
                                let has_children = inspector_state().with_untracked(|s| {
                                    !children_of(&s.nodes, orig_idx).is_empty()
                                });
                                let anchor = element_ref();
                                effect(move || {
                                    if selected() {
                                        anchor.reveal(Default::default());
                                    }
                                });

                                button()
                                    .test_id(&format!("inspector-node-{orig_idx}"))
                                    .selected(selected)
                                    .on_press(move || set_inspector_selected_idx(orig_idx))
                                    .w_full()
                                    .min_w(px(0.0))
                                    .pl(indent)
                                    .pr_2()
                                    .py_1()
                                    .rounded(move || theme().radius)
                                    .bg(move || item_background(selected(), false))
                                    .hover(|s| s.bg(move || item_background(selected(), true)))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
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
                                            .when(has_children, |row| {
                                                row.child(
                                                    button()
                                                        .test_id(&format!(
                                                            "inspector-toggle-{orig_idx}"
                                                        ))
                                                        .accessibility_label(tr(
                                                            "panels.inspector_toggle",
                                                        ))
                                                        .w(px(16.0))
                                                        .h(px(16.0))
                                                        .flex_shrink_0()
                                                        .items_center()
                                                        .justify_center()
                                                        .rounded(px(3.0))
                                                        .hover(|s| s.bg(move || theme().accent))
                                                        .on_press(move || {
                                                            toggle_inspector_collapsed(orig_idx)
                                                        })
                                                        .child(lucide_icon(
                                                            move || {
                                                                if inspector_collapsed(orig_idx) {
                                                                    Lucide::ChevronRight
                                                                } else {
                                                                    Lucide::ChevronDown
                                                                }
                                                            },
                                                            12.0,
                                                            move || color(theme().muted_foreground),
                                                        )),
                                                )
                                            })
                                            .child(
                                                view()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(3.0))
                                                    .bg(move || theme().muted)
                                                    .child(
                                                        text(type_label)
                                                            .text_size(px(10.5))
                                                            .line_height(LineHeight::Normal)
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || {
                                                                if selected() {
                                                                    theme()
                                                                        .sidebar_primary_foreground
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
                                                                theme().sidebar_primary_foreground
                                                            } else {
                                                                theme().foreground
                                                            }
                                                        }),
                                                )
                                            })
                                            .when(clickable, |v| {
                                                v.child(badge_pill("Click", || {
                                                    crate::theme::SUCCESS
                                                }))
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
                                                        theme().sidebar_primary_foreground
                                                    } else {
                                                        theme().muted_foreground
                                                    }
                                                }),
                                        )
                                    })
                                    .element_ref(&anchor)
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
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(when(
                            move || selected_inspector_node().is_some(),
                            || {
                                secondary_icon_button(
                                    Lucide::FileCode,
                                    tr("panels.inspector_locate_source"),
                                    locate_selected_source,
                                )
                                .disabled(move || {
                                    selected_inspector_node().is_none()
                                        || inspector_state().with(|s| s.source_busy)
                                })
                            },
                        ))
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
                ),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(dynamic(move || {
                    if let Some(err) = inspector_state().with(|s| s.source_error.clone()) {
                        return view()
                            .w_full()
                            .p_2()
                            .child(error_banner(move || err.clone()))
                            .into_element();
                    }
                    match selected_inspector_node() {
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
                            let rect = node.rect;
                            let core_rows = vec![
                                ("id".to_owned(), display_or_dash(&node.id)),
                                ("widget_type".to_owned(), display_or_dash(&node.widget_type)),
                                ("text".to_owned(), display_or_dash(&node.text)),
                                ("bounds".to_owned(), display_or_dash(&node.bounds)),
                                ("depth".to_owned(), node.depth.to_string()),
                                ("clickable".to_owned(), node.clickable.to_string()),
                                ("visible".to_owned(), node.visible.to_string()),
                            ];

                            let mut col = view().w_full().min_w(px(0.0)).p_2().flex_col().gap_1();
                            for (k, v) in core_rows {
                                col = col.child(inspector_kv_row(k, v, true));
                            }

                            if let Some(rect) = rect {
                                col = col.child(
                                    view().w_full().pt_1().pb_0p5().child(
                                        text(tr("panels.inspector_box_model"))
                                            .text_size(px(10.5))
                                            .line_height(LineHeight::Normal)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().muted_foreground),
                                    ),
                                );
                                let one_dp = |v: f32| format!("{v:.1}");
                                let mut rows = vec![
                                    ("x".to_owned(), format!("{:.1}", rect.left as f32)),
                                    ("y".to_owned(), format!("{:.1}", rect.top as f32)),
                                    ("width".to_owned(), format!("{:.1}", rect.width() as f32)),
                                    ("height".to_owned(), format!("{:.1}", rect.height() as f32)),
                                    (
                                        "margin".to_owned(),
                                        format!(
                                            "{} {} {} {}",
                                            one_dp(padding_value(&node, "margin-top")),
                                            one_dp(padding_value(&node, "margin-right")),
                                            one_dp(padding_value(&node, "margin-bottom")),
                                            one_dp(padding_value(&node, "margin-left")),
                                        ),
                                    ),
                                    (
                                        "padding".to_owned(),
                                        format!(
                                            "{} {} {} {}",
                                            one_dp(padding_value(&node, "padding-top")),
                                            one_dp(padding_value(&node, "padding-right")),
                                            one_dp(padding_value(&node, "padding-bottom")),
                                            one_dp(padding_value(&node, "padding-left")),
                                        ),
                                    ),
                                ];
                                if let Some(bg) = attribute_value(
                                    &node,
                                    &["backgroundColor", "background_color", "background-color"],
                                ) {
                                    rows.push(("background".to_owned(), bg));
                                }
                                if let Some(radius) = attribute_value(
                                    &node,
                                    &["borderRadius", "border_radius", "border-radius"],
                                ) {
                                    rows.push(("radius".to_owned(), radius));
                                }
                                if let Some(opacity) = attribute_value(&node, &["opacity"]) {
                                    rows.push(("opacity".to_owned(), opacity));
                                }
                                for (k, v) in rows {
                                    col = col.child(inspector_kv_row(k, v, false));
                                }
                            }

                            if !node.attributes.is_empty() {
                                col = col.child(
                                    view().w_full().pt_1().pb_0p5().child(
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
                    }
                })),
        )
}

fn attribute_value(node: &UiInspectorNode, keys: &[&str]) -> Option<String> {
    node.attributes
        .iter()
        .find(|(key, value)| {
            keys.iter().any(|want| key.eq_ignore_ascii_case(want)) && !value.trim().is_empty()
        })
        .map(|(_, value)| value.clone())
}

fn padding_value(node: &UiInspectorNode, key: &str) -> f32 {
    attribute_value(node, &[key])
        .and_then(|raw| {
            raw.trim()
                .trim_end_matches("vp")
                .trim_end_matches("px")
                .trim_end_matches("fp")
                .trim_end_matches("lpx")
                .trim()
                .parse::<f32>()
                .ok()
        })
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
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
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult, DapService,
        DebugSessionConfig, DebugSessionHandle, DeviceInfo, DeviceService, Diagnostic, LanguageId,
        LanguageToolchainReport, LanguageToolchainService, LogRecordLevel, LogService, LspService,
        OutlineSymbol, PreviewService, PreviewState, ProfileSampleKind, ProfilerService,
        ProjectInfo, ProjectService, ProjectTreeItem, RecentProjectRecord, ResourceEntry,
        SdkDownloadProgress, SdkInstalledVersion, SdkPackageInfo, SdkService, TerminalService,
        ToolchainSettings, UiInspectorSnapshot, WorkspaceSearchMatch,
    };

    use super::*;
    use crate::i18n::LanguageOption;
    use crate::services::set_app_services;

    static INSPECTOR_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct RestoreServices(AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    fn tiny_png() -> Vec<u8> {
        // 1x1 opaque PNG
        BASE64
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
            .expect("valid png fixture")
    }

    fn mock_snapshot() -> UiInspectorSnapshot {
        let nodes = vec![
            UiInspectorNode {
                id: "root_col".to_owned(),
                widget_type: "Column".to_owned(),
                text: String::new(),
                bounds: "[0,0][400,800]".to_owned(),
                rect: UiRect::parse("[0,0][400,800]"),
                clickable: false,
                visible: true,
                depth: 0,
                attributes: vec![
                    ("backgroundColor".to_owned(), "#ffffff".to_owned()),
                    ("padding-top".to_owned(), "16vp".to_owned()),
                    ("padding-left".to_owned(), "8vp".to_owned()),
                ],
            },
            UiInspectorNode {
                id: "title".to_owned(),
                widget_type: "Text".to_owned(),
                text: "Hello Harmony".to_owned(),
                bounds: "[24,32][300,72]".to_owned(),
                rect: UiRect::parse("[24,32][300,72]"),
                clickable: false,
                visible: true,
                depth: 1,
                attributes: vec![
                    ("fontSize".to_owned(), "20fp".to_owned()),
                    ("padding-top".to_owned(), "4vp".to_owned()),
                ],
            },
            UiInspectorNode {
                id: "submit_btn".to_owned(),
                widget_type: "Button".to_owned(),
                text: "Confirm".to_owned(),
                bounds: "[48,300][240,360]".to_owned(),
                rect: UiRect::parse("[48,300][240,360]"),
                clickable: true,
                visible: true,
                depth: 1,
                attributes: vec![("borderRadius".to_owned(), "12vp".to_owned())],
            },
        ];
        UiInspectorSnapshot {
            nodes,
            screenshot_png: Some(tiny_png()),
            screen_width: 400,
            screen_height: 800,
            captured_at_ms: 123,
        }
    }

    struct MockDevice {
        calls: Arc<AtomicUsize>,
        snapshot: UiInspectorSnapshot,
    }

    impl DeviceService for MockDevice {
        fn name(&self) -> &'static str {
            "mock-inspector-device"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(Vec::new())
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn capture_ui_inspector(&self, _: &str) -> CoreResult<UiInspectorSnapshot> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.snapshot.clone())
        }
    }

    struct MockProject {
        queries: Arc<Mutex<Vec<String>>>,
        matches: Vec<WorkspaceSearchMatch>,
    }

    impl ProjectService for MockProject {
        fn name(&self) -> &'static str {
            "mock-inspector-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                name: "InspectorTest".to_owned(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &Path) -> CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn search_workspace_text(
            &self,
            _: &Path,
            query: &str,
            _: bool,
            _: usize,
        ) -> CoreResult<Vec<WorkspaceSearchMatch>> {
            self.queries.lock().unwrap().push(query.to_owned());
            Ok(self
                .matches
                .iter()
                .filter(|m| m.preview.to_lowercase().contains(&query.to_lowercase()))
                .cloned()
                .collect())
        }
    }

    impl SdkService for MockProject {
        fn name(&self) -> &'static str {
            "mock-inspector-sdk"
        }
        fn scan_installed_versions(&self, _: &Path) -> CoreResult<Vec<SdkInstalledVersion>> {
            Ok(Vec::new())
        }
        fn list_sdk_packages(
            &self,
            _: &Path,
            _: Option<&str>,
            _: Option<&str>,
        ) -> CoreResult<Vec<SdkPackageInfo>> {
            Ok(Vec::new())
        }
        fn install_sdk_packages(
            &self,
            root: &Path,
            _: &[SdkPackageInfo],
            _: Option<&str>,
            _: Option<&str>,
            _: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
            _: &(dyn Fn() -> bool + Send + Sync),
        ) -> CoreResult<Vec<SdkInstalledVersion>> {
            self.scan_installed_versions(root)
        }
        fn uninstall_sdk_package(&self, _: &Path, _: &str, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
    }

    impl BuildService for MockProject {
        fn name(&self) -> &'static str {
            "mock-inspector-build"
        }
        fn sync_project(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
            Err(CoreError::NotImplemented("build"))
        }
    }

    impl LspService for MockProject {
        fn name(&self) -> &'static str {
            "mock-inspector-lsp"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, c: &str) -> CoreResult<String> {
            Ok(c.to_owned())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
    }

    impl DapService for MockProject {
        fn name(&self) -> &'static str {
            "mock-inspector-dap"
        }
        fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
            Err(CoreError::NotImplemented("dap"))
        }
        fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
            Ok(())
        }
    }

    impl PreviewService for MockProject {
        fn name(&self) -> &'static str {
            "mock-inspector-preview"
        }
        fn state(&self) -> PreviewState {
            PreviewState::Stopped
        }
        fn start_preview(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn stop_preview(&self) -> CoreResult<()> {
            Ok(())
        }
    }

    impl ProfilerService for MockProject {
        fn name(&self) -> &'static str {
            "mock-inspector-profiler"
        }
        fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
            Ok(())
        }
        fn stop_capture(&self, _: &str) -> CoreResult<()> {
            Ok(())
        }
    }

    impl TerminalService for MockProject {
        fn name(&self) -> &'static str {
            "mock-inspector-terminal"
        }
        fn open_session(&self, _: &Path, _: Option<&Path>, _: u16, _: u16) -> CoreResult<u64> {
            Err(CoreError::NotImplemented("terminal"))
        }
        fn write_input(&self, _: u64, _: &[u8]) -> CoreResult<()> {
            Ok(())
        }
        fn resize_session(&self, _: u64, _: u16, _: u16) -> CoreResult<()> {
            Ok(())
        }
        fn drain_output(&self, _: u64) -> CoreResult<Option<Vec<u8>>> {
            Ok(None)
        }
        fn close_session(&self, _: u64) -> CoreResult<()> {
            Ok(())
        }
    }

    impl LogService for MockProject {
        fn name(&self) -> &'static str {
            "mock-inspector-log"
        }
        fn level(&self) -> LogRecordLevel {
            LogRecordLevel::Error
        }
        fn set_level(&self, _: LogRecordLevel) {}
        fn log_dir(&self) -> PathBuf {
            PathBuf::from("logs")
        }
        fn current_log_file(&self) -> PathBuf {
            PathBuf::from("logs/test.log")
        }
        fn write(&self, _: LogRecordLevel, _: &str, _: &str) -> CoreResult<bool> {
            Ok(false)
        }
        fn recent_lines(&self, _: usize) -> CoreResult<Vec<String>> {
            Ok(Vec::new())
        }
    }

    struct MockLang(LanguageId, &'static str);
    impl LanguageToolchainService for MockLang {
        fn name(&self) -> &'static str {
            self.1
        }
        fn language(&self) -> LanguageId {
            self.0
        }
        fn detect_toolchain(
            &self,
            _: Option<&Path>,
            _: &ToolchainSettings,
        ) -> LanguageToolchainReport {
            LanguageToolchainReport {
                language: self.0,
                backend_name: self.1.to_owned(),
                available: false,
                sdk_or_root: None,
                compiler_path: None,
                package_manager_path: None,
                lsp_server_path: None,
                project_files: Vec::new(),
                notes: String::new(),
            }
        }
        fn build_command_preview(
            &self,
            _: &Path,
            _: &ToolchainSettings,
        ) -> CoreResult<Vec<String>> {
            Err(CoreError::NotImplemented(self.1))
        }
    }

    #[component]
    fn InspectorHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        view()
            .w(px(460.0))
            .h(px(900.0))
            .flex_col()
            .bg(move || theme().background)
            .child(text(store::status_message))
            .child(inspector_body())
    }

    fn sample_nodes() -> Vec<UiInspectorNode> {
        vec![
            UiInspectorNode {
                id: "root_col".to_owned(),
                widget_type: "Column".to_owned(),
                text: String::new(),
                bounds: "[0,0][1080,2400]".to_owned(),
                rect: UiRect::parse("[0,0][1080,2400]"),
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
                rect: UiRect::parse("[48,300][400,380]"),
                clickable: true,
                visible: true,
                depth: 1,
                attributes: Vec::new(),
            },
        ]
    }

    #[test]
    fn filters_inspector_nodes_and_respects_collapsed_parents() {
        let nodes = sample_nodes();
        let mut collapsed = HashSet::new();
        assert_eq!(filter_inspector_nodes(&nodes, "", &collapsed).len(), 2);

        let by_text = filter_inspector_nodes(&nodes, "confirm", &collapsed);
        assert_eq!(by_text.len(), 1);
        assert_eq!(by_text[0].0, 1);
        let by_id = filter_inspector_nodes(&nodes, "root_col", &collapsed);
        assert_eq!(by_id.len(), 1);
        assert_eq!(by_id[0].0, 0);

        collapsed.insert(0usize);
        assert_eq!(filter_inspector_nodes(&nodes, "", &collapsed).len(), 1);
        assert_eq!(
            filter_inspector_nodes(&nodes, "confirm", &collapsed).len(),
            1,
            "filtering reveals matching descendants"
        );
    }

    #[test]
    fn hit_test_and_source_queries_use_field_priorities() {
        let nodes = sample_nodes();
        assert_eq!(
            open_deveco_core::hit_test_ui_nodes(&nodes, 60, 320),
            Some(1)
        );
        let queries = source_lookup_queries(&nodes[1]);
        assert_eq!(
            queries,
            vec![
                ("submit_btn".to_owned(), 20_000),
                ("Confirm".to_owned(), 10_000),
                ("Button".to_owned(), 5_000)
            ]
        );
    }

    #[test]
    fn inspector_canvas_tree_and_props_work_in_headless() -> Result<(), String> {
        let _lock = INSPECTOR_TEST_LOCK.lock().unwrap();
        let prev = app_services();
        let _restore = RestoreServices(prev.clone());
        let calls = Arc::new(AtomicUsize::new(0));
        let queries = Arc::new(Mutex::new(Vec::<String>::new()));
        let src_path = PathBuf::from("/tmp/inspector-test/entry/src/main/ets/pages/Index.ets");
        let mock_device = Arc::new(MockDevice {
            calls: calls.clone(),
            snapshot: mock_snapshot(),
        });
        let mock_project = Arc::new(MockProject {
            queries,
            matches: vec![WorkspaceSearchMatch {
                relative_path: "entry/src/main/ets/pages/Index.ets".to_owned(),
                full_path: src_path.clone(),
                line: 18,
                column: 5,
                preview: "Button('Confirm').id('submit_btn')".to_owned(),
            }],
        });
        set_app_services(AppServices {
            ai: None,
            tests: prev.tests,
            plugins: Arc::new(open_deveco_core::plugin::NoPlugins),
            plugin_tools: Arc::new(open_deveco_core::plugin::NoTools),
            syntax: Arc::new(open_deveco_core::NoSyntax),
            lsp: mock_project.clone(),
            project: mock_project.clone(),
            sdk: mock_project.clone(),
            build: mock_project.clone(),
            device: mock_device.clone(),
            dap: mock_project.clone(),
            preview: mock_project.clone(),
            profiler: mock_project.clone(),
            terminal: mock_project.clone(),
            log: mock_project.clone(),
            cj: Arc::new(MockLang(LanguageId::Cangjie, "mock-cj")),
            rs: Arc::new(MockLang(LanguageId::Rust, "mock-rs")),
            cpp: Arc::new(MockLang(LanguageId::Cpp, "mock-cpp")),
        });

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(520.0), Points(920.0)),
            ..EngineConfig::new(Root::of::<InspectorHarness>())
        })
        .expect("headless inspector panel should start");

        app.wait_for("抓取布局树")?;
        app.wait_for("设备截屏画布")?;
        app.press("抓取布局树")?;
        app.wait_for("\"Hello Harmony\"")?;
        app.wait_for("\"Confirm\"")?;
        app.wait_for("400×800")?;
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Selected initial node (root) shows box model values in props pane.
        app.wait_for("盒模型与尺寸")?;

        // Collapsing the root hides its two children from the tree.
        app.press("id:inspector-toggle-0")?;
        app.wait_for_gone("\"Hello Harmony\"", Duration::from_millis(600))?;
        assert!(app.shows("root_col"));
        app.press("id:inspector-toggle-0")?;
        app.wait_for("\"Hello Harmony\"")?;

        // Canvas click on the Confirm button area maps to device pixels and selects that node.
        let canvas = app
            .screen()
            .layout("id:inspector-canvas")?
            .ok_or("inspector canvas should be visible")?
            .bounds;
        let rect = UiRect::parse("[48,300][240,360]").unwrap();
        let scale = canvas.size.width.0 / 400.0;
        let at =
            nsh_core::geometry::point(px(rect.left as f32 * scale), px(rect.top as f32 * scale));
        app.press_at("id:inspector-canvas", at)?;
        app.wait_for("\"Confirm\"")?;
        app.wait_for("borderRadius")?;

        // Locate source uses ProjectService search and opens the matching file.
        // The workspace root is controlled through the project service detection.
        app.press("定位源码")?;
        app.wait_for("已定位到源码 entry/src/main/ets/pages/Index.ets:18:5")?;

        Ok(())
    }
}
