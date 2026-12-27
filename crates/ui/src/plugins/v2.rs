//! Pure NSH native renderer for declarative plugin UI v2 (`WidgetNode`) trees.
//! Supports incremental `UiPatch` updates, lazy tree expansion, sortable tables,
//! inline diffs, Markdown, progress bars, and rich form controls without WebViews.
use std::collections::BTreeMap;

use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};
use open_deveco_core::plugin::ui::{
    BadgeTone, FieldKind, FormField, PanelV2, SplitOrientation, TableColumn, TableRow, TreeNode,
    UiPatch, WidgetNode, apply_patch,
};
use serde_json::Value;

use crate::{
    controls::{button, lucide_icon, progress_bar, scope_chip, secondary_button, text_field},
    i18n::tr,
    icons::Lucide,
};

use super::{
    commands::{palette_actions, run_from_panel},
    manager::{PanelHost, heading, note},
};

#[derive(Clone)]
struct RenderCtx {
    provider: String,
    host: PanelHost,
    values: Signal<BTreeMap<String, Value>>,
}

impl RenderCtx {
    fn dispatch(&self, command: &str) {
        if command.is_empty() {
            return;
        }
        let allowed = match &self.host {
            PanelHost::Window | PanelHost::Tab(_) | PanelHost::Docked { .. } => palette_actions(),
            PanelHost::Editor => super::custom_editor::actions(),
        };
        if !allowed
            .iter()
            .any(|a| a.command.plugin_id == self.provider && a.command.id == command && a.enabled)
        {
            return;
        }
        let values = self.values.get_untracked();
        match &self.host {
            PanelHost::Window => run_from_panel(command, values, None),
            PanelHost::Tab(index) => run_from_panel(command, values, Some(*index)),
            PanelHost::Editor => super::custom_editor::submit(command, values),
            PanelHost::Docked { window_id, tab_id } => {
                super::dock_tools::submit_docked_form(
                    &self.provider,
                    window_id,
                    tab_id.as_deref(),
                    command,
                    values,
                );
            }
        }
    }

    fn set_value(&self, id: String, value: Value) {
        if id.is_empty() {
            return;
        }
        if let PanelHost::Docked { window_id, .. } = &self.host {
            super::dock_tools::mark_dirty(window_id);
        }
        self.values.update(|map| {
            map.insert(id, value);
        });
    }
}

/// Render a declarative v2 panel if `content` contains a valid `panel_v2` payload.
pub(super) fn try_render(provider: &str, content: &Value, host: PanelHost) -> Option<AnyElement> {
    let raw = content.get("panel_v2")?;
    let mut panel: PanelV2 = serde_json::from_value(raw.clone()).ok()?;
    if let Some(patch_val) = content.get("panel_patch")
        && let Ok(patch) = serde_json::from_value::<UiPatch>(patch_val.clone())
    {
        apply_patch(&mut panel.root, &patch);
    }
    Some(render_panel(provider, panel, host))
}

pub(super) fn render_panel(provider: &str, initial: PanelV2, host: PanelHost) -> AnyElement {
    let panel_title = initial.title.clone();
    let tree = signal(initial);
    let ctx = RenderCtx {
        provider: provider.to_owned(),
        host: host.clone(),
        values: signal(BTreeMap::new()),
    };
    let mut root = view()
        .test_id("plugin-panel-v2")
        .w_full()
        .min_w(px(0.))
        .p_4()
        .flex_col()
        .gap_3()
        .child(note(SharedString::from(provider.to_owned())));
    if !matches!(host, PanelHost::Tab(_) | PanelHost::Docked { .. }) && !panel_title.is_empty() {
        root = root.child(heading(SharedString::from(panel_title)));
    }
    root = root.child(dynamic(move || {
        let current = tree.get();
        render_node(&current.root, &ctx)
    }));
    root.into_element()
}

