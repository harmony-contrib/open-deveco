//! DevEco import hierarchy. Keep expansion paths distinct when the same
//! header appears under multiple translation units.
use crate::{
    controls::{icon_button, lucide_icon},
    i18n::tr,
    icons::Lucide,
    store::{
        self,
        cpp::{change, read, redraw},
    },
};
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use open_deveco_core::cpp::IncludeHierarchyNode;

fn title(node: &IncludeHierarchyNode) -> String {
    node.path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn row(node: &IncludeHierarchyNode, id: Vec<usize>, closed: bool) -> View {
    let mut name = title(node);
    if node.cycle {
        name.push_str(&format!("  ({})", nsh_core::t!("cpp.cycle")));
    }
    let path = node.path.clone();
    let line = if read(|s| s.incoming) {
        node.line + 1
    } else {
        1
    };
    let index = id.clone();
    let mut row = view()
        .w_full()
        .h(px(24.))
        .pl(px(id.len() as f32 * 14.))
        .min_w(px(0.))
        .flex_row()
        .items_center();
    if !node.children.is_empty() {
        row = row.child(
            button()
                .w(px(20.))
                .h(px(22.))
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .accessibility_label(tr(if closed { "cpp.expand" } else { "cpp.collapse" }))
                .on_press(move || {
                    change(|s| {
                        if !s.collapsed.remove(&index) {
                            s.collapsed.insert(index.clone());
                        }
                    })
                })
                .child(lucide_icon(
                    if closed {
                        Lucide::ChevronRight
                    } else {
                        Lucide::ChevronDown
                    },
                    14.,
                    || color(theme().muted_foreground),
                )),
        );
    } else {
        row = row.child(view().w(px(20.)));
    }
    let selected = id.clone();
    let hovered = id.clone();
    row.child(
        button()
            .flex_1()
            .min_w(px(0.))
            .flex_row()
            .gap_1()
            .items_center()
            .h_full()
            .rounded(px(4.))
            .bg(move || {
                crate::controls::item_background(
                    read(|s| s.selected.as_ref() == Some(&selected)),
                    false,
                )
            })
            .hover(move |s| {
                let hovered = hovered.clone();
                s.bg(move || {
                    crate::controls::item_background(
                        read(|s| s.selected.as_ref() == Some(&hovered)),
                        true,
                    )
                })
            })
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .accessibility_label(SharedString::from(name.clone()))
            .tooltip(crate::controls::hint_tooltip(SharedString::from(
                path.display().to_string(),
            )))
            .on_press(move || {
                let jump = read(|s| s.single || s.selected.as_ref() == Some(&id));
                change(|s| s.selected = Some(id.clone()));
                if jump {
                    store::open_diagnostic_location(path.clone(), line, 1);
                }
            })
            .child(lucide_icon(Lucide::FileCode, 15., || {
                color(theme().muted_foreground)
            }))
            .child(text(name).text_size(px(13.)).truncate()),
    )
}

fn tree() -> View {
    let mut list = view().w_full().flex_col();
    if let Some(root) = read(|s| s.graph.clone()) {
        let mut pending = vec![(&root, Vec::new())];
        while let Some((node, index)) = pending.pop() {
            let collapsed = read(|s| s.collapsed.contains(&index));
            if !collapsed {
                for (i, child) in node.children.iter().enumerate().rev() {
                    let mut child_id = index.clone();
                    child_id.push(i);
                    pending.push((child, child_id));
                }
            }
            list = list.child(row(node, index, collapsed));
        }
    } else {
        list = list.child(
            text(tr("cpp.help"))
                .text_size(px(13.))
                .text_color(|| theme().muted_foreground),
        );
    }
    list
}

pub(crate) fn panel() -> View {
    view()
        .test_id("cpp.hierarchy")
        .w_full()
        .h_full()
        .flex_col()
        .min_w(px(0.))
        .min_h(px(0.))
        .bg(|| theme().sidebar)
        .child(
            view()
                .w_full()
                .h(px(40.))
                .flex_row()
                .items_center()
                .px_2()
                .gap_2()
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    text(tr(store::RightPanelTab::IncludeHierarchy.i18n_key()))
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(|| {
                        read(|s| {
                            s.graph
                                .as_ref()
                                .map(|graph| {
                                    format!(
                                        "{} {}",
                                        nsh_core::t!(if s.incoming {
                                            "cpp.incoming"
                                        } else {
                                            "cpp.outgoing"
                                        }),
                                        title(graph)
                                    )
                                })
                                .unwrap_or_default()
                        })
                    })
                    .truncate()
                    .flex_1()
                    .text_size(px(12.)),
                )
                .child(icon_button(
                    Lucide::Minus,
                    tr("explorer.hide_right_panel"),
                    || false,
                    store::toggle_right_panel,
                )),
        )
        .child(
            view()
                .w_full()
                .h(px(32.))
                .px_1()
                .flex_row()
                .items_center()
                .child(
                    icon_button(
                        Lucide::GitMerge,
                        tr("cpp.direction"),
                        || read(|s| s.incoming),
                        || redraw(read(|s| !s.incoming)),
                    )
                    .test_id("cpp.direction"),
                )
                .child(
                    icon_button(
                        Lucide::RefreshCw,
                        tr("explorer.refresh"),
                        || false,
                        || redraw(read(|s| s.incoming)),
                    )
                    .disabled(|| read(|s| s.busy)),
                )
                .child(icon_button(
                    Lucide::Crosshair,
                    tr("cpp.single"),
                    || read(|s| s.single),
                    || change(|s| s.single = !s.single),
                ))
                .child(icon_button(
                    Lucide::ChevronsUpDown,
                    tr("cpp.expand"),
                    || false,
                    || change(|s| s.collapsed.clear()),
                ))
                .child(icon_button(
                    Lucide::ChevronsDownUp,
                    tr("cpp.collapse"),
                    || false,
                    || {
                        change(|s| {
                            s.collapsed.insert(Vec::new());
                        })
                    },
                ))
                .child(icon_button(
                    Lucide::X,
                    tr("editor.close_tab"),
                    || false,
                    || {
                        change(|s| s.graph = None);
                        store::toggle_right_panel();
                    },
                )),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(dynamic(tree)),
        )
}
