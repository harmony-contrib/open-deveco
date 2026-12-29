//! ArkUI Inspector dock. Live and offline sessions share the same tree, canvas and selection.
pub(super) mod attributes;
mod depth;
mod dock;
mod session;
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use nsh_base::{h_resizable, resizable_panel, theme, v_resizable};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use nsh_core::{LineHeight, PointerEvents, PressEvent};
use open_deveco_core::{
    InspectorSource, StateBindingEntry, UiInspectorNode, UiInspectorSnapshot, UiRect,
    WorkspaceSearchMatch,
};

use crate::controls::{
    badge_pill, button, context_menu_action, empty_state_card, icon_button, item_background,
    lucide_icon, primary_icon_button, secondary_icon_button, text_field, version_badge,
    with_context_menu,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

use super::error_banner;

const MAX_OVERLAY_RECTS: usize = 160;

type SourceLookupOutcome = Result<Option<WorkspaceSearchMatch>, String>;

#[derive(Clone)]
struct InspectorPanelState {
    window_id: Option<u64>,
    filter: String,
    nodes: Vec<UiInspectorNode>,
    selected_idx: Option<usize>,
    hovered_idx: Option<usize>,
    busy: bool,
    error: Option<SharedString>,
    device: Option<String>,
    top_size: Points,
    snapshot: Option<Arc<UiInspectorSnapshot>>,
    screenshot_uri: Option<Arc<str>>,
    collapsed: HashSet<usize>,
    zoom: f32,
    fit: f32,
    viewport: (f32, f32),
    source_busy: bool,
    source_error: Option<SharedString>,
    inbox: Option<Arc<Mutex<session::Inbox>>>,
    process: Option<open_deveco_core::DeviceProcessInfo>,
    offline: Option<String>,
    textures: std::collections::BTreeMap<String, Arc<str>>,
    live: bool,
    record: bool,
    three_d: bool,
    rs: bool,
    highlighted: HashSet<String>,
    tab: dock::Tab,
    yaw: f32,
    pitch: f32,
    gap: f32,
    source_rx: Arc<Mutex<Option<Receiver<SourceLookupOutcome>>>>,
}

impl Default for InspectorPanelState {
    fn default() -> Self {
        Self {
            window_id: None,
            filter: String::new(),
            nodes: Vec::new(),
            selected_idx: None,
            hovered_idx: None,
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
            inbox: None,
            process: None,
            offline: None,
            textures: Default::default(),
            live: false,
            record: false,
            three_d: false,
            rs: false,
            highlighted: Default::default(),
            tab: dock::Tab::Attributes,
            yaw: depth::DEFAULT_YAW,
            pitch: depth::DEFAULT_PITCH,
            gap: depth::DEFAULT_GAP,
            source_rx: Arc::new(Mutex::new(None)),
        }
    }
}

fn inspector_state() -> Signal<InspectorPanelState> {
    crate::projects::local::<InspectorPanelState>()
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
        s.highlighted.clear();
        select_node(s, idx);
    });
}

fn inspector_busy() -> bool {
    inspector_state().with(|s| s.busy)
}

fn inspector_error() -> Option<SharedString> {
    inspector_state().with(|s| s.error.clone())
}

fn reset_source(s: &mut InspectorPanelState) {
    s.source_error = None;
    if s.source_busy {
        // Replies from a previous node or recording must never open an editor.
        *s.source_rx.lock().unwrap_or_else(|e| e.into_inner()) = None;
        s.source_busy = false;
    }
}

fn select_node(s: &mut InspectorPanelState, idx: usize) {
    if idx >= s.nodes.len() {
        return;
    }
    if s.selected_idx != Some(idx) {
        reset_source(s);
    }
    s.selected_idx = Some(idx);
    if !s.filter.trim().is_empty() {
        return;
    }
    let mut ancestor = parent_index(&s.nodes, idx);
    while let Some(i) = ancestor {
        s.collapsed.remove(&i);
        ancestor = parent_index(&s.nodes, i);
    }
}

fn bound(s: &InspectorPanelState, node: &UiInspectorNode) -> bool {
    s.highlighted
        .contains(node.component_id.as_ref().unwrap_or(&node.id))
}

fn inspector_top_size() -> Points {
    inspector_state().with(|s| s.top_size)
}

fn set_inspector_top_size(size: Points) {
    inspector_state().update(|s| s.top_size = size);
}

fn has_snapshot() -> bool {
    inspector_state().with(|s| s.snapshot.is_some())
}

fn effective_scale(s: &InspectorPanelState) -> f32 {
    if s.zoom > 0. { s.zoom } else { s.fit }
}

fn zoom_inspector_by(factor: f32) {
    inspector_state().update(|s| {
        if s.snapshot.is_some() && s.fit > 0. {
            s.zoom = (effective_scale(s) * factor).clamp(0.001, 4.);
        }
    });
}

fn can_fold_tree() -> bool {
    inspector_state().with(|s| !s.nodes.is_empty() && s.filter.trim().is_empty())
}

fn inspector_collapsed(idx: usize) -> bool {
    inspector_state().with(|s| s.collapsed.contains(&idx))
}

fn toggle_inspector_collapsed(idx: usize) {
    inspector_state().update(|s| {
        if !s.filter.trim().is_empty() {
            return;
        }
        if !s.collapsed.remove(&idx) {
            s.collapsed.insert(idx);
        }
    });
}

fn subtree_end(nodes: &[UiInspectorNode], idx: usize) -> usize {
    let Some(depth) = nodes.get(idx).map(|node| node.depth) else {
        return idx + 1;
    };
    let mut end = idx + 1;
    while end < nodes.len() && nodes[end].depth > depth {
        end += 1;
    }
    end
}

fn focus_inspector_subtree(idx: usize) {
    inspector_state().update(|s| {
        s.filter.clear();
        let mut ancestor = parent_index(&s.nodes, idx);
        while let Some(parent) = ancestor {
            s.collapsed.remove(&parent);
            ancestor = parent_index(&s.nodes, parent);
        }
        s.collapsed.remove(&idx);
        select_node(s, idx);
    });
}

fn expand_inspector_subtree(idx: usize) {
    inspector_state().update(|s| {
        let end = subtree_end(&s.nodes, idx);
        for item in idx..end {
            s.collapsed.remove(&item);
        }
    });
}

fn collapse_inspector_subtree(idx: usize) {
    inspector_state().update(|s| {
        let end = subtree_end(&s.nodes, idx);
        if end > idx + 1 {
            s.collapsed.insert(idx);
        }
    });
}

fn copy_node_json(node: &UiInspectorNode) {
    let json = serde_json::to_string_pretty(node).unwrap_or_default();
    store::copy_text_to_clipboard("Node JSON", json);
}

fn copy_node_attributes(node: &UiInspectorNode) {
    let text = node
        .attributes
        .iter()
        .map(|(key, value)| format!("{key}: {value}"))
        .collect::<Vec<_>>()
        .join("\n");
    store::copy_text_to_clipboard("Attributes", text);
}