fn render_node(node: &WidgetNode, ctx: &RenderCtx) -> AnyElement {
    match node {
        WidgetNode::Column { id, children } => {
            let mut col = view().w_full().min_w(px(0.)).flex_col().gap_2();
            if !id.is_empty() {
                col = col.test_id(&format!("pv2-{id}"));
            }
            for child in children {
                col = col.child(render_node(child, ctx));
            }
            col.into_element()
        }
        WidgetNode::Row { id, children } => {
            let mut row = view()
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2();
            if !id.is_empty() {
                row = row.test_id(&format!("pv2-{id}"));
            }
            for child in children {
                row = row.child(render_node(child, ctx));
            }
            row.into_element()
        }
        WidgetNode::Toolbar { id, children } => {
            let mut bar = view()
                .w_full()
                .min_w(px(0.))
                .px_2()
                .py_1()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .rounded(px(4.))
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().sidebar);
            if !id.is_empty() {
                bar = bar.test_id(&format!("pv2-{id}"));
            }
            for child in children {
                bar = bar.child(render_node(child, ctx));
            }
            bar.into_element()
        }
        WidgetNode::Split {
            id,
            orientation,
            ratio,
            first,
            second,
        } => {
            let r = ratio.clamp(0.15, 0.85);
            let mut container = view().w_full().min_w(px(0.)).gap_2();
            if !id.is_empty() {
                container = container.test_id(&format!("pv2-{id}"));
            }
            match orientation {
                SplitOrientation::Horizontal => container
                    .flex_row()
                    .child(
                        view()
                            .w(relative(r))
                            .min_w(px(0.))
                            .flex_col()
                            .child(render_node(first, ctx)),
                    )
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.))
                            .flex_col()
                            .child(render_node(second, ctx)),
                    )
                    .into_element(),
                SplitOrientation::Vertical => container
                    .flex_col()
                    .child(view().w_full().min_w(px(0.)).child(render_node(first, ctx)))
                    .child(
                        view()
                            .w_full()
                            .min_w(px(0.))
                            .child(render_node(second, ctx)),
                    )
                    .into_element(),
            }
        }
        WidgetNode::Tabs { id, tabs, active } => {
            let selected = signal((*active).min(tabs.len().saturating_sub(1)));
            let tab_defs = tabs.clone();
            let mut strip = view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .border_b_1()
                .border_color(|| theme().border);
            if !id.is_empty() {
                strip = strip.test_id(&format!("pv2-{id}"));
            }
            for (i, item) in tabs.iter().enumerate() {
                strip = strip.child(
                    scope_chip(
                        SharedString::from(item.title.clone()),
                        move || selected.get() == i,
                        move || selected.set(i),
                    )
                    .test_id(&format!("pv2-tab-{}", item.id)),
                );
            }
            let ctx = ctx.clone();
            view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(strip)
                .child(dynamic(move || {
                    tab_defs
                        .get(selected.get())
                        .map(|t| render_node(&t.content, &ctx))
                        .unwrap_or_else(|| view().into_element())
                }))
                .into_element()
        }
        WidgetNode::Collapsible {
            id,
            title,
            expanded,
            children,
        } => {
            let open = signal(*expanded);
            let kids = children.clone();
            let ctx = ctx.clone();
            let mut box_view = view()
                .w_full()
                .flex_col()
                .rounded(px(4.))
                .border_1()
                .border_color(|| theme().border);
            if !id.is_empty() {
                box_view = box_view.test_id(&format!("pv2-{id}"));
            }
            box_view
                .child(
                    button()
                        .w_full()
                        .px_2()
                        .py_1()
                        .justify_start()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .on_press(move || open.set(!open.get()))
                        .child(lucide_icon(
                            move || {
                                if open.get() {
                                    Lucide::ChevronDown
                                } else {
                                    Lucide::ChevronRight
                                }
                            },
                            12.,
                            || color(theme().muted_foreground),
                        ))
                        .child(
                            text(SharedString::from(title.clone()))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD),
                        ),
                )
                .child(when(
                    move || open.get(),
                    move || {
                        let mut body = view().w_full().p_2().flex_col().gap_2();
                        for child in &kids {
                            body = body.child(render_node(child, &ctx));
                        }
                        body
                    },
                ))
                .into_element()
        }
        WidgetNode::Text { id, text: value } => {
            let el = note(SharedString::from(value.clone()));
            if !id.is_empty() {
                return view()
                    .test_id(&format!("pv2-{id}"))
                    .child(el)
                    .into_element();
            }
            el.into_element()
        }
        WidgetNode::Heading { id, text: value } => {
            let el = heading(SharedString::from(value.clone()));
            if !id.is_empty() {
                return view()
                    .test_id(&format!("pv2-{id}"))
                    .child(el)
                    .into_element();
            }
            el.into_element()
        }
        WidgetNode::KeyValue { id, label, value } => {
            let mut row = view()
                .w_full()
                .py_1()
                .border_t_1()
                .border_color(|| theme().border)
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(note(SharedString::from(label.clone())))
                .child(heading(SharedString::from(value.clone())));
            if !id.is_empty() {
                row = row.test_id(&format!("pv2-{id}"));
            }
            row.into_element()
        }
        WidgetNode::Badge { id, label, tone } => {
            let tint: fn() -> Hsla = match tone {
                BadgeTone::Neutral => || color(theme().muted_foreground),
                BadgeTone::Info => || color(theme().ring),
                BadgeTone::Success => || color(crate::theme::success()),
                BadgeTone::Warning => || color(crate::theme::warning()),
                BadgeTone::Error => || color(theme().destructive),
            };
            let mut pill = view()
                .px_1p5()
                .py_0p5()
                .rounded_full()
                .bg(|| theme().muted)
                .child(
                    text(SharedString::from(label.clone()))
                        .text_size(px(11.))
                        .text_color(tint),
                );
            if !id.is_empty() {
                pill = pill.test_id(&format!("pv2-{id}"));
            }
            pill.into_element()
        }
        WidgetNode::ProgressBar {
            id,
            value,
            label,
            indeterminate,
        } => {
            let pct = if *indeterminate {
                50.0
            } else {
                value.clamp(0.0, 100.0)
            };
            let mut box_view = view().w_full().flex_col().gap_1();
            if !id.is_empty() {
                box_view = box_view.test_id(&format!("pv2-{id}"));
            }
            if !label.is_empty() {
                box_view =
                    box_view.child(note(SharedString::from(format!("{label} ({:.0}%)", pct))));
            }
            box_view
                .child(progress_bar(move || pct, || theme().ring))
                .into_element()
        }
        WidgetNode::CodeBlock { id, code, language } => {
            let mut block = view()
                .w_full()
                .p_2()
                .rounded(px(4.))
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().card)
                .flex_col()
                .gap_1();
            if !id.is_empty() {
                block = block.test_id(&format!("pv2-{id}"));
            }
            if !language.is_empty() {
                block = block.child(
                    text(SharedString::from(language.clone()))
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                );
            }
            block
                .child(
                    text(SharedString::from(code.clone()))
                        .text_size(px(12.))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().foreground),
                )
                .into_element()
        }
        WidgetNode::DiffView {
            id,
            title,
            before,
            after,
        } => render_diff(id, title, before, after),
        WidgetNode::Markdown { id, content } => {
            let mut container = view().w_full().flex_col().gap_1();
            if !id.is_empty() {
                container = container.test_id(&format!("pv2-{id}"));
            }
            for line in content.lines() {
                if let Some(h) = line.strip_prefix("# ") {
                    container = container.child(heading(SharedString::from(h.to_owned())));
                } else if let Some(h) = line.strip_prefix("## ") {
                    container = container.child(
                        text(SharedString::from(h.to_owned()))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD),
                    );
                } else if !line.trim().is_empty() {
                    container = container.child(note(SharedString::from(line.to_owned())));
                }
            }
            container.into_element()
        }
        WidgetNode::Button {
            id,
            label,
            command,
            disabled,
        } => {
            let cmd = command.clone();
            let ctx = ctx.clone();
            let mut btn = secondary_button(SharedString::from(label.clone()), move || {
                ctx.dispatch(&cmd)
            })
            .disabled(*disabled);
            if !id.is_empty() {
                btn = btn.test_id(&format!("pv2-{id}"));
            }
            btn.into_element()
        }
        WidgetNode::SearchInput {
            id,
            value,
            placeholder,
            command,
        } => {
            let query = signal(value.clone());
            let key_id = id.clone();
            let cmd = command.clone();
            let ctx = ctx.clone();
            text_field()
                .test_id(&format!("pv2-{id}"))
                .w_full()
                .placeholder(placeholder.clone())
                .value(move || query.get())
                .on_change(move |next: &str| {
                    query.set(next.to_owned());
                    ctx.set_value(key_id.clone(), Value::String(next.to_owned()));
                    if !cmd.is_empty() {
                        ctx.dispatch(&cmd);
                    }
                })
                .into_element()
        }
        WidgetNode::TreeView {
            id,
            nodes,
            on_expand,
            on_select,
        } => render_tree(id, nodes, on_expand.clone(), on_select.clone(), ctx),
        WidgetNode::DataTable {
            id,
            columns,
            rows,
            sort_column,
            sort_descending,
            on_sort,
            on_select,
            ..
        } => render_table(
            id,
            columns,
            rows,
            sort_column.clone(),
            *sort_descending,
            on_sort.clone(),
            on_select.clone(),
            ctx,
        ),
        WidgetNode::Input { id, field } => render_field(id, field, ctx),
    }
}

