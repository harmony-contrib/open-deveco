//! Bottom panel: Find Usages result tree with synchronized code preview.
use crate::controls::{
    badge_pill, button, context_menu_action, icon_button, icon_menu, icon_menu_check_action,
    lucide_icon, menu_action, menu_divider, rows::Rows, secondary_icon_button, state_checkbox,
    tool_title, with_context_menu,
};
use crate::i18n::tr;
use crate::icons::{Lucide, file_icon_for_path};
use crate::store;
use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::{ReferenceNodeKind, ReferenceTreeNode, ReferenceUsage, UsageKind};

fn kind_key(kind: UsageKind) -> &'static str {
    match kind {
        UsageKind::Declaration => "panels.references_usage_declaration",
        UsageKind::Read => "panels.references_usage_read",
        UsageKind::Write => "panels.references_usage_write",
        UsageKind::Import => "panels.references_usage_import",
        UsageKind::TypeReference => "panels.references_usage_type",
        UsageKind::Reference => "panels.references_usage_reference",
    }
}

fn kind_badge(kind: UsageKind) -> impl IntoElement {
    let tint = match kind {
        UsageKind::Declaration => theme().ring,
        UsageKind::Write => theme().destructive,
        UsageKind::Import => theme().muted_foreground,
        UsageKind::TypeReference => theme().ring,
        UsageKind::Read | UsageKind::Reference => theme().muted_foreground,
    };
    badge_pill(tr(kind_key(kind)), move || tint)
}

