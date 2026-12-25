//! Project tree extensions: decorators, virtual children and custom tree views.
//! Callbacks are batched, debounced and dropped when stale; all work runs off
//! the UI thread and only the active catalog generation may publish results.
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    time::Duration,
};

use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::plugin::{
    Catalog, Extension, Request,
    ui::{
        NodeDecoration, ProjectViewDecorationResponse, ProjectViewDecoratorConfig, ProjectViewNode,
        ProviderTreeNode, TreeProviderConfig, TreeProviderMode, TreeProviderParent,
        TreeProviderResponse,
    },
};

use crate::{
    controls::{button, lucide_icon},
    icons::Lucide,
    store::{self, ProjectTreeNode as Node, tree_view},
};

use super::{
    commands::dispatch,
    controller::{app_owner, background_task, catalog},
    editor::Target,
};

const DECORATOR_POINT: &str = "ui.projectViewDecorator";
const PROVIDER_POINT: &str = "ui.treeProvider";
const BATCH_NODES: usize = 64;
const BATCH_PARENTS: usize = 128;
const THROTTLE_MS: u64 = 80;

#[derive(Default)]
struct Runtime {
    decor_token: u64,
    decor_signature: String,
    virtual_token: u64,
    virtual_signature: String,
    view_token: u64,
    view_signature: String,
}

thread_local! {
    static RUNTIME: RefCell<Runtime> = RefCell::new(Runtime::default());
}

fn decoration_signal() -> Signal<HashMap<String, NodeDecoration>> {
    crate::projects::local::<HashMap<String, NodeDecoration>>()
}

pub(crate) fn decoration(id: &str) -> Option<NodeDecoration> {
    decoration_signal().with(|map| map.get(id).cloned())
}

fn set_decorations(map: HashMap<String, NodeDecoration>) {
    let signal = decoration_signal();
    if signal.with_untracked(|current| current != &map) {
        signal.set(map);
    }
}

/// Clear debounce signatures and decorations when a workspace/project changes
/// or tests start. Virtual nodes and custom views live in the tree store.
pub(crate) fn reset() {
    RUNTIME.with(|runtime| *runtime.borrow_mut() = Runtime::default());
    set_decorations(HashMap::new());
}

pub(crate) fn clear() {
    reset();
    tree_view::clear_plugin_data();
}

fn after(delay: Duration, action: impl FnOnce() + 'static) {
    let owner = app_owner();
    owner.run(|| {
        spawn(async move {
            nsh_core::element::timer(delay).await;
            action();
        });
    });
}

pub(crate) fn hex_color(value: &str) -> Option<AdaptiveColor> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(hex, 16).ok()?;
    Some(AdaptiveColor::rgb(rgb, rgb))
}

fn decorators(catalog: &Catalog) -> Vec<(&Extension, ProjectViewDecoratorConfig)> {
    catalog
        .extensions
        .iter()
        .filter(|entry| {
            entry.point == DECORATOR_POINT
                && entry.version == 1
                && entry.executable
                && catalog.has_permission(&entry.plugin_id, &format!("extension.{DECORATOR_POINT}"))
        })
        .filter_map(|entry| {
            let config =
                serde_json::from_value::<ProjectViewDecoratorConfig>(entry.config.clone()).ok()?;
            config.validate().ok()?;
            Some((entry, config))
        })
        .collect()
}

fn providers(catalog: &Catalog, mode: TreeProviderMode) -> Vec<(&Extension, TreeProviderConfig)> {
    catalog
        .extensions
        .iter()
        .filter(|entry| {
            entry.point == PROVIDER_POINT
                && entry.version == 1
                && entry.executable
                && catalog.has_permission(&entry.plugin_id, &format!("extension.{PROVIDER_POINT}"))
        })
        .filter_map(|entry| {
            let config = serde_json::from_value::<TreeProviderConfig>(entry.config.clone()).ok()?;
            config.validate().ok()?;
            (config.mode == mode).then_some((entry, config))
        })
        .collect()
}