fn render_diff(id: &str, title: &str, before: &str, after: &str) -> AnyElement {
    let mut box_view = view()
        .w_full()
        .p_2()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .flex_col()
        .gap_1();
    if !id.is_empty() {
        box_view = box_view.test_id(&format!("pv2-{id}"));
    }
    if !title.is_empty() {
        box_view = box_view.child(heading(SharedString::from(title.to_owned())));
    }
    let old_lines: Vec<&str> = before.lines().collect();
    let new_lines: Vec<&str> = after.lines().collect();
    let max = old_lines.len().max(new_lines.len());
    for i in 0..max {
        let a = old_lines.get(i).copied();
        let b = new_lines.get(i).copied();
        if a == b {
            if let Some(line) = a {
                box_view = box_view.child(
                    text(SharedString::from(format!("  {line}")))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                );
            }
        } else {
            if let Some(line) = a {
                box_view = box_view.child(
                    text(SharedString::from(format!("- {line}")))
                        .text_size(px(12.))
                        .text_color(|| theme().destructive),
                );
            }
            if let Some(line) = b {
                box_view = box_view.child(
                    text(SharedString::from(format!("+ {line}")))
                        .text_size(px(12.))
                        .text_color(crate::theme::success),
                );
            }
        }
    }
    box_view.into_element()
}