fn inspector_node_menu(idx: usize, node: UiInspectorNode) -> Vec<AnyElement> {
    let profiler_node = node.clone();
    let memory_node = node.clone();
    let ux_node = node.clone();
    let json_node = node.clone();
    let attr_node = node.clone();
    let has_children = inspector_state()
        .with_untracked(|s| s.nodes.len() > idx + 1 && s.nodes[idx + 1].depth > s.nodes[idx].depth);
    vec![
        context_menu_action(
            Some(Lucide::Activity),
            tr("inspector.show_in_profiler"),
            None,
            || false,
            move || crate::panels::profiler::show_inspector_node(profiler_node.clone()),
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::MemoryStick),
            tr("inspector.inspect_memory"),
            None,
            || false,
            move || crate::panels::profiler::inspect_inspector_memory(memory_node.clone()),
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::ShieldCheck),
            tr("inspector.run_ux_detect"),
            None,
            || false,
            move || crate::panels::quality::run_ux_detect_from_inspector(ux_node.clone()),
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::FileCode),
            tr("panels.inspector_locate_source"),
            None,
            || inspector_state().with(|s| s.source_busy),
            move || {
                inspector_state().update(|s| {
                    if idx < s.nodes.len() {
                        select_node(s, idx);
                    }
                });
                locate_selected_source();
            },
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::Crosshair),
            tr("inspector.focus_subtree"),
            None,
            || false,
            move || focus_inspector_subtree(idx),
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::ChevronsUpDown),
            tr("inspector.expand_subtree"),
            None,
            move || !has_children,
            move || expand_inspector_subtree(idx),
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::ChevronsDownUp),
            tr("inspector.collapse_subtree"),
            None,
            move || !has_children,
            move || collapse_inspector_subtree(idx),
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::Copy),
            tr("inspector.copy_node_json"),
            None,
            || false,
            move || copy_node_json(&json_node),
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::ClipboardPaste),
            tr("inspector.copy_attributes"),
            None,
            || false,
            move || copy_node_attributes(&attr_node),
        )
        .into_element(),
    ]
}

fn selected_node_menu() -> Vec<AnyElement> {
    let Some(node) = selected_inspector_node() else {
        return Vec::new();
    };
    let Some(idx) = inspector_state().with_untracked(|s| s.selected_idx) else {
        return Vec::new();
    };
    inspector_node_menu(idx, node)
}

fn binding_nodes<'a>(
    snapshot: &'a UiInspectorSnapshot,
    entry: &StateBindingEntry,
) -> Vec<&'a UiInspectorNode> {
    snapshot
        .nodes
        .iter()
        .chain(snapshot.rs_nodes.iter())
        .filter(|node| {
            node.component_id.as_deref().is_some_and(|id| {
                id == entry.owner_id || entry.component_ids.iter().any(|wanted| wanted == id)
            }) || entry.component_ids.iter().any(|wanted| wanted == &node.id)
        })
        .collect()
}

fn binding_source_hint(entry: &StateBindingEntry) -> Option<InspectorSource> {
    inspector_state().with(|s| {
        let snapshot = s.snapshot.as_ref()?;
        binding_nodes(snapshot, entry)
            .into_iter()
            .find_map(|node| node.debug_line.clone())
    })
}

struct BindingSource {
    full_path: std::path::PathBuf,
    relative: String,
    line: u32,
    column: u32,
}

fn resolve_binding_source(entry: &StateBindingEntry) -> Option<BindingSource> {
    let project = app_services().project;
    if let Some(hint) = binding_source_hint(entry)
        && let Some((relative, path)) = match_source(&hint.file, store::search_files())
    {
        let content = project.read_project_file(&path).unwrap_or_default();
        let (line, column) =
            declaration_position(&content, entry, &entry.name).unwrap_or((hint.line, hint.column));
        return Some(BindingSource {
            full_path: path,
            relative,
            line,
            column,
        });
    }
    let root = store::current_project_root();
    if entry.name.trim().is_empty() {
        return None;
    }
    let matches = project
        .search_workspace_text(&root, &entry.name, false, 64)
        .ok()?;
    let mut best: Option<(WorkspaceSearchMatch, usize)> = None;
    for found in matches.into_iter().filter(|m| {
        let path = m.relative_path.to_ascii_lowercase();
        path.ends_with(".ets") || path.ends_with(".ts") || path.ends_with(".etsx")
    }) {
        let preview = found.preview.to_lowercase();
        let name = entry.name.to_lowercase();
        let decorator = entry.decorator.to_lowercase();
        if !preview.contains(&name) {
            continue;
        }
        let mut score = 50usize;
        if !decorator.is_empty() && preview.contains(&decorator) {
            score += 100;
        } else if preview.contains('@') {
            score += 20;
        }
        if preview.contains(&format!("{name}:"))
            || preview.contains(&format!("{name} :"))
            || preview.contains(&format!("{name} ="))
        {
            score += 30;
        }
        if best
            .as_ref()
            .is_none_or(|(_, best_score)| score > *best_score)
        {
            best = Some((found, score));
        }
    }
    let (found, _) = best?;
    let column = if found.column > 0 {
        found.column
    } else {
        found.preview.find(&entry.name).map_or(1, |byte| {
            found.preview[..byte].encode_utf16().count() as u32 + 1
        })
    };
    Some(BindingSource {
        full_path: found.full_path,
        relative: found.relative_path,
        line: found.line,
        column,
    })
}

/// Lightweight hint-only location for rendering the bindings list without
/// performing synchronous file reads or full-workspace searches during render.
pub(super) fn binding_location_hint(entry: &StateBindingEntry) -> Option<String> {
    let hint = binding_source_hint(entry)?;
    Some(format!("{}:{}:{}", hint.file, hint.line, hint.column))
}

#[cfg(test)]
pub(super) fn binding_location(entry: &StateBindingEntry) -> Option<String> {
    resolve_binding_source(entry)
        .map(|source| format!("{}:{}:{}", source.relative, source.line, source.column))
}

fn declaration_position(
    content: &str,
    entry: &StateBindingEntry,
    needle: &str,
) -> Option<(u32, u32)> {
    let lines: Vec<&str> = content.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let Some(byte) = line.find(needle) else {
            continue;
        };
        let before = line[..byte].chars().next_back();
        let after = line[byte + needle.len()..].chars().next();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_')
            || after.is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }
        let decorator = entry.decorator.trim();
        let previous = i
            .checked_sub(1)
            .and_then(|p| lines.get(p))
            .copied()
            .unwrap_or("");
        let has_decorator = decorator.is_empty()
            || line.contains(decorator)
            || previous.contains(decorator)
            || [
                "@State",
                "@Link",
                "@Prop",
                "@Provide",
                "@Consume",
                "@ObjectLink",
                "@Watch",
            ]
            .iter()
            .any(|item| line.contains(item) || previous.contains(item));
        let looks_declaration = line.contains(':') || line.contains('=') || line.contains('(');
        if has_decorator && looks_declaration {
            let column = line[..byte].encode_utf16().count() as u32 + 1;
            return Some((i as u32 + 1, column));
        }
    }
    None
}