fn physical_node(row: &Node) -> Option<ProjectViewNode> {
    if row.id.starts_with('/') || row.id.is_empty() {
        return None;
    }
    Some(ProjectViewNode::from_path(
        row.id.to_string(),
        row.id.as_str(),
        row.is_dir,
    ))
}

// Keep the selector logic testable without an NSH reactive context.
fn decorator_batches(
    rows: &[Node],
    providers: &[(&Extension, ProjectViewDecoratorConfig)],
) -> Vec<(String, String, Vec<ProjectViewNode>)> {
    providers
        .iter()
        .filter_map(|(entry, config)| {
            let nodes: Vec<ProjectViewNode> = rows
                .iter()
                .filter_map(physical_node)
                .filter(|node| config.matches(node))
                .take(BATCH_NODES)
                .collect();
            (!nodes.is_empty()).then(|| (entry.plugin_id.clone(), entry.id.clone(), nodes))
        })
        .collect()
}

fn merge_decoration(existing: Option<NodeDecoration>, next: NodeDecoration) -> NodeDecoration {
    let Some(mut current) = existing else {
        return next;
    };
    let append_unique = |target: &mut String, value: &str, separator: &str| {
        if value.is_empty() || target.split(separator).any(|part| part == value) {
            return;
        }
        if !target.is_empty() {
            target.push_str(separator);
        }
        target.push_str(value);
    };
    append_unique(&mut current.suffix, &next.suffix, " ");
    append_unique(&mut current.badge, &next.badge, " ");
    if current.color.is_empty() {
        current.color = next.color;
    }
    if current.badge_color.is_empty() {
        current.badge_color = next.badge_color;
    }
    if current.tooltip.is_empty() {
        current.tooltip = next.tooltip;
    } else if !next.tooltip.is_empty()
        && !current
            .tooltip
            .lines()
            .any(|line| line == next.tooltip.as_str())
    {
        current.tooltip.push('\n');
        current.tooltip.push_str(&next.tooltip);
    }
    current
}