fn render_tree(
    id: &str,
    nodes: &[TreeNode],
    on_expand: Option<String>,
    on_select: Option<String>,
    ctx: &RenderCtx,
) -> AnyElement {
    let mut container = view()
        .w_full()
        .p_1()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .flex_col()
        .gap_0p5();
    if !id.is_empty() {
        container = container.test_id(&format!("pv2-{id}"));
    }
    for node in nodes {
        container = container.child(render_tree_node(
            id,
            node,
            0,
            on_expand.clone(),
            on_select.clone(),
            ctx,
        ));
    }
    container.into_element()
}

fn render_tree_node(
    tree_id: &str,
    node: &TreeNode,
    depth: usize,
    on_expand: Option<String>,
    on_select: Option<String>,
    ctx: &RenderCtx,
) -> AnyElement {
    let open = signal(node.expanded);
    let has_kids = node.lazy || !node.children.is_empty();
    let expand_ctx = ctx.clone();
    let select_ctx = ctx.clone();
    let expand_cmd = on_expand.clone();
    let select_cmd = on_select.clone();
    let node_id = node.id.clone();
    let tree_key = tree_id.to_owned();
    let tree_key_kids = tree_key.clone();
    let children = node.children.clone();
    let has_children = !children.is_empty();
    let child_ctx = ctx.clone();

    view()
        .w_full()
        .flex_col()
        .child(
            view()
                .w_full()
                .pl(px(depth as f32 * 14.))
                .flex_row()
                .items_center()
                .gap_1()
                .child(when(
                    move || has_kids,
                    move || {
                        let nid = node_id.clone();
                        let tkey = tree_key.clone();
                        let ecmd = expand_cmd.clone();
                        let ectx = expand_ctx.clone();
                        button()
                            .test_id(&format!("pv2-tree-toggle-{nid}"))
                            .w(px(18.))
                            .h(px(18.))
                            .on_press(move || {
                                let next = !open.get();
                                open.set(next);
                                ectx.set_value(tkey.clone(), Value::String(nid.clone()));
                                if next && let Some(cmd) = &ecmd {
                                    ectx.dispatch(cmd);
                                }
                            })
                            .child(lucide_icon(
                                move || {
                                    if open.get() {
                                        Lucide::ChevronDown
                                    } else {
                                        Lucide::ChevronRight
                                    }
                                },
                                12.,
                                || color(theme().muted_foreground),
                            ))
                    },
                ))
                .child({
                    let nid = node.id.clone();
                    let label = node.label.clone();
                    let detail = node.detail.clone();
                    let tkey = tree_id.to_owned();
                    button()
                        .test_id(&format!("pv2-tree-node-{nid}"))
                        .flex_1()
                        .justify_start()
                        .px_1()
                        .py_0p5()
                        .on_press(move || {
                            select_ctx.set_value(tkey.clone(), Value::String(nid.clone()));
                            if let Some(cmd) = &select_cmd {
                                select_ctx.dispatch(cmd);
                            }
                        })
                        .child(
                            view()
                                .w_full()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(text(SharedString::from(label)).text_size(px(12.)))
                                .child(
                                    text(SharedString::from(detail))
                                        .text_size(px(11.))
                                        .text_color(|| theme().muted_foreground),
                                ),
                        )
                }),
        )
        .child(when(
            move || open.get() && has_children,
            move || {
                let mut group = view().w_full().flex_col();
                for child in &children {
                    group = group.child(render_tree_node(
                        &tree_key_kids,
                        child,
                        depth + 1,
                        on_expand.clone(),
                        on_select.clone(),
                        &child_ctx,
                    ));
                }
                group
            },
        ))
        .into_element()
}