pub(super) fn jump_binding_source(entry: &StateBindingEntry) -> bool {
    let Some(source) = resolve_binding_source(entry) else {
        return false;
    };
    store::open_diagnostic_location(source.full_path, source.line, source.column);
    store::set_status_custom(format!(
        "{} {}:{}:{}",
        tr("inspector.jump_declaration")(),
        source.relative,
        source.line,
        source.column
    ));
    true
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

fn filtered_inspector_nodes() -> Vec<(usize, UiInspectorNode)> {
    inspector_state().with(|s| filter_inspector_nodes(&s.nodes, &s.filter, &s.collapsed))
}

fn filter_inspector_nodes(
    nodes: &[UiInspectorNode],
    raw_filter: &str,
    collapsed: &HashSet<usize>,
) -> Vec<(usize, UiInspectorNode)> {
    let query = raw_filter.trim().to_ascii_lowercase();
    let mut hidden_below = None;
    nodes
        .iter()
        .enumerate()
        .filter(|(idx, node)| {
            // Pre-order makes a folded subtree a single contiguous range.
            if query.is_empty() {
                if hidden_below.is_some_and(|depth| node.depth > depth) {
                    return false;
                }
                hidden_below = collapsed.contains(idx).then_some(node.depth);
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

fn selected_inspector_node() -> Option<UiInspectorNode> {
    inspector_state().with(|s| s.selected_idx.and_then(|idx| s.nodes.get(idx)).cloned())
}

fn compute_fit(avail_w: f32, avail_h: f32, sw: u32, sh: u32) -> f32 {
    if avail_w <= 16. || avail_h <= 16. {
        return 1.;
    }
    ((avail_w - 16.0).max(1.0) / sw.max(1) as f32)
        .min((avail_h - 16.0).max(1.0) / sh.max(1) as f32)
        .clamp(0.001, 1.0)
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

// Treat paths in a device reply or archive as hints, never as arbitrary files to open.
fn match_source(
    file: &str,
    files: Vec<(String, std::path::PathBuf)>,
) -> Option<(String, std::path::PathBuf)> {
    use std::path::{Component, Path};
    let normalized = file.replace('\\', "/");
    let file = Path::new(&normalized);
    if file
        .components()
        .any(|part| matches!(part, Component::ParentDir))
        || !is_ets_source(&normalized)
    {
        return None;
    }
    let mut matches = files.into_iter().filter(|(relative, _)| {
        let relative = relative.replace('\\', "/");
        !relative.is_empty() && (file.ends_with(&relative) || Path::new(&relative).ends_with(file))
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn locate_selected_source() {
    if inspector_state().with(|s| s.source_busy) {
        return;
    }
    let Some(node) = selected_inspector_node() else {
        return;
    };
    let root = store::current_project_root();
    if let Some(source) = &node.debug_line {
        if let Some((relative, path)) = match_source(&source.file, store::search_files()) {
            let label = format!(
                "{} {}:{}:{}",
                tr("panels.inspector_source_found")(),
                relative,
                source.line,
                source.column
            );
            store::open_diagnostic_location(path, source.line, source.column);
            store::set_status_custom(label);
            inspector_state().update(|s| s.source_error = None);
        } else {
            inspector_state()
                .update(|s| s.source_error = Some(tr("panels.inspector_source_missing")()));
        }
        return;
    }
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
        let mut failure = None;
        for (query, bonus) in &queries {
            let matches = match services
                .project
                .search_workspace_text(&root, query, false, 64)
            {
                Ok(matches) => matches,
                Err(err) => {
                    failure = Some(err.to_string());
                    continue;
                }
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
        let _ = tx.send(match (best, failure) {
            (Some((_, found)), _) => Ok(Some(found)),
            (None, Some(err)) => Err(err),
            (None, None) => Ok(None),
        });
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
            store::open_diagnostic_location(found.full_path, found.line, found.column);
            // Navigation posts its own status. Keep the inspector's relative source label.
            store::set_status_custom(
                tr("panels.inspector_source_found")().to_string() + " " + &label,
            );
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

fn reveal() {
    if !store::BottomTab::Inspector.visible() {
        store::select_bottom_stripe_tab(store::BottomTab::Inspector);
    }
}

pub(super) fn inspect_quality_node(snapshot: &UiInspectorSnapshot, index: usize) {
    reveal();
    session::show_quality(snapshot, index);
}

pub(crate) fn open_archive(path: std::path::PathBuf) {
    reveal();
    session::load(path);
}

pub(crate) fn show_bindings() {
    reveal();
    inspector_state().update(|s| s.tab = dock::Tab::Binding);
}

pub(crate) fn inspect_current_device() {
    reveal();
    session::start(false);
}

pub fn inspector_body() -> impl IntoElement {
    cleanup(|| untracked(session::stop));
    let screen = computed(store::emulator::controls::screen);
    effect(move || {
        if screen.get().is_some() {
            untracked(|| {
                // Live sessions already stream size changes. Leave recordings
                // and standalone offline snapshots untouched.
                if inspector_state().with_untracked(|s| {
                    !s.live
                        && !s.busy
                        && s.offline.is_none()
                        && s.device.as_deref() == Some(session::device().as_str())
                }) {
                    session::start(false);
                }
            });
        }
    });
    let _poll = set_interval(Duration::from_millis(80), || {
        session::poll();
        poll_source_lookup();
    });
    let compact = signal(false);
    view()
        .w_full()
        .h_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .overflow_hidden()
        .on_layout(move |bounds: &Bounds<Points>| {
            let next = bounds.size.width.0 < 760.;
            if compact.get_untracked() != next {
                compact.set(next);
            }
        })
        .child(
            super::tool_header()
                .child(super::panel_title(store::BottomTab::Inspector))
                .child(icon_button(
                    Lucide::Activity,
                    tr("quality.graphics"),
                    || false,
                    super::quality::graphics,
                ))
                .child(view().flex_1())
                .child(super::maximize_button())
                .child(super::hide_tool()),
        )
        .child(when(
            || inspector_error().is_some(),
            || error_banner(|| inspector_error().unwrap_or_default()),
        ))
        .child(
            when(
                move || compact.get(),
                || {
                    v_resizable()
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .on_resize(|sizes: &Vec<Points>| {
                            if let Some(&tree) = sizes.get(1) {
                                set_inspector_top_size(tree)
                            }
                        })
                        .child(
                            resizable_panel()
                                .size(Some(px(260.)))
                                .size_range(px(90.)..px(600.))
                                .child(dock::center(true)),
                        )
                        .child(
                            resizable_panel()
                                .size(|| Some(inspector_top_size()))
                                .size_range(px(60.)..px(480.))
                                .child(inspector_tree_pane()),
                        )
                        .child(resizable_panel().child(dock::details()))
                },
            )
            .otherwise(|| {
                h_resizable()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(
                        resizable_panel()
                            .size(Some(px(240.)))
                            .size_range(px(165.)..px(560.))
                            .child(inspector_tree_pane()),
                    )
                    .child(
                        resizable_panel()
                            .size_range(px(236.)..px(8192.))
                            .child(dock::center(false)),
                    )
                    .child(
                        resizable_panel()
                            .size(Some(px(340.)))
                            .size_range(px(270.)..px(760.))
                            .child(dock::details()),
                    )
            }),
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
                crate::theme::warning().opacity(0.75)
            }
        })
        .bg(move || {
            if selected {
                theme().primary.opacity(0.15)
            } else {
                crate::theme::warning().opacity(0.04)
            }
        })
        .pointer_events(PointerEvents::None)
}

fn canvas_size_input() -> String {
    inspector_state().with(|s| {
        let Some(snap) = s.snapshot.as_ref() else {
            return String::new();
        };
        let (w, h) = snapshot_screen_size(snap);
        format!("{w}×{h}")
    })
}

fn inspector_canvas() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_1()
        .min_h(px(0.))
        .flex_col()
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
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(when(has_snapshot, ||
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(icon_button(
                            Lucide::ZoomOut,
                            tr("panels.preview_minus"),
                            || false,
                            move || zoom_inspector_by(0.8),
                        ).test_id("inspector.zoom-out").disabled(|| !has_snapshot() || inspector_state().with(|s| effective_scale(s) <= 0.001)))
                        .child(icon_button(
                            Lucide::ZoomIn,
                            tr("panels.preview_plus"),
                            || false,
                            move || zoom_inspector_by(1.25),
                        ).test_id("inspector.zoom-in").disabled(|| !has_snapshot() || inspector_state().with(|s| effective_scale(s) >= 4.)))
                        .child(icon_button(
                            Lucide::Scan,
                            tr("panels.preview_fit"),
                            || false,
                            move || {
                                inspector_state().update(|s| {
                                    s.zoom = 0.0;
                                })
                            },
                        ).test_id("inspector.zoom-fit").disabled(|| !has_snapshot()))
                        .child(version_badge(move || {
                            SharedString::from(canvas_size_input())
                        })),
                )),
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
                        scroll().horizontal().w_full().child(
                            view()
                                .min_w(|| inspector_state().with(|s| px(s.viewport.0)))
                                .min_h(|| inspector_state().with(|s| px(s.viewport.1)))
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .p_2()
                                .child(dynamic(move || {
                                    let data = inspector_state().with(|s| {
                                        let snap = s.snapshot.as_ref()?;
                                        let (screen_w, screen_h) = snapshot_screen_size(snap);
                                        let scale = effective_scale(s);
                                        let mut boxes = Vec::new();
                                        if let Some(rect) = s
                                            .selected_idx
                                            .and_then(|idx| s.nodes.get(idx))
                                            .and_then(|node| node.rect)
                                        {
                                            boxes.push((rect, true));
                                        }
                                        let hovered = s
                                            .hovered_idx
                                            .filter(|idx| Some(*idx) != s.selected_idx)
                                            .and_then(|idx| s.nodes.get(idx))
                                            .and_then(|node| {
                                                node.rect.map(|r| (r, node.widget_type.clone()))
                                            });
                                        for (idx, node) in s.nodes.iter().enumerate() {
                                            if Some(idx) == s.selected_idx {
                                                continue;
                                            }
                                            let highlighted = bound(s, node);
                                            if node.visible
                                                && (highlighted || boxes.len() < MAX_OVERLAY_RECTS)
                                                && let Some(rect) = node.rect
                                            {
                                                boxes.push((rect, highlighted));
                                            }
                                        }
                                        Some((
                                            screen_w,
                                            screen_h,
                                            scale,
                                            boxes,
                                            hovered,
                                            s.screenshot_uri.clone(),
                                        ))
                                    });
                                    let Some((screen_w, screen_h, scale, boxes, hovered, screenshot_uri)) = data
                                    else {
                                        let devices = store::devices();
                                        let online_count = devices
                                            .iter()
                                            .filter(|d| d.state == open_deveco_core::DeviceState::Online)
                                            .count();
                                        let status_text = if online_count > 0 {
                                            format!("{}: {online_count}", tr("panels.inspector_online_devices")())
                                        } else {
                                            tr("status.no_hdc_device")().to_string()
                                        };
                                        return view()
                                            .w_full()
                                            .py_4()
                                            .justify_center()
                                            .items_center()
                                            .child(
                                                view()
                                                    .flex_col()
                                                    .items_center()
                                                    .gap_2()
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
                                                    )
                                                    .child(
                                                        text(status_text)
                                                            .text_size(px(11.0))
                                                            .text_color(move || {
                                                                if online_count > 0 {
                                                                    crate::theme::link()
                                                                } else {
                                                                    theme().muted_foreground
                                                                }
                                                            }),
                                                    )
                                                    .child(
                                                        view()
                                                            .flex_row()
                                                            .flex_wrap()
                                                            .justify_center()
                                                            .gap_2()
                                                            .child(
                                                                secondary_icon_button(
                                                                    Lucide::Smartphone,
                                                                    tr("panels.inspector_open_devices"),
                                                                    store::open_device_window,
                                                                )
                                                                .test_id("inspector.open-devices"),
                                                            )
                                                            .child(
                                                                secondary_icon_button(
                                                                    Lucide::Upload,
                                                                    tr("panels.inspector_import_snapshot"),
                                                                    session::pick,
                                                                )
                                                                .test_id("inspector.import-snapshot"),
                                                            ),
                                                    ),
                                            )
                                            .into_element();
                                    };

                                    let mut canvas = view()
                                        .relative()
                                        .flex_shrink_0()
                                        .w(px(screen_w as f32 * scale))
                                        .h(px(screen_h as f32 * scale))
                                        .bg(|| color(crate::theme::role("preview-surface")))
                                        .rounded(px(4.0))
                                        .overflow_hidden();

                                    if let Some(uri) = screenshot_uri {
                                        canvas = canvas.child(
                                            image(ImageSrc::from(SharedString::from(uri)))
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
                                                        .text_color(|| {
                                                            color(crate::theme::role("preview-content"))
                                                        }),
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

                                    if let Some((rect, widget_type)) = hovered {
                                        let width = screen_w.max(1) as f32;
                                        let height = screen_h.max(1) as f32;
                                        let left = (rect.left as f32 / width).clamp(0.0, 1.0);
                                        let top = (rect.top as f32 / height).clamp(0.0, 1.0);
                                        let right = (rect.right as f32 / width).clamp(0.0, 1.0);
                                        let bottom = (rect.bottom as f32 / height).clamp(0.0, 1.0);
                                        let badge_top = if rect.top > 24 {
                                            relative(((rect.top - 22) as f32 / height).clamp(0.0, 0.95))
                                        } else {
                                            relative(((rect.top + 2) as f32 / height).clamp(0.0, 0.95))
                                        };
                                        canvas = canvas
                                            .child(
                                                view()
                                                    .absolute()
                                                    .left(relative(left))
                                                    .top(relative(top))
                                                    .w(relative((right - left).max(0.0)))
                                                    .h(relative((bottom - top).max(0.0)))
                                                    .border_1()
                                                    .border_dashed()
                                                    .border_color(crate::theme::warning)
                                                    .bg(|| crate::theme::warning().opacity(0.12))
                                                    .pointer_events(PointerEvents::None),
                                            )
                                            .child(
                                                view()
                                                    .absolute()
                                                    .left(relative(left.clamp(0.0, 0.72)))
                                                    .top(badge_top)
                                                    .px_1()
                                                    .rounded(px(3.0))
                                                    .bg(|| theme().popover)
                                                    .border_1()
                                                    .border_color(|| theme().border)
                                                    .pointer_events(PointerEvents::None)
                                                    .child(
                                                        text(format!(
                                                            "{widget_type} · {}×{}",
                                                            rect.width(),
                                                            rect.height()
                                                        ))
                                                        .text_size(px(10.0))
                                                        .text_color(|| theme().popover_foreground),
                                                    ),
                                            );
                                    }

                                    let drawn =
                                        signal((screen_w as f32 * scale, screen_h as f32 * scale));
                                    let canvas_hit = view()
                                            .test_id("inspector-canvas")
                                            .on_layout(move |bounds: &Bounds<Points>| {
                                                drawn.set((bounds.size.width.0, bounds.size.height.0))
                                            })
                                            .absolute()
                                            .inset_0()
                                            .on_mouse_move(move |e: &nsh_core::MouseEvent| {
                                                let (width, height) = drawn.get_untracked();
                                                let (x, y) = (e.position.x.0, e.position.y.0);
                                                if !(0.0..width).contains(&x)
                                                    || !(0.0..height).contains(&y)
                                                {
                                                    return;
                                                }
                                                let x = (x / width * screen_w as f32)
                                                    .round()
                                                    .min(screen_w as f32 - 1.)
                                                    as i32;
                                                let y = (y / height * screen_h as f32)
                                                    .round()
                                                    .min(screen_h as f32 - 1.)
                                                    as i32;
                                                let hit = hit_test_canvas(x, y);
                                                inspector_state().update(|s| {
                                                    if s.hovered_idx != hit {
                                                        s.hovered_idx = hit;
                                                    }
                                                });
                                            })
                                            .on_mouse_leave(move |_: &nsh_core::MouseEvent| {
                                                inspector_state().update(|s| s.hovered_idx = None);
                                            })
                                            .on_press(move |e: &PressEvent| {
                                                // NSH rounds the final layout to physical pixels.
                                                // Invert those actual bounds, not the requested fit.
                                                let (width, height) = drawn.get_untracked();
                                                let (x, y) = (e.position.x.0, e.position.y.0);
                                                if !(0.0..width).contains(&x)
                                                    || !(0.0..height).contains(&y)
                                                {
                                                    return;
                                                }
                                                let x = (x / width * screen_w as f32)
                                                    .round()
                                                    .min(screen_w as f32 - 1.)
                                                    as i32;
                                                let y = (y / height * screen_h as f32)
                                                    .round()
                                                    .min(screen_h as f32 - 1.)
                                                    as i32;
                                                let Some(idx) = hit_test_canvas(x, y) else {
                                                    return;
                                                };
                                                set_inspector_selected_idx(idx);
                                            });
                                    canvas = canvas.child(with_context_menu(
                                        canvas_hit,
                                        selected_node_menu(),
                                    ));

                                    canvas.into_element()
                                })),
                        ),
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
    let rows = crate::controls::rows::Rows::new();
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .overflow_hidden()
        .child(dock::tree_header())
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
                            || {
                                inspector_state()
                                    .with(|s| s.snapshot.is_some() && s.nodes.is_empty())
                            },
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
                                    "{orig_idx}:{}:{}:{}:{}:{}:{}:{:?}:{:?}",
                                    n.depth,
                                    n.widget_type,
                                    n.id,
                                    n.text,
                                    n.bounds,
                                    n.clickable,
                                    n.memory_bytes,
                                    n.pixel_map
                                )
                            },
                            move |item, rank| {
                                let (orig_idx, node) = item.get_untracked();
                                let menu_node = node.clone();
                                let indent = px((node.depth.min(10) * 12) as f32 + 6.0);
                                let selected = move || {
                                    inspector_state().with(|s| {
                                        s.selected_idx == Some(orig_idx)
                                            || s.nodes
                                                .get(orig_idx)
                                                .is_some_and(|node| bound(s, node))
                                    })
                                };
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
                                    s.nodes
                                        .get(orig_idx + 1)
                                        .is_some_and(|next| next.depth > node.depth)
                                });
                                let anchor = element_ref();
                                anchor.on_focus_in(move || set_inspector_selected_idx(orig_idx));
                                effect(move || {
                                    if inspector_selected_idx() == Some(orig_idx) {
                                        anchor.reveal(Default::default());
                                    }
                                });

                                let row = rows
                                    .node(
                                        move || rank.get(),
                                        node.depth,
                                        anchor,
                                        move || {
                                            (has_children && can_fold_tree())
                                                .then(|| !inspector_collapsed(orig_idx))
                                        },
                                        move || toggle_inspector_collapsed(orig_idx),
                                    )
                                    .test_id(&format!("inspector-node-{orig_idx}"))
                                    .selected(selected)
                                    .on_press(move || {
                                        anchor.focus();
                                        set_inspector_selected_idx(orig_idx);
                                    })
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
                                            .child(when(
                                                move || has_children && can_fold_tree(),
                                                move || {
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
                                                        ))
                                                },
                                            ))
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
                                            .when(node.oversized_image(), |v| {
                                                v.child(badge_pill(
                                                    tr("inspector.oversized"),
                                                    crate::theme::warning,
                                                ))
                                            })
                                            .when_some(node.memory_bytes, |v, b| {
                                                v.child(badge_pill(format!("{b} B"), || {
                                                    theme().ring
                                                }))
                                            })
                                            .when(clickable, |v| {
                                                v.child(badge_pill(
                                                    tr("inspector.click"),
                                                    crate::theme::success,
                                                ))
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
                                    });
                                with_context_menu(row, inspector_node_menu(orig_idx, menu_node))
                            },
                        )),
                ),
        )
}