fn highlighted_line(usage: &ReferenceUsage) -> AnyElement {
    let (before, matched, after) = usage.line_parts();
    let mut label = text("")
        .font_family("monospace")
        .min_w(px(0.))
        .text_size(px(11.5))
        .line_height(LineHeight::Normal)
        .text_color(|| theme().foreground)
        .truncate();
    if matched.is_empty() {
        label = label.child(text(SharedString::from(
            usage.line_text.trim_start().to_owned(),
        )));
    } else {
        label = label
            .child(text(SharedString::from(before.to_owned())))
            .child(
                text(SharedString::from(matched.to_owned()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().ring)
                    .bg(|| theme().ring.opacity(0.16)),
            )
            .child(text(SharedString::from(after.to_owned())));
    }
    label.into_element()
}

fn row_for_node(
    rows: Rows,
    rank: usize,
    node: &ReferenceTreeNode,
    selected_active: Option<usize>,
) -> AnyElement {
    let depth = node.depth.min(6) as f32;
    let id = node.id.clone();
    match node.kind {
        ReferenceNodeKind::Usage => {
            let Some(index) = node.usage else {
                return view().into_element();
            };
            let Some(usage) = store::reference_usage_by_index(index) else {
                return view().into_element();
            };
            let file_name = usage
                .file
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("file")
                .to_owned();
            let line = usage.range.start.line + 1;
            let column = usage.range.start.column + 1;
            let open_file = usage.file.clone();
            let line_text = usage.line_text.trim().to_owned();
            let active = selected_active == Some(index);
            let checkbox_index = index;
            let open_usage = index;
            let select_usage = index;
            let open_row = rows
                .leaf(move || rank, node.depth)
                .test_id(&format!("references.usage.{index}"))
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .items_center()
                .justify_start()
                .gap_1p5()
                .px_1()
                .py_1()
                .rounded(px(3.))
                .style_when(active, |s| s.bg(|| theme().accent))
                .on_press(move || store::select_reference_usage(select_usage))
                .child(crate::controls::semantic_icon(
                    file_icon_for_path(&file_name, None),
                    14.,
                ))
                .child(
                    text(SharedString::from(format!("{line}:{column}")))
                        .flex_shrink_0()
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(highlighted_line(&usage));
            let row = view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .pl(px(4. + depth * 12.))
                .child(
                    state_checkbox(
                        SharedString::default,
                        move || match store::reference_usage_state(checkbox_index) {
                            open_deveco_core::CheckState::Checked => nsh_core::Checked::True,
                            open_deveco_core::CheckState::Mixed => nsh_core::Checked::Mixed,
                            open_deveco_core::CheckState::Unchecked => nsh_core::Checked::False,
                        },
                        || false,
                        move |value| store::set_reference_usage_selected(checkbox_index, value),
                    )
                    .test_id(&format!("references.check.{index}")),
                )
                .child(open_row);
            let exclude_usage = index;
            with_context_menu(
                row,
                [
                    context_menu_action(
                        Some(Lucide::FileCode),
                        tr("context.open"),
                        None,
                        || false,
                        move || store::open_reference_usage(open_usage),
                    )
                    .into_element(),
                    context_menu_action(
                        Some(Lucide::Copy),
                        tr("panels.references_copy_line"),
                        None,
                        || false,
                        move || {
                            store::copy_text_to_clipboard(
                                &nsh_core::t!("panels.references_copy_line"),
                                line_text.clone(),
                            )
                        },
                    )
                    .into_element(),
                    context_menu_action(
                        Some(Lucide::Eraser),
                        tr("panels.references_exclude"),
                        None,
                        || false,
                        move || store::exclude_reference_usage(exclude_usage),
                    )
                    .into_element(),
                    context_menu_action(
                        Some(Lucide::Ban),
                        tr("panels.references_exclude_file"),
                        None,
                        || false,
                        move || store::exclude_reference_file(open_file.clone()),
                    )
                    .into_element(),
                ],
            )
            .into_element()
        }
        ReferenceNodeKind::Module | ReferenceNodeKind::File | ReferenceNodeKind::UsageType => {
            let collapsed = node.collapsed;
            let toggle_id = id.clone();
            let checkbox_id = id.clone();
            let state = store::reference_group_state(&id);
            let anchor = element_ref();
            let header = rows
                .node(
                    move || rank,
                    node.depth,
                    anchor,
                    move || Some(!collapsed),
                    move || store::toggle_reference_group(&toggle_id),
                )
                .test_id(&format!("references.node.{rank}"))
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .items_center()
                .justify_start()
                .gap_1p5()
                .px_1()
                .py_1()
                .rounded(px(3.))
                .hover(|s| s.bg(move || theme().accent))
                .child(lucide_icon(
                    if collapsed {
                        Lucide::ChevronRight
                    } else {
                        Lucide::ChevronDown
                    },
                    13.,
                    || color(theme().muted_foreground),
                ))
                .child(match node.kind {
                    ReferenceNodeKind::Module => text(SharedString::from(nsh_core::t!(
                        "panels.references_module_group",
                        name = node.module.clone().unwrap_or_default()
                    )))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .into_element(),
                    ReferenceNodeKind::File => text(SharedString::from(
                        node.file
                            .as_ref()
                            .map(|path| {
                                path.strip_prefix(store::current_project_root())
                                    .unwrap_or(path)
                                    .display()
                                    .to_string()
                            })
                            .unwrap_or_default(),
                    ))
                    .text_size(px(12.))
                    .truncate()
                    .into_element(),
                    ReferenceNodeKind::UsageType => text(tr(kind_key(
                        node.usage_kind.unwrap_or(UsageKind::Reference),
                    )))
                    .text_size(px(12.))
                    .truncate()
                    .into_element(),
                    ReferenceNodeKind::Usage => view().into_element(),
                })
                .child(
                    text(SharedString::from(node.count.to_string()))
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                );
            let row = view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .pl(px(4. + depth * 12.))
                .child(
                    state_checkbox(
                        SharedString::default,
                        move || match state {
                            open_deveco_core::CheckState::Checked => nsh_core::Checked::True,
                            open_deveco_core::CheckState::Mixed => nsh_core::Checked::Mixed,
                            open_deveco_core::CheckState::Unchecked => nsh_core::Checked::False,
                        },
                        || false,
                        move |value| store::set_reference_group_selected_by_id(&checkbox_id, value),
                    )
                    .test_id(&format!("references.check.group.{rank}")),
                )
                .child(header);
            let mut items = Vec::new();
            if let Some(file) = node.file.clone() {
                items.push(
                    context_menu_action(
                        Some(Lucide::Ban),
                        tr("panels.references_exclude_file"),
                        None,
                        || false,
                        move || store::exclude_reference_file(file.clone()),
                    )
                    .into_element(),
                );
            }
            if let Some(usage) = node.usage {
                items.push(
                    context_menu_action(
                        Some(Lucide::FileCode),
                        tr("context.open"),
                        None,
                        || false,
                        move || store::open_reference_usage(usage),
                    )
                    .into_element(),
                );
            }
            if items.is_empty() {
                row.into_element()
            } else {
                with_context_menu(row, items).into_element()
            }
        }
    }
}

fn session_tabs() -> impl IntoElement {
    dynamic(|| {
        let workspace = store::reference_workspace();
        if workspace.sessions.len() <= 1 {
            return view().hidden().into_element();
        }
        let mut bar = view()
            .w_full()
            .h(px(30.))
            .flex_shrink_0()
            .flex_row()
            .items_center()
            .border_b_1()
            .border_color(|| theme().border)
            .overflow_hidden();
        for (index, session) in workspace.sessions.iter().enumerate() {
            let active = workspace.active == index;
            let title = if session.symbol.is_empty() {
                nsh_core::t!("panels.references_title").to_string()
            } else {
                format!("{} ({})", session.symbol, session.usages.len())
            };
            bar = bar.child(
                view()
                    .h(px(29.))
                    .flex_row()
                    .items_center()
                    .border_b(px(2.))
                    .border_color(move || {
                        if active {
                            theme().primary
                        } else {
                            theme().background
                        }
                    })
                    .child(
                        button()
                            .test_id(&format!("references.tab.{index}"))
                            .selected(move || active)
                            .on_press(move || store::select_reference_session(index))
                            .child(
                                text(SharedString::from(title))
                                    .max_w(px(220.))
                                    .truncate()
                                    .text_size(px(12.)),
                            ),
                    )
                    .child(
                        icon_button(
                            Lucide::X,
                            tr("panels.references_close_tab"),
                            || false,
                            move || store::close_reference_session(index),
                        )
                        .test_id(&format!("references.tab.close.{index}")),
                    ),
            );
        }
        scroll().w_full().child(bar).into_element()
    })
}

fn preview_pane() -> AnyElement {
    let Some(usage) = store::active_reference_usage() else {
        return view()
            .h_full()
            .p_3()
            .child(
                text(tr("panels.references_no_preview"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .into_element();
    };
    let file_name = usage
        .file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file")
        .to_owned();
    let display = usage
        .file
        .strip_prefix(store::current_project_root())
        .unwrap_or(&usage.file)
        .display()
        .to_string();
    let start_line = usage
        .range
        .start
        .line
        .saturating_sub(usage.context_before.len() as u32)
        + 1;
    let mut lines = view().w_full().flex_col().gap_0p5();
    let mut next = start_line;
    for line in &usage.context_before {
        lines = lines.child(
            view()
                .flex_row()
                .gap_2()
                .child(
                    text(SharedString::from(next.to_string()))
                        .w(px(36.))
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(SharedString::from(line.clone()))
                        .font_family("monospace")
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        );
        next += 1;
    }
    let (before, matched, after) = usage.line_parts();
    let mut current = text("")
        .font_family("monospace")
        .min_w(px(0.))
        .text_size(px(11.5))
        .text_color(|| theme().foreground);
    current = current
        .child(text(SharedString::from(before.to_owned())))
        .child(
            text(SharedString::from(matched.to_owned()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().ring)
                .bg(|| theme().ring.opacity(0.2)),
        )
        .child(text(SharedString::from(after.to_owned())));
    lines = lines.child(
        view()
            .test_id("references.preview.current")
            .flex_row()
            .gap_2()
            .child(
                text(SharedString::from(next.to_string()))
                    .w(px(36.))
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .text_color(|| theme().ring),
            )
            .child(current),
    );
    next += 1;
    for line in &usage.context_after {
        lines = lines.child(
            view()
                .flex_row()
                .gap_2()
                .child(
                    text(SharedString::from(next.to_string()))
                        .w(px(36.))
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(SharedString::from(line.clone()))
                        .font_family("monospace")
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        );
        next += 1;
    }
    let open_file = usage.file.clone();
    let line = usage.range.start.line + 1;
    let column = usage.range.start.column + 1;
    view()
        .test_id("references.preview")
        .w(relative(0.42))
        .min_w(px(240.))
        .h_full()
        .flex_col()
        .gap_2()
        .pl_2()
        .border_l_1()
        .border_color(|| theme().border)
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(crate::controls::semantic_icon(
                    file_icon_for_path(&file_name, None),
                    15.,
                ))
                .child(
                    text(SharedString::from(format!("{display}:{line}:{column}")))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .child(kind_badge(usage.kind))
                .child(
                    button()
                        .test_id("references.preview.open")
                        .h(px(24.))
                        .px_2()
                        .on_press(move || {
                            store::open_diagnostic_location(open_file.clone(), line, column)
                        })
                        .child(
                            text(tr("context.open"))
                                .text_size(px(11.5))
                                .text_color(|| theme().foreground),
                        ),
                ),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .rounded(px(4.))
                .border_1()
                .border_color(|| theme().border)
                .bg(|| crate::theme::role("editor-background"))
                .p_2()
                .child(lines),
        )
        .into_element()
}

fn toolbar() -> View {
    let mut filter_menu = icon_menu(Lucide::Funnel, "panels.references_filters", 26.);
    for kind in UsageKind::ALL {
        filter_menu = filter_menu.child(icon_menu_check_action(
            move || {
                store::active_reference_session()
                    .is_some_and(|session| session.filter.is_kind_enabled(kind))
            },
            tr(kind_key(kind)),
            move || store::toggle_reference_kind(kind),
        ));
    }
    filter_menu = filter_menu
        .child(menu_divider())
        .child(menu_action(tr("panels.references_clear_filters"), || {
            store::clear_reference_filters()
        }));
    super::panel_toolbar()
        .test_id("references.toolbar")
        .child(
            tool_title(
                store::BottomTab::References.icon(),
                move || -> SharedString {
                    let session = store::active_reference_session();
                    match session {
                        Some(session) if !session.symbol.is_empty() => format!(
                            "{} '{}' ({})",
                            nsh_core::t!("panels.usages_title"),
                            session.symbol,
                            store::reference_usage_count()
                        )
                        .into(),
                        Some(_) => nsh_core::t!("panels.usages_title").into(),
                        None => nsh_core::t!("panels.usages_title").into(),
                    }
                },
            )
            .min_w(px(0.))
            .flex_1(),
        )
        .child(
            icon_button(
                Lucide::RefreshCw,
                tr("panels.references_rerun"),
                || false,
                store::rerun_reference_session,
            )
            .test_id("references.rerun")
            .disabled(|| store::active_reference_session().is_none()),
        )
        .child(
            icon_button(
                Lucide::Pin,
                tr("panels.references_pin"),
                || store::active_reference_session().is_some_and(|session| session.pinned),
                store::pin_reference_session,
            )
            .test_id("references.pin")
            .disabled(|| store::active_reference_session().is_none()),
        )
        .child(filter_menu)
        .child(
            icon_button(
                Lucide::ListTree,
                tr("panels.references_view"),
                || {
                    store::active_reference_session().is_some_and(|session| {
                        session.view_mode == open_deveco_core::ReferenceViewMode::Flat
                    })
                },
                store::toggle_reference_view_mode,
            )
            .test_id("references.view_mode")
            .disabled(|| store::active_reference_session().is_none()),
        )
        .child(
            icon_button(
                Lucide::ChevronsUpDown,
                tr("panels.references_expand_all"),
                || false,
                store::expand_all_references,
            )
            .test_id("references.expand_all")
            .disabled(|| store::active_reference_session().is_none()),
        )
        .child(
            icon_button(
                Lucide::ChevronsDownUp,
                tr("panels.references_collapse_all"),
                || false,
                store::collapse_all_references,
            )
            .test_id("references.collapse_all")
            .disabled(|| store::active_reference_session().is_none()),
        )
        .child(
            icon_button(
                Lucide::Trash,
                tr("panels.references_exclude"),
                || false,
                store::exclude_active_reference,
            )
            .test_id("references.exclude")
            .disabled(|| store::active_reference_usage().is_none()),
        )
        .child(
            icon_button(
                Lucide::Download,
                tr("panels.references_export"),
                || false,
                store::export_references,
            )
            .test_id("references.export")
            .disabled(|| store::reference_usage_count() == 0),
        )
        .child(
            secondary_icon_button(
                Lucide::Eraser,
                tr("panels.references_clear"),
                store::clear_reference_results,
            )
            .test_id("references.clear")
            .disabled(|| store::active_reference_session().is_none()),
        )
        .child(super::hide_tool())
}

pub fn references_panel() -> impl IntoElement {
    let rows = Rows::new();
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(toolbar())
        .child(session_tabs())
        .child(when(
            || store::active_reference_session().is_none(),
            || {
                text(tr("panels.references_empty"))
                    .px_3()
                    .py_4()
                    .text_size(px(12.0))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(when(
            || store::active_reference_session().is_some(),
            move || {
                dynamic(move || {
                    let session = store::active_reference_session();
                    let Some(session) = session else {
                        return view().into_element();
                    };
                    let tree_rows = store::reference_rows();
                    let mut list = view().w_full().flex_col().gap_0p5();
                    if session.busy {
                        list = list.child(
                            text(tr("panels.references_searching"))
                                .px_2()
                                .py_1()
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground),
                        );
                    }
                    if let Some(message) = &session.message {
                        list = list.child(
                            text(message.clone())
                                .px_2()
                                .py_1()
                                .text_size(px(11.5))
                                .text_color(|| theme().destructive),
                        );
                    }
                    if tree_rows.is_empty() && !session.busy && session.message.is_none() {
                        list = list.child(
                            text(tr("panels.references_no_matches"))
                                .px_2()
                                .py_2()
                                .text_size(px(12.0))
                                .text_color(|| theme().muted_foreground),
                        );
                    }
                    for (rank, node) in tree_rows.iter().enumerate() {
                        list = list.child(row_for_node(rows, rank, node, session.active_usage));
                    }
                    view()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .flex_row()
                        .gap_2()
                        .child(
                            scroll()
                                .flex_1()
                                .min_w(px(0.))
                                .min_h(px(0.))
                                .h_full()
                                .w_full()
                                .p_1p5()
                                .child(list),
                        )
                        .child(preview_pane())
                        .into_element()
                })
            },
        ))
}