#[allow(clippy::too_many_arguments)]
fn render_table(
    id: &str,
    columns: &[TableColumn],
    rows: &[TableRow],
    sort_column: Option<String>,
    sort_descending: bool,
    on_sort: Option<String>,
    on_select: Option<String>,
    ctx: &RenderCtx,
) -> AnyElement {
    let sort_col = signal(sort_column);
    let sort_desc = signal(sort_descending);
    let selected = signal(None::<String>);
    let base_rows = rows.to_vec();
    let mut header = view()
        .w_full()
        .flex_row()
        .border_b_1()
        .border_color(|| theme().border)
        .bg(|| theme().sidebar);
    for col in columns {
        let col_id = col.id.clone();
        let my_col_id = col.id.clone();
        let title = col.title.clone();
        let s_cmd = on_sort.clone();
        let s_ctx = ctx.clone();
        let tkey = id.to_owned();
        header = header.child(
            button()
                .test_id(&format!("pv2-col-{}", col.id))
                .flex_1()
                .justify_start()
                .px_2()
                .py_1()
                .disabled(!col.sortable)
                .on_press(move || {
                    let next_desc = if sort_col.get().as_deref() == Some(&col_id) {
                        !sort_desc.get()
                    } else {
                        false
                    };
                    sort_col.set(Some(col_id.clone()));
                    sort_desc.set(next_desc);
                    s_ctx.set_value(
                        tkey.clone(),
                        serde_json::json!({"column": col_id, "descending": next_desc}),
                    );
                    if let Some(cmd) = &s_cmd {
                        s_ctx.dispatch(cmd);
                    }
                })
                .child(
                    text(move || {
                        let active = sort_col.get().as_deref() == Some(my_col_id.as_str());
                        let arrow = if active {
                            if sort_desc.get() { " ↓" } else { " ↑" }
                        } else {
                            ""
                        };
                        SharedString::from(format!("{title}{arrow}"))
                    })
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD),
                ),
        );
    }

    let col_lookup: Vec<String> = columns.iter().map(|c| c.id.clone()).collect();
    let sel_ctx = ctx.clone();
    let tkey = id.to_owned();
    let mut table = view()
        .w_full()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .flex_col();
    if !id.is_empty() {
        table = table.test_id(&format!("pv2-{id}"));
    }
    table
        .child(header)
        .child(dynamic(move || {
            let mut sorted = base_rows.clone();
            if let Some(col_id) = sort_col.get()
                && let Some(col_idx) = col_lookup.iter().position(|c| c == &col_id)
            {
                let desc = sort_desc.get();
                sorted.sort_by(|a, b| {
                    let av = a.cells.get(col_idx).map(String::as_str).unwrap_or("");
                    let bv = b.cells.get(col_idx).map(String::as_str).unwrap_or("");
                    let ord = av.cmp(bv);
                    if desc { ord.reverse() } else { ord }
                });
            }
            let mut body = view().w_full().flex_col();
            for row in sorted {
                let rid = row.id.clone();
                let rid_sel = rid.clone();
                let rid_press = rid.clone();
                let s_cmd = on_select.clone();
                let s_ctx = sel_ctx.clone();
                let tk = tkey.clone();
                let mut row_view = button()
                    .test_id(&format!("pv2-row-{rid}"))
                    .w_full()
                    .px_2()
                    .py_1()
                    .flex_row()
                    .border_b_1()
                    .border_color(|| theme().border)
                    .bg(move || {
                        if selected.get().as_deref() == Some(rid_sel.as_str()) {
                            theme().accent
                        } else {
                            AdaptiveColor::TRANSPARENT
                        }
                    })
                    .on_press(move || {
                        selected.set(Some(rid_press.clone()));
                        s_ctx.set_value(tk.clone(), Value::String(rid_press.clone()));
                        if let Some(cmd) = &s_cmd {
                            s_ctx.dispatch(cmd);
                        }
                    });
                for cell in row.cells {
                    row_view = row_view.child(
                        text(SharedString::from(cell))
                            .flex_1()
                            .truncate()
                            .text_size(px(12.)),
                    );
                }
                body = body.child(row_view);
            }
            body.into_element()
        }))
        .into_element()
}