fn inspector_props_pane() -> impl IntoElement {
    let filter = attributes::Filter::new();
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
                                .test_id("inspector.locate")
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
        .child(view().px_2().py_1().w_full().child(filter.input()))
        .child(when(
            || inspector_state().with(|s| s.source_error.is_some()),
            || {
                view()
                    .w_full()
                    .min_w(px(0.))
                    .flex_row()
                    .items_center()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .bg(|| theme().destructive.opacity(0.08))
                    .child(
                        scroll().flex_1().min_w(px(0.)).max_h(px(52.)).child(
                            text(|| {
                                inspector_state()
                                    .with(|s| s.source_error.clone().unwrap_or_default())
                            })
                            .test_id("inspector.source-error")
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().destructive),
                        ),
                    )
                    .child(
                        icon_button(
                            Lucide::X,
                            tr("modals.close"),
                            || false,
                            || inspector_state().update(|s| s.source_error = None),
                        )
                        .test_id("inspector.dismiss-error"),
                    )
            },
        ))
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(dynamic(move || match selected_inspector_node() {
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
                            (nsh_core::t!("inspector.node_id"), display_or_dash(&node.id)),
                            (
                                nsh_core::t!("inspector.node_type"),
                                display_or_dash(&node.widget_type),
                            ),
                            (nsh_core::t!("inspector.text"), display_or_dash(&node.text)),
                            (
                                nsh_core::t!("inspector.bounds"),
                                display_or_dash(&node.bounds),
                            ),
                            (nsh_core::t!("inspector.depth"), node.depth.to_string()),
                            (
                                nsh_core::t!("inspector.clickable"),
                                nsh_core::t!(if node.clickable {
                                    "debugger.yes"
                                } else {
                                    "debugger.no"
                                }),
                            ),
                            (
                                nsh_core::t!("inspector.visible"),
                                nsh_core::t!(if node.visible {
                                    "debugger.yes"
                                } else {
                                    "debugger.no"
                                }),
                            ),
                        ];

                        let mut col = view().w_full().min_w(px(0.0)).p_2().flex_col().gap_1();
                        if filter.searching() {
                            return col.child(filter.groups(node.attributes)).into_element();
                        }
                        if let Some(rect) = rect {
                            col = col
                                .child(
                                    text(tr("panels.inspector_box_model"))
                                        .text_size(px(10.5))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(filter.box_model(&node))
                                .child(inspector_kv_row(
                                    "x, y".into(),
                                    format!("{}, {}", rect.left, rect.top),
                                    false,
                                ))
                                .child(inspector_kv_row(
                                    nsh_core::t!("inspector.width"),
                                    rect.width().to_string(),
                                    false,
                                ))
                                .child(inspector_kv_row(
                                    nsh_core::t!("inspector.height"),
                                    rect.height().to_string(),
                                    false,
                                ));
                        }
                        for (k, v) in core_rows {
                            col = col.child(inspector_kv_row(k, v, true));
                        }
                        if let Some(source) = node.debug_line.as_ref() {
                            col = col.child(inspector_kv_row(
                                "$debugLine".into(),
                                format!("{}:{}:{}", source.file, source.line, source.column),
                                true,
                            ));
                        }
                        if let Some(bytes) = node.memory_bytes {
                            col = col.child(inspector_kv_row(
                                tr_string("inspector.memory")(),
                                format!("{bytes} B"),
                                true,
                            ));
                        }
                        if let Some((w, h)) = node.pixel_map {
                            col = col.child(inspector_kv_row(
                                "PixelMap".into(),
                                format!("{w}×{h}"),
                                true,
                            ));
                            if node.oversized_image() {
                                col = col.child(badge_pill(tr("inspector.oversized"), || {
                                    crate::theme::warning()
                                }));
                            }
                        }
                        col = col.child(filter.groups(node.attributes.clone()));
                        let actions = app_services().device.plugin_inspector_actions();
                        let decorations = inspector_state().with(|s| {
                            s.snapshot
                                .as_ref()
                                .map(|snap| snap.plugin_decorations.clone())
                                .unwrap_or_default()
                        });
                        if !actions.is_empty() || !decorations.is_empty() {
                            let mut ext_box = view()
                                .test_id("inspector.plugin-actions")
                                .w_full()
                                .flex_col()
                                .gap_1()
                                .pt_2()
                                .child(
                                    text(tr("inspector.plugin_actions"))
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(|| theme().ring),
                                );
                            if !actions.is_empty() {
                                let mut buttons = view().w_full().flex_row().flex_wrap().gap_1();
                                for spec in actions {
                                    let action_id = spec.id.clone();
                                    let title = spec.title.clone();
                                    let allowed = spec.matches_widget(&node.widget_type);
                                    let node_for_click = node.clone();
                                    buttons = buttons.child(
                                        crate::controls::secondary_button(title, move || {
                                            let Some(snap) = inspector_state()
                                                .with_untracked(|s| s.snapshot.clone())
                                            else {
                                                return;
                                            };
                                            let device_id = session::device();
                                            match app_services().device.run_plugin_inspector_action(
                                                &action_id,
                                                &device_id,
                                                &snap,
                                                Some(&node_for_click),
                                            ) {
                                                Ok(dec) => inspector_state().update(|s| {
                                                    s.highlighted
                                                        .extend(dec.highlights.iter().cloned());
                                                    if let Some(ref mut current) = s.snapshot {
                                                        let mut_snap = Arc::make_mut(current);
                                                        mut_snap.plugin_decorations.retain(|d| {
                                                            d.action_id != dec.action_id
                                                        });
                                                        mut_snap.plugin_decorations.push(dec);
                                                    }
                                                }),
                                                Err(e) => inspector_state().update(|s| {
                                                    s.source_error = Some(e.to_string().into());
                                                }),
                                            }
                                        })
                                        .test_id(&format!("inspector.plugin-action.{}", spec.id))
                                        .disabled(move || !allowed),
                                    );
                                }
                                ext_box = ext_box.child(buttons);
                            }
                            for dec in decorations {
                                let badge = dec
                                    .status_badge
                                    .as_deref()
                                    .filter(|b| !b.is_empty())
                                    .map(|b| format!(" [{b}]"))
                                    .unwrap_or_default();
                                ext_box = ext_box.child(inspector_kv_row(
                                    format!("{}{badge}", dec.title),
                                    dec.summary,
                                    true,
                                ));
                                for (k, v) in dec.attributes {
                                    ext_box = ext_box.child(inspector_kv_row(k, v, true));
                                }
                            }
                            col = col.child(ext_box);
                        }
                        col.into_element()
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

fn display_or_dash(val: &str) -> String {
    if val.trim().is_empty() {
        "-".to_owned()
    } else {
        val.to_owned()
    }
}

pub(in crate::panels) fn inspector_kv_row(
    key: String,
    val: String,
    highlight_key: bool,
) -> impl IntoElement {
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
        DebugSessionConfig, DebugSessionHandle, DeviceInfo, DeviceService, DeviceState, Diagnostic,
        LanguageId, LanguageToolchainReport, LanguageToolchainService, LogRecordLevel, LogService,
        LspService, OutlineSymbol, PreviewService, PreviewState, ProfileSampleKind,
        ProfilerService, ProjectInfo, ProjectService, ProjectTreeItem, RecentProjectRecord,
        ResourceEntry, SdkDownloadProgress, SdkInstalledVersion, SdkPackageInfo, SdkService,
        TerminalService, ToolchainSettings, UiInspectorSnapshot, WorkspaceSearchMatch,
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
                ..Default::default()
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
                ..Default::default()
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
                ..Default::default()
            },
        ];
        UiInspectorSnapshot {
            nodes,
            screenshot_png: Some(tiny_png()),
            screen_width: 400,
            screen_height: 800,
            captured_at_ms: 123,
            bindings: vec![open_deveco_core::StateBindingEntry {
                owner_id: "root_col".into(),
                decorator: "@State".into(),
                name: "label".into(),
                value: "Ready".into(),
                component_ids: vec!["submit_btn".into(), "title".into()],
            }],
            rs_nodes: vec![UiInspectorNode {
                widget_type: "RSCanvas".into(),
                id: "rs-1".into(),
                component_id: Some("submit_btn".into()),
                ..Default::default()
            }],
            ..Default::default()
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
            Ok(vec![DeviceInfo {
                id: "third".into(),
                name: "Phone".into(),
                is_emulator: false,
                state: DeviceState::Online,
            }])
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn capture_ui_inspector(&self, id: &str) -> CoreResult<UiInspectorSnapshot> {
            assert_eq!(id, "third");
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.snapshot.clone())
        }
        fn list_processes(&self, _: &str) -> CoreResult<Vec<open_deveco_core::DeviceProcessInfo>> {
            Ok([(11, "system"), (42, "org.alpha"), (71, "org.beta")]
                .into_iter()
                .map(|(pid, name)| open_deveco_core::DeviceProcessInfo {
                    pid,
                    bundle_name: name.into(),
                    user: String::new(),
                })
                .collect())
        }
        fn watch_ui_inspector(
            &self,
            _: &str,
            _: u32,
            _: &dyn Fn() -> Option<open_deveco_core::InspectorOptions>,
            _: &mut dyn FnMut(UiInspectorSnapshot, Option<String>),
        ) -> CoreResult<()> {
            // A selected process may exit before it has produced its first frame.
            Ok(())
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
                arkui_x: None,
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
        store::refresh_devices();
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
                ..Default::default()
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
                ..Default::default()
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
    fn fit_keeps_tall_screens_inside_a_short_dock() {
        for (w, h) in [(360, 640), (1440, 3200), (2160, 3840)] {
            let scale = compute_fit(440., 130., w, h);
            assert!(h as f32 * scale + 16. <= 130.001);
            assert!(w as f32 * scale + 16. <= 440.001);
        }
    }

    #[test]
    fn source_hints_only_select_unambiguous_project_files() {
        let first = ("entry/pages/Index.ets".into(), PathBuf::from("a"));
        let second = ("other/pages/Index.ets".into(), PathBuf::from("b"));
        let files = vec![first.clone(), second];
        assert!(match_source("../entry/pages/Index.ets", files.clone()).is_none());
        assert!(match_source("pages/Index.ets", files.clone()).is_none());
        assert_eq!(
            match_source("build/entry/pages/Index.ets", files),
            Some(first)
        );
    }

    #[component]
    fn DisconnectedInspector() -> impl IntoElement {
        store::set_run_targets(vec!["first".into(), "second".into()]);
        inspector_harness()
    }

    #[test]
    fn inspector_rejects_unchecked_device_after_all_targets_disconnect() -> Result<(), String> {
        let _lock = INSPECTOR_TEST_LOCK.lock().unwrap();
        let mut services = app_services();
        let _restore = RestoreServices(services.clone());
        let calls = Arc::new(AtomicUsize::new(0));
        services.device = Arc::new(MockDevice {
            calls: calls.clone(),
            snapshot: mock_snapshot(),
        });
        set_app_services(services);
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(520.0), Points(920.0)),
            ..EngineConfig::new(Root::of::<DisconnectedInspector>())
        })
        .unwrap();
        app.wait_for("已检测到设备数量: 1")?;
        app.press("id:inspector-process")?;
        app.wait_for("请选择在线设备。")?;
        app.press_key("escape")?;
        app.wait_for_gone("请选择在线设备。", Duration::from_millis(600))?;
        app.press("抓取布局树")?;
        app.wait_for("请选择在线设备。")?;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        Ok(())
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
            matches: vec![
                WorkspaceSearchMatch {
                    relative_path: "entry/src/main/ets/pages/Index.ets".to_owned(),
                    full_path: src_path.clone(),
                    line: 18,
                    column: 5,
                    preview: "Button('Confirm').id('submit_btn')".to_owned(),
                },
                WorkspaceSearchMatch {
                    relative_path: "entry/src/main/ets/pages/Index.ets".to_owned(),
                    full_path: src_path.clone(),
                    line: 21,
                    column: 3,
                    preview: "@State label: string = 'Ready'".to_owned(),
                },
            ],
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

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<InspectorHarness>());
        config.viewport = Size::new(Points(520.0), Points(920.0));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).expect("headless inspector panel should start");

        app.wait_for("已检测到设备数量: 1")?;
        app.wait_for("抓取布局树")?;
        app.wait_for("设备截屏画布")?;
        assert!(!app.shows("0×0"));
        assert!(!app.screen().matches("id:inspector.zoom-in")?);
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
        app.right_click("id:inspector-node-0")?;
        app.wait_for("折叠子树")?;
        app.press("折叠子树")?;
        app.wait_for_gone("id:inspector-node-1", Duration::from_millis(600))?;
        app.right_click("id:inspector-node-0")?;
        app.wait_for("展开子树")?;
        app.press("展开子树")?;
        app.wait_for("id:inspector-node-1")?;

        // Canvas click on the Confirm button area maps to device pixels and selects that node.
        let canvas = app
            .screen()
            .layout("id:inspector-canvas")?
            .ok_or("inspector canvas should be visible")?
            .bounds;
        let rect = UiRect::parse("[48,300][240,360]").unwrap();
        let at = nsh_core::geometry::point(
            px(rect.left as f32 * canvas.size.width.0 / 400.0),
            px(rect.top as f32 * canvas.size.height.0 / 800.0),
        );
        app.press_at("id:inspector-canvas", at)?;
        app.wait_for("\"Confirm\"")?;
        app.wait_for("borderRadius")?;
        app.right_click("id:inspector-canvas")?;
        app.wait_for("复制节点 JSON")?;
        app.press_key("escape")?;

        app.right_click("id:inspector-node-2")?;
        app.wait_for("在 Profiler 中显示节点详情")?;
        app.wait_for("查看内存详情")?;
        app.wait_for("在 AppAnalyzer 中运行体验检测")?;
        app.wait_for("聚焦子树")?;
        app.press("复制节点 JSON")?;
        let json = app.screen().clipboard().unwrap_or_default().to_owned();
        assert!(json.contains("submit_btn"), "clipboard={json}");
        app.right_click("id:inspector-node-2")?;
        app.press("复制属性")?;
        let attrs = app.screen().clipboard().unwrap_or_default().to_owned();
        assert!(attrs.contains("borderRadius: 12vp"), "clipboard={attrs}");
        app.right_click("id:inspector-node-2")?;
        app.press("在 Profiler 中显示节点详情")?;
        app.right_click("id:inspector-node-2")?;
        app.press("在 AppAnalyzer 中运行体验检测")?;

        // Locate source uses ProjectService search and opens the matching file.
        // The workspace root is controlled through the project service detection.
        app.press("定位源码")?;
        app.wait_for("已定位到源码 entry/src/main/ets/pages/Index.ets:18:5")?;
        app.press("id:inspector-rs")?;
        app.wait_for("RSCanvas")?;
        app.press("状态绑定")?;
        app.wait_for("@State label = Ready")?;
        app.wait_for("声明位置 entry/src/main/ets/pages/Index.ets:21:3")?;
        app.right_click("id:inspector-binding-0")?;
        app.wait_for("在编辑器中跳转到状态声明")?;
        app.press_key("escape")?;
        app.press("id:inspector-binding-0")?;
        app.wait_for("在编辑器中跳转到状态声明 entry/src/main/ets/pages/Index.ets:21:3")?;
        app.wait_for("\"Hello Harmony\"")?;
        app.press("id:inspector-3d")?;
        app.wait_for("拖动旋转")?;
        app.press("id:inspector-3d")?;
        app.wait_for("400×800")?;

        Ok(())
    }

    #[component]
    fn NarrowInspector() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        let mut snapshot = mock_snapshot();
        snapshot.events = [
            ("12:01:05.500", "Window 7", "Touch"),
            ("12:01:06.944", "Window 42", "Mouse"),
        ]
        .into_iter()
        .map(
            |(time, window_id, event_type)| open_deveco_core::InspectorEvent {
                time: time.into(),
                window_id: window_id.into(),
                event_type: event_type.into(),
                details: "tap".into(),
            },
        )
        .collect();
        session::show_quality(&snapshot, 0);
        inspector_state()
            .update(|s| s.offline = Some("Extremely long recording name.arkli".into()));
        view()
            .size_full()
            .flex_col()
            .child(view().w(px(236.)).h(px(250.)).child(dock::center(false)))
            .child(view().w(px(364.)).h(px(300.)).child(dock::details()))
    }
    #[test]
    fn narrow_toolbar_keeps_layers_reachable_and_event_columns_aligned() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(400.), px(600.)),
            ..EngineConfig::new(Root::of::<NarrowInspector>())
        })
        .unwrap();
        app.wait_for("id:inspector-3d")?;
        let layers = app.screen().layout("id:inspector-3d")?.unwrap();
        assert!(!layers.clipped && layers.bounds.origin.x + layers.bounds.size.width <= px(236.));
        app.press("id:inspector.events")?;
        app.wait_for("Window 7")?;
        let x = |label: &str| -> Result<_, String> {
            Ok(app.screen().layout(label)?.unwrap().bounds.origin.x)
        };
        assert_eq!(x("Window ID")?, x("Window 7")?);
        assert_eq!(x("Window ID")?, x("Window 42")?);
        app.press("id:inspector.mouse")?;
        app.wait_for_gone("Window 7", Duration::from_secs(1))?;
        app.wait_for("Window 42")?;
        app.press("id:inspector.all")?;
        app.wait_for("Window 7")?;
        Ok(())
    }

    #[component]
    fn OfflineInspector() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        store::refresh_devices();
        view()
            .size_full()
            .flex_col()
            .child(text(store::status_message))
            .child(
                button()
                    .test_id("open-recording")
                    .on_press(|| {
                        let mut snapshot = mock_snapshot();
                        snapshot.nodes[0].id.clear();
                        snapshot.nodes[0].widget_type.clear();
                        snapshot.nodes[2].depth = 2;
                        session::show_quality(&snapshot, 0);
                    })
                    .child(text("Open recording")),
            )
            .child(inspector_body())
    }

    #[test]
    fn offline_errors_folding_zoom_and_switching_from_depth_to_a_new_process() -> Result<(), String>
    {
        let _lock = INSPECTOR_TEST_LOCK.lock().unwrap();
        let mut services = app_services();
        let _restore = RestoreServices(services.clone());
        services.device = Arc::new(MockDevice {
            calls: Arc::new(AtomicUsize::new(0)),
            snapshot: mock_snapshot(),
        });
        set_app_services(services);
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(488.), px(1050.)),
            ..EngineConfig::new(Root::of::<OfflineInspector>())
        })
        .unwrap();
        let timeout = Duration::from_secs(1);
        app.wait_for("id:open-recording")?;
        app.press("id:open-recording")?;
        app.wait_for("id:inspector-canvas")?;
        let width = |ui: &Headless| -> Result<_, String> {
            Ok(ui
                .screen()
                .layout("id:inspector-canvas")?
                .unwrap()
                .bounds
                .size
                .width)
        };
        let fit = width(&app)?;
        assert!(fit > px(10.));
        app.press("id:inspector.zoom-in")?;
        assert!(width(&app)? > fit);
        app.press("id:open-recording")?;
        assert_eq!(width(&app)?, fit);
        app.press("id:inspector.locate")?;
        app.wait_for("id:inspector.dismiss-error")?;
        app.wait_for("Box Model and Geometry")?;
        app.press("id:inspector.dismiss-error")?;
        app.wait_for_gone("id:inspector.source-error", timeout)?;
        app.press("id:inspector.collapse")?;
        app.wait_for_gone("id:inspector-node-1", timeout)?;
        app.press("id:inspector-toggle-0")?;
        app.wait_for("id:inspector-node-1")?;
        assert!(!app.screen().matches("id:inspector-node-2")?);
        app.type_text("id:inspector.filter", "title")?;
        app.wait_for_gone("id:inspector-toggle-1", timeout)?;
        assert!(!app.screen().enabled("id:inspector.collapse")?);
        app.press("id:inspector-3d")?;
        app.wait_for("id:inspector-depth")?;
        for _ in 0..4 {
            app.press("id:inspector.spacing-less")?;
        }
        assert!(!app.screen().enabled("id:inspector.spacing-less")?);
        app.press("id:inspector.reset-view")?;
        app.wait_for("7%")?;
        app.press("id:inspector-process")?;
        app.wait_for("id:inspector.process-11")?;
        app.type_text("id:inspector.process-search", "ORG")?;
        app.wait_for_gone("id:inspector.process-11", timeout)?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("org.beta (71)")?;
        app.wait_for_gone("id:inspector-depth", timeout)?;
        assert!(!app.screen().enabled("id:inspector-3d")?);
        assert!(!app.screen().matches("id:inspector.zoom-in")?);
        Ok(())
    }

    #[test]
    fn inspector_plugin_actions_render_and_decorate_selected_node() -> Result<(), String> {
        use open_deveco_core::plugin::{DeviceInspectorActionSpec, PluginDeviceDecoration};
        struct PluginInspectorDevice;
        impl open_deveco_core::DeviceService for PluginInspectorDevice {
            fn name(&self) -> &'static str {
                "plugin-inspector-mock"
            }
            fn list_devices(&self) -> CoreResult<Vec<open_deveco_core::DeviceInfo>> {
                Ok(Vec::new())
            }
            fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn plugin_inspector_actions(&self) -> Vec<DeviceInspectorActionSpec> {
                vec![DeviceInspectorActionSpec {
                    id: "audit.image".into(),
                    plugin_id: "audit".into(),
                    title: "Audit Node".into(),
                    executable: true,
                    timeout_ms: 2000,
                    ..Default::default()
                }]
            }
            fn run_plugin_inspector_action(
                &self,
                action_id: &str,
                _device_id: &str,
                _snapshot: &UiInspectorSnapshot,
                _selected_node: Option<&UiInspectorNode>,
            ) -> CoreResult<PluginDeviceDecoration> {
                assert_eq!(action_id, "audit.image");
                Ok(PluginDeviceDecoration {
                    action_id: "audit.image".into(),
                    plugin_id: "audit".into(),
                    title: "Audit Node".into(),
                    status_badge: Some("Pass".into()),
                    summary: "No memory issues".into(),
                    highlights: vec!["title".into()],
                    attributes: vec![("audit.grade".into(), "A".into())],
                    warnings: Vec::new(),
                })
            }
        }
        let prev = app_services();
        let _restore = RestoreServices(prev.clone());
        set_app_services(AppServices {
            device: Arc::new(PluginInspectorDevice),
            ..prev
        });

        #[component]
        fn PluginActionHarness() -> impl IntoElement {
            untracked(|| {
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                inspector_state().update(|s| {
                    let snap = mock_snapshot();
                    s.nodes = snap.nodes.clone();
                    s.snapshot = Some(Arc::new(snap));
                    s.selected_idx = Some(1);
                });
            });
            view().size_full().child(inspector_body())
        }

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(960.), px(640.)),
            ..EngineConfig::new(nsh_testing::windowed_root::<PluginActionHarness>())
        })
        .unwrap();
        app.wait_for("id:inspector.plugin-action.audit.image")?;
        app.press("id:inspector.plugin-action.audit.image")?;
        app.wait_for("No memory issues")?;
        app.wait_for("audit.grade")?;
        Ok(())
    }
}