fn sync_decorations(rows: &[Node]) {
    let current = catalog();
    let generation = current.generation;
    let batches = decorator_batches(rows, &decorators(&current));
    let signature = if batches.is_empty() {
        String::new()
    } else {
        format!(
            "{generation}:{}",
            batches
                .iter()
                .map(|(provider, id, nodes)| format!(
                    "{provider}/{id}:{}",
                    nodes
                        .iter()
                        .map(|node| node.id.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                ))
                .collect::<Vec<_>>()
                .join("|")
        )
    };
    let token = RUNTIME.with(|runtime| {
        let mut runtime = runtime.borrow_mut();
        if runtime.decor_signature == signature {
            return 0;
        }
        runtime.decor_signature = signature;
        runtime.decor_token = runtime.decor_token.wrapping_add(1);
        runtime.decor_token
    });
    if token == 0 {
        return;
    }
    if batches.is_empty() {
        after(Duration::ZERO, move || {
            let current = RUNTIME.with(|runtime| runtime.borrow().decor_token == token);
            if current {
                set_decorations(HashMap::new());
            }
        });
        return;
    }
    after(Duration::from_millis(THROTTLE_MS), move || {
        let stale = RUNTIME.with(|runtime| runtime.borrow().decor_token != token);
        if stale {
            return;
        }
        background_task(
            move |service| {
                let mut decorations: HashMap<String, NodeDecoration> = HashMap::new();
                for (_, id, nodes) in &batches {
                    let request = Request {
                        generation,
                        kind: "extension".into(),
                        command: id.clone(),
                        data: serde_json::json!({
                            "point": DECORATOR_POINT,
                            "nodes": nodes,
                        }),
                        ..Request::default()
                    };
                    let response = match service.invoke(request) {
                        Ok(response) => response,
                        Err(error) => {
                            log::warn!("{id} project view decorator: {error}");
                            continue;
                        }
                    };
                    let parsed = match serde_json::from_value::<ProjectViewDecorationResponse>(
                        response.data,
                    ) {
                        Ok(parsed) => parsed,
                        Err(error) => {
                            log::warn!("{id} project view decorator reply: {error}");
                            continue;
                        }
                    };
                    for decoration in parsed.accepted(nodes) {
                        let key = decoration.node.clone();
                        let merged = merge_decoration(decorations.remove(&key), decoration);
                        decorations.insert(key, merged);
                    }
                }
                Ok(decorations)
            },
            move |result| {
                let current = RUNTIME.with(|runtime| runtime.borrow().decor_token == token);
                if !current || catalog().generation != generation {
                    return;
                }
                match result {
                    Ok(map) => set_decorations(map),
                    Err(error) => log::warn!("Project view decorations failed: {error}"),
                }
            },
        );
    });
}

fn virtual_parents(rows: &[Node]) -> Vec<TreeProviderParent> {
    rows.iter()
        .filter(|row| row.is_dir && !row.id.starts_with('/'))
        .take(BATCH_PARENTS)
        .map(|row| TreeProviderParent {
            id: row.id.to_string(),
            name: row.name.to_string(),
            path: if row.root_path.is_some() {
                String::new()
            } else {
                row.id.to_string()
            },
            depth: row.depth,
        })
        .collect()
}

fn stable_id(kind: &str, extension: &str, local: &str) -> String {
    format!("/plugin/{extension}/{kind}/{local}")
}

type VirtualResult = (
    HashMap<String, Vec<Node>>,
    HashMap<String, (String, ProviderTreeNode)>,
);

fn virtual_batches(
    rows: &[Node],
    providers: &[(&Extension, TreeProviderConfig)],
) -> Vec<(String, String, Vec<TreeProviderParent>)> {
    let parents = virtual_parents(rows);
    if parents.is_empty() {
        return Vec::new();
    }
    providers
        .iter()
        .map(|(entry, _)| (entry.plugin_id.clone(), entry.id.clone(), parents.clone()))
        .collect()
}

fn sync_virtual(rows: &[Node]) {
    let current = catalog();
    let generation = current.generation;
    let batches = virtual_batches(rows, &providers(&current, TreeProviderMode::Virtual));
    let signature = if batches.is_empty() {
        String::new()
    } else {
        format!(
            "{generation}:{}",
            batches
                .iter()
                .map(|(provider, id, parents)| format!(
                    "{provider}/{id}:{}",
                    parents
                        .iter()
                        .map(|parent| parent.id.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                ))
                .collect::<Vec<_>>()
                .join("|")
        )
    };
    let token = RUNTIME.with(|runtime| {
        let mut runtime = runtime.borrow_mut();
        if runtime.virtual_signature == signature {
            return 0;
        }
        runtime.virtual_signature = signature;
        runtime.virtual_token = runtime.virtual_token.wrapping_add(1);
        runtime.virtual_token
    });
    if token == 0 {
        return;
    }
    if batches.is_empty() {
        after(Duration::ZERO, move || {
            let current = RUNTIME.with(|runtime| runtime.borrow().virtual_token == token);
            if current {
                tree_view::set_plugin_virtual(HashMap::new(), HashMap::new());
            }
        });
        return;
    }
    after(Duration::from_millis(THROTTLE_MS), move || {
        let stale = RUNTIME.with(|runtime| runtime.borrow().virtual_token != token);
        if stale {
            return;
        }
        background_task(
            move |service| {
                let mut groups: HashMap<String, Vec<Node>> = HashMap::new();
                let mut meta: HashMap<String, (String, ProviderTreeNode)> = HashMap::new();
                for (provider, id, parents) in &batches {
                    let request = Request {
                        generation,
                        kind: "extension".into(),
                        command: id.clone(),
                        data: serde_json::json!({
                            "point": PROVIDER_POINT,
                            "mode": "virtual",
                            "parents": parents,
                        }),
                        ..Request::default()
                    };
                    let response = match service.invoke(request) {
                        Ok(response) => response,
                        Err(error) => {
                            log::warn!("{id} tree provider: {error}");
                            continue;
                        }
                    };
                    let nodes = match serde_json::from_value::<TreeProviderResponse>(response.data)
                    {
                        Ok(response) => response.accepted(parents, 256),
                        Err(error) => {
                            log::warn!("{id} tree provider reply: {error}");
                            continue;
                        }
                    };
                    let parent_depth: HashMap<&str, usize> = parents
                        .iter()
                        .map(|parent| (parent.id.as_str(), parent.depth))
                        .collect();
                    let local_ids: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
                    let mut by_local: HashMap<&str, &ProviderTreeNode> = HashMap::new();
                    for node in &nodes {
                        by_local.entry(node.id.as_str()).or_insert(node);
                    }
                    let mut depth_cache: HashMap<String, usize> = HashMap::new();
                    fn depth_of(
                        local: &str,
                        by_local: &HashMap<&str, &ProviderTreeNode>,
                        parent_depth: &HashMap<&str, usize>,
                        cache: &mut HashMap<String, usize>,
                        guard: &mut usize,
                    ) -> usize {
                        if let Some(depth) = cache.get(local) {
                            return *depth;
                        }
                        if *guard > 16 {
                            return 0;
                        }
                        *guard += 1;
                        let depth = by_local
                            .get(local)
                            .and_then(|node| node.parent.as_deref())
                            .map(|parent| {
                                if let Some(base) = parent_depth.get(parent) {
                                    base + 1
                                } else if by_local.contains_key(parent) {
                                    depth_of(parent, by_local, parent_depth, cache, guard) + 1
                                } else {
                                    1
                                }
                            })
                            .unwrap_or(1);
                        cache.insert(local.to_owned(), depth);
                        depth
                    }
                    for node in &nodes {
                        let local = node.id.as_str();
                        let Some(parent_local) = node.parent.as_deref() else {
                            continue;
                        };
                        if parent_local == local {
                            continue;
                        }
                        let parent_id = if parent_depth.contains_key(parent_local) {
                            parent_local.to_owned()
                        } else if local_ids.contains(parent_local) {
                            stable_id("v", id, parent_local)
                        } else {
                            continue;
                        };
                        let full_id = stable_id("v", id, local);
                        if meta.contains_key(&full_id) {
                            continue;
                        }
                        let mut guard = 0;
                        let depth = depth_of(
                            local,
                            &by_local,
                            &parent_depth,
                            &mut depth_cache,
                            &mut guard,
                        );
                        let tree_node = Node {
                            root_path: None,
                            id: full_id.clone().into(),
                            name: node.name.clone().into(),
                            parent_id: Some(parent_id.clone().into()),
                            depth,
                            is_dir: node.is_dir,
                            file_index: None,
                            language: None,
                            directory_role: None,
                            module_kind: None,
                            module_unloaded: false,
                            modified_ms: None,
                            member_line: None,
                            member_kind: None,
                            expandable: node.is_dir,
                        };
                        groups.entry(parent_id).or_default().push(tree_node);
                        meta.insert(full_id, (provider.clone(), node.clone()));
                    }
                }
                Ok::<VirtualResult, String>((groups, meta))
            },
            move |result| {
                let current = RUNTIME.with(|runtime| runtime.borrow().virtual_token == token);
                if !current || catalog().generation != generation {
                    return;
                }
                match result {
                    Ok((groups, meta)) => tree_view::set_plugin_virtual(
                        groups
                            .into_iter()
                            .map(|(parent, nodes)| (parent.into(), nodes))
                            .collect(),
                        meta.into_iter()
                            .map(|(id, value)| (id.into(), value))
                            .collect(),
                    ),
                    Err(error) => log::warn!("Tree provider failed: {error}"),
                }
            },
        );
    });
}

pub(crate) fn watch(nodes: Memo<Vec<Node>>) {
    effect(move || {
        nodes.with(|rows| {
            sync_decorations(rows);
            sync_virtual(rows);
        });
    });
}

// ---- Custom tree views ----

fn view_parents(expanded: &HashSet<String>) -> Vec<TreeProviderParent> {
    let mut parents = vec![TreeProviderParent {
        id: String::new(),
        name: "root".into(),
        path: String::new(),
        depth: 0,
    }];
    let mut ids: Vec<_> = expanded.iter().cloned().collect();
    ids.sort();
    for id in ids.into_iter().take(BATCH_PARENTS) {
        parents.push(TreeProviderParent {
            id,
            name: String::new(),
            path: String::new(),
            depth: 0,
        });
    }
    parents
}

fn sync_view(provider: &str, id: &str, expanded: &HashSet<String>) {
    let current = catalog();
    let generation = current.generation;
    let extension = providers(&current, TreeProviderMode::View)
        .into_iter()
        .find(|(entry, _)| entry.id == id && entry.plugin_id == provider)
        .map(|(entry, _)| Extension::clone(entry));
    let Some(extension) = extension else {
        let missing_provider = provider.to_owned();
        let missing_id = id.to_owned();
        after(Duration::ZERO, move || {
            if tree_view::plugin_view().as_deref() == Some(missing_id.as_str())
                && tree_view::plugin_view_provider() == missing_provider
            {
                tree_view::set_plugin_view(None);
            }
        });
        return;
    };
    let parents = view_parents(expanded);
    let signature = format!(
        "{generation}:{provider}/{id}:{}",
        parents
            .iter()
            .map(|parent| parent.id.as_str())
            .collect::<Vec<_>>()
            .join(",")
    );
    let token = RUNTIME.with(|runtime| {
        let mut runtime = runtime.borrow_mut();
        if runtime.view_signature == signature {
            return 0;
        }
        runtime.view_signature = signature;
        runtime.view_token = runtime.view_token.wrapping_add(1);
        runtime.view_token
    });
    if token == 0 {
        return;
    }
    after(Duration::from_millis(THROTTLE_MS), move || {
        let stale = RUNTIME.with(|runtime| runtime.borrow().view_token != token);
        if stale {
            return;
        }
        let view_id = extension.id.clone();
        let callback_view_id = view_id.clone();
        let view_provider = extension.plugin_id.clone();
        let callback_provider = view_provider.clone();
        background_task(
            move |service| {
                let request = Request {
                    generation,
                    kind: "extension".into(),
                    command: view_id,
                    data: serde_json::json!({
                        "point": PROVIDER_POINT,
                        "mode": "view",
                        "parents": parents,
                    }),
                    ..Request::default()
                };
                let response = service.invoke(request)?;
                let parsed = serde_json::from_value::<TreeProviderResponse>(response.data)
                    .map_err(|error| format!("Invalid tree provider reply: {error}"))?;
                Ok(parsed.accepted(&parents, 256))
            },
            move |result| {
                let current = RUNTIME.with(|runtime| runtime.borrow().view_token == token);
                if !current
                    || catalog().generation != generation
                    || tree_view::plugin_view_provider() != callback_provider
                    || tree_view::plugin_view().as_deref() != Some(callback_view_id.as_str())
                {
                    return;
                }
                match result {
                    Ok(nodes) => tree_view::set_plugin_view_nodes(nodes),
                    Err(error) => log::warn!("Tree view provider failed: {error}"),
                }
            },
        );
    });
}

fn view_rows(
    nodes: &[ProviderTreeNode],
    expanded: &HashSet<String>,
) -> Vec<(usize, ProviderTreeNode)> {
    fn walk(
        parent: &str,
        depth: usize,
        nodes: &[ProviderTreeNode],
        expanded: &HashSet<String>,
        seen: &mut HashSet<String>,
        out: &mut Vec<(usize, ProviderTreeNode)>,
    ) {
        if depth > 16 {
            return;
        }
        for node in nodes
            .iter()
            .filter(|node| node.parent.as_deref().unwrap_or("") == parent)
        {
            if !seen.insert(node.id.clone()) {
                continue;
            }
            out.push((depth, node.clone()));
            if node.is_dir && expanded.contains(&node.id) {
                walk(&node.id, depth + 1, nodes, expanded, seen, out);
            }
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    walk("", 0, nodes, expanded, &mut seen, &mut out);
    out
}

pub(crate) fn panel() -> impl IntoElement {
    let expanded = signal(HashSet::<String>::new());
    effect(move || {
        let id = tree_view::plugin_view();
        let provider = tree_view::plugin_view_provider();
        let current = expanded.get();
        if let Some(id) = id {
            sync_view(&provider, &id, &current);
        }
    });
    let provider = computed(tree_view::plugin_view_provider);
    let rows = computed(move || {
        let expanded = expanded.get();
        view_rows(&tree_view::plugin_view_nodes(), &expanded)
    });
    scroll()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .child(dynamic(move || {
            if rows.with(Vec::is_empty) {
                return vec![
                    text(nsh_core::t!("plugins.tree_view_empty"))
                        .m_3()
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground)
                        .into_element(),
                ];
            }
            rows.get()
                .into_iter()
                .map(|(depth, node)| {
                    let id = node.id.clone();
                    let expanded_id = node.id.clone();
                    let is_dir = node.is_dir;
                    let command = node.command.clone();
                    let path = node.path.clone();
                    let owner = provider.get();
                    let suffix = node.suffix.clone();
                    let badge = node.badge.clone();
                    let tint = hex_color(&node.color);
                    let tooltip = if node.tooltip.is_empty() {
                        node.path.clone()
                    } else if node.path.is_empty() {
                        node.tooltip.clone()
                    } else {
                        format!("{}\n{}", node.path, node.tooltip)
                    };
                    let icon = match super::contributions::icon(&node.icon) {
                        Some(icon) => icon,
                        None if is_dir => Lucide::Folder,
                        None => Lucide::FileText,
                    };
                    button()
                        .w_full()
                        .h(px(21.))
                        .pl(px(8. + depth as f32 * 16.))
                        .pr_2()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .rounded(|| theme().radius)
                        .hover(|s| s.bg(|| theme().accent))
                        .tooltip(crate::controls::hint_tooltip(SharedString::from(tooltip)))
                        .test_id(&format!("plugin-tree-row-{}", id))
                        .on_press(move || {
                            if !command.is_empty() {
                                run_provider_command(&owner, &command);
                                return;
                            }
                            if is_dir {
                                expanded.update(|set| {
                                    if !set.remove(&expanded_id) {
                                        set.insert(expanded_id.clone());
                                    }
                                });
                                return;
                            }
                            if !path.is_empty() {
                                store::open_diagnostic_location(
                                    store::current_project_root().join(&path),
                                    1,
                                    1,
                                );
                            }
                        })
                        .child(lucide_icon(icon, 14., || color(theme().muted_foreground)))
                        .child(
                            text(SharedString::from(node.name.clone()))
                                .flex_shrink(1.)
                                .truncate()
                                .text_size(px(13.))
                                .text_color(move || {
                                    tint.unwrap_or_else(|| theme().sidebar_foreground)
                                }),
                        )
                        .when(!suffix.is_empty(), |row| {
                            row.child(
                                text(SharedString::from(suffix))
                                    .flex_shrink_0()
                                    .text_size(px(10.5))
                                    .text_color(|| theme().muted_foreground),
                            )
                        })
                        .when(!badge.is_empty(), |row| {
                            row.child(
                                text(SharedString::from(badge))
                                    .flex_shrink_0()
                                    .text_size(px(10.))
                                    .px_1()
                                    .rounded(px(3.))
                                    .bg(|| theme().accent)
                                    .text_color(|| theme().muted_foreground),
                            )
                        })
                        .into_element()
                })
                .collect()
        }))
}

#[derive(Clone)]
pub(crate) struct CustomTreeView {
    pub(crate) provider: String,
    pub(crate) id: String,
    pub(crate) title: String,
}

pub(crate) fn run_provider_command(provider: &str, command: &str) -> bool {
    if !catalog()
        .commands
        .iter()
        .any(|entry| entry.id == command && entry.plugin_id == provider)
    {
        return false;
    }
    super::app_owner().run(|| dispatch("commandPalette", &Target::focused(), command));
    true
}

pub(crate) fn custom_views() -> Vec<CustomTreeView> {
    providers(&catalog(), TreeProviderMode::View)
        .into_iter()
        .map(|(entry, config)| CustomTreeView {
            provider: entry.plugin_id.clone(),
            id: entry.id.clone(),
            title: if config.title.trim().is_empty() {
                entry.id.clone()
            } else {
                config.title
            },
        })
        .collect()
}

pub(crate) fn view_title() -> Option<String> {
    let id = tree_view::plugin_view()?;
    custom_views()
        .into_iter()
        .find(|view| view.id == id && view.provider == tree_view::plugin_view_provider())
        .map(|view| view.title)
}

pub(crate) fn select_view(provider: &str, id: &str) {
    tree_view::set_plugin_view(Some((provider.to_owned(), id.to_owned())));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, name: &str, is_dir: bool) -> Node {
        Node {
            root_path: None,
            id: id.to_owned().into(),
            name: name.to_owned().into(),
            parent_id: None,
            depth: id.matches('/').count(),
            is_dir,
            file_index: None,
            language: None,
            directory_role: None,
            module_kind: None,
            module_unloaded: false,
            modified_ms: None,
            member_line: None,
            member_kind: None,
            expandable: is_dir,
        }
    }

    #[test]
    fn decorator_batches_match_selectors_and_skip_virtual_nodes() {
        let rows = vec![
            row("entry/src/main/ets", "ets", true),
            row("entry/src/main/ets/pages/Index.ets", "Index.ets", false),
            row("entry/src/main/resources", "resources", true),
            row("/plugin/demo/v/x", "virtual", true),
        ];
        let entry = Extension {
            id: "demo.version".into(),
            plugin_id: "demo".into(),
            point: DECORATOR_POINT.into(),
            version: 1,
            executable: true,
            ..Default::default()
        };
        let config = ProjectViewDecoratorConfig {
            paths: vec!["entry/src/main/ets".into()],
            ..Default::default()
        };
        let batches = decorator_batches(&rows, &[(&entry, config)]);
        assert_eq!(batches.len(), 1);
        let ids: Vec<_> = batches[0].2.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(
            ids,
            ["entry/src/main/ets", "entry/src/main/ets/pages/Index.ets"]
        );
        assert_eq!(
            hex_color("#112233"),
            Some(AdaptiveColor::rgb(0x112233, 0x112233))
        );
        assert_eq!(hex_color("red"), None);
    }

    #[test]
    fn decorations_merge_deduplicated_suffixes_and_keep_first_color() {
        let base = NodeDecoration {
            node: "entry".into(),
            suffix: "1.2.0".into(),
            tooltip: "One".into(),
            ..Default::default()
        };
        let merged = merge_decoration(
            Some(base.clone()),
            NodeDecoration {
                node: "entry".into(),
                suffix: "1.2.0".into(),
                badge: "EA".into(),
                tooltip: "Two".into(),
                ..Default::default()
            },
        );
        assert_eq!(merged.suffix, "1.2.0");
        assert_eq!(merged.badge, "EA");
        assert_eq!(merged.tooltip, "One\nTwo");
        let again = merge_decoration(Some(merged.clone()), base);
        assert_eq!(again.tooltip, "One\nTwo");
    }

    #[test]
    fn view_rows_flatten_expanded_branches_only() {
        let nodes = vec![
            ProviderTreeNode {
                id: "root".into(),
                name: "Root".into(),
                is_dir: true,
                parent: Some(String::new()),
                ..Default::default()
            },
            ProviderTreeNode {
                id: "root/child".into(),
                name: "Child".into(),
                parent: Some("root".into()),
                ..Default::default()
            },
            ProviderTreeNode {
                id: "other".into(),
                name: "Other".into(),
                parent: Some(String::new()),
                ..Default::default()
            },
        ];
        let collapsed = view_rows(&nodes, &HashSet::new());
        assert_eq!(collapsed.len(), 2);
        assert_eq!(collapsed[0].0, 0);
        let expanded = view_rows(&nodes, &HashSet::from(["root".to_owned()]));
        assert_eq!(expanded.len(), 3);
        assert_eq!(expanded[1].0, 1);
        assert_eq!(expanded[1].1.name, "Child");
    }
}