fn render_field(node_id: &str, field: &FormField, ctx: &RenderCtx) -> AnyElement {
    let key = if field.id.is_empty() {
        node_id.to_owned()
    } else {
        field.id.clone()
    };
    let initial = match &field.value {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let val = signal(initial);
    let mut wrap = view().w_full().flex_col().gap_1();
    if !node_id.is_empty() {
        wrap = wrap.test_id(&format!("pv2-{node_id}"));
    }
    wrap = wrap.child(heading(SharedString::from(field.label.clone())));
    if !field.description.is_empty() {
        wrap = wrap.child(note(SharedString::from(field.description.clone())));
    }
    let ctx_change = ctx.clone();
    let key_change = key.clone();
    match &field.kind {
        FieldKind::Boolean => {
            let ctx_on = ctx.clone();
            let ctx_off = ctx.clone();
            let k_on = key.clone();
            let k_off = key.clone();
            wrap = wrap.child(
                view()
                    .flex_row()
                    .gap_1p5()
                    .child(scope_chip(
                        tr("plugins.value_on"),
                        move || val.get() == "true",
                        move || {
                            val.set("true".into());
                            ctx_on.set_value(k_on.clone(), Value::Bool(true));
                        },
                    ))
                    .child(scope_chip(
                        tr("plugins.value_off"),
                        move || val.get() == "false",
                        move || {
                            val.set("false".into());
                            ctx_off.set_value(k_off.clone(), Value::Bool(false));
                        },
                    )),
            );
        }
        FieldKind::Enum { options } => {
            let mut choices = view().flex_row().flex_wrap().gap_1p5();
            for opt in options {
                let choice = opt.clone();
                let cmp = choice.clone();
                let k = key.clone();
                let c = ctx.clone();
                choices = choices.child(scope_chip(
                    SharedString::from(choice.clone()),
                    move || val.get() == cmp,
                    move || {
                        val.set(choice.clone());
                        c.set_value(k.clone(), Value::String(choice.clone()));
                    },
                ));
            }
            wrap = wrap.child(choices);
        }
        FieldKind::Slider { min, max, step } => {
            let min = *min;
            let max = *max;
            let step = step.unwrap_or(1.0).max(0.01);
            let cur_num = move || val.get().parse::<f64>().unwrap_or(min).clamp(min, max);
            let ratio = move || {
                if max <= min {
                    0.0
                } else {
                    ((cur_num() - min) / (max - min) * 100.0) as f32
                }
            };
            let k_dec = key.clone();
            let k_inc = key.clone();
            let c_dec = ctx.clone();
            let c_inc = ctx.clone();
            wrap = wrap.child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(secondary_button("-", move || {
                        let next = (cur_num() - step).clamp(min, max);
                        val.set(next.to_string());
                        c_dec.set_value(k_dec.clone(), Value::from(next));
                    }))
                    .child(view().flex_1().child(progress_bar(ratio, || theme().ring)))
                    .child(secondary_button("+", move || {
                        let next = (cur_num() + step).clamp(min, max);
                        val.set(next.to_string());
                        c_inc.set_value(k_inc.clone(), Value::from(next));
                    }))
                    .child(
                        text(move || format!("{:.1}", cur_num()))
                            .text_size(px(12.))
                            .text_color(|| theme().foreground),
                    ),
            );
        }
        FieldKind::Secret => {
            wrap = wrap.child(note(tr("plugins.secret_masked"))).child(
                text_field()
                    .test_id(&format!("pv2-field-{key}"))
                    .w_full()
                    .value(move || val.get())
                    .on_change(move |next: &str| {
                        val.set(next.to_owned());
                        ctx_change.set_value(key_change.clone(), Value::String(next.to_owned()));
                    }),
            );
        }
        FieldKind::Color
        | FieldKind::Number { .. }
        | FieldKind::Path { .. }
        | FieldKind::Multiline
        | FieldKind::Text => {
            wrap = wrap.child(
                text_field()
                    .test_id(&format!("pv2-field-{key}"))
                    .w_full()
                    .value(move || val.get())
                    .on_change(move |next: &str| {
                        val.set(next.to_owned());
                        ctx_change.set_value(key_change.clone(), Value::String(next.to_owned()));
                    }),
            );
        }
    }
    wrap.into_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;
    use open_deveco_core::plugin::ui::{BadgeTone, TableColumn, TableRow, TreeNode};

    #[component]
    fn V2Fixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let panel = PanelV2::new(
            "Analyzer",
            WidgetNode::Column {
                id: "main".into(),
                children: vec![
                    WidgetNode::Split {
                        id: "split".into(),
                        orientation: SplitOrientation::Horizontal,
                        ratio: 0.35,
                        first: Box::new(WidgetNode::TreeView {
                            id: "tree".into(),
                            nodes: vec![TreeNode {
                                id: "src".into(),
                                label: "src".into(),
                                detail: "dir".into(),
                                expanded: false,
                                lazy: false,
                                actions: Vec::new(),
                                children: vec![TreeNode {
                                    id: "app".into(),
                                    label: "App.ets".into(),
                                    detail: "1 KB".into(),
                                    expanded: false,
                                    lazy: false,
                                    actions: Vec::new(),
                                    children: Vec::new(),
                                }],
                            }],
                            on_expand: None,
                            on_select: None,
                        }),
                        second: Box::new(WidgetNode::DataTable {
                            id: "table".into(),
                            columns: vec![TableColumn {
                                id: "name".into(),
                                title: "Name".into(),
                                sortable: true,
                            }],
                            rows: vec![
                                TableRow {
                                    id: "b".into(),
                                    cells: vec!["zeta".into()],
                                },
                                TableRow {
                                    id: "a".into(),
                                    cells: vec!["alpha".into()],
                                },
                            ],
                            sort_column: None,
                            sort_descending: false,
                            on_sort: None,
                            on_select: None,
                            context_actions: Vec::new(),
                        }),
                    },
                    WidgetNode::ProgressBar {
                        id: "progress".into(),
                        value: 60.0,
                        label: "Scan".into(),
                        indeterminate: false,
                    },
                    WidgetNode::Badge {
                        id: "badge".into(),
                        label: "OK".into(),
                        tone: BadgeTone::Success,
                    },
                    WidgetNode::DiffView {
                        id: "diff".into(),
                        title: "Diff".into(),
                        before: "old".into(),
                        after: "new".into(),
                    },
                ],
            },
        );
        view()
            .size_full()
            .child(render_panel("demo.plugin", panel, PanelHost::Window))
    }

    #[test]
    fn renders_v2_tree_table_diff_and_progress_interactively() -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1000.), px(720.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<V2Fixture>())
        })
        .unwrap();
        ui.wait_for("id:plugin-panel-v2")?;
        ui.wait_for("id:pv2-tree-toggle-src")?;
        ui.press("id:pv2-tree-toggle-src")?;
        ui.wait_for("App.ets")?;
        ui.press("id:pv2-col-name")?;
        ui.wait_for("Name ↑")?;
        ui.press("id:pv2-col-name")?;
        ui.wait_for("Name ↓")?;
        ui.wait_for("- old")?;
        ui.wait_for("+ new")?;
        ui.wait_for("Scan (60%)")?;
        Ok(())
    }
}
