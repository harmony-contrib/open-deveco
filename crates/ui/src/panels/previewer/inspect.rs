//! Live component data belongs to the viewport that produced the image.
use super::*;
use crate::panels::inspector::attributes::Filter;
use nsh_base::{resizable_panel, v_resizable};

pub(super) fn select(panel: Panel, index: usize) {
    panel.active.set(panel.index);
    panel.views[panel.index].selected.set(Some(index));
    let source = panel.views[panel.index]
        .components
        .with_untracked(|nodes| nodes.get(index).and_then(|node| node.debug_line.clone()));
    if let Some(source) = source {
        store::open_diagnostic_location(source.file.into(), source.line, source.column);
    }
}

pub(super) fn install(viewport: Viewport, nodes: Vec<UiInspectorNode>) {
    if viewport
        .components
        .with_untracked(|current| *current == nodes)
    {
        return;
    }
    let id = viewport.selected.get_untracked().and_then(|index| {
        viewport
            .components
            .with_untracked(|old| old.get(index).map(|node| node.id.clone()))
    });
    let selected = id
        .filter(|id| !id.is_empty())
        .and_then(|id| nodes.iter().position(|node| node.id == id));
    viewport.components.set(nodes);
    viewport.selected.set(selected);
}

fn header(label: &'static str) -> impl IntoElement {
    view()
        .h(px(24.))
        .flex_shrink_0()
        .w_full()
        .px_2()
        .flex_row()
        .items_center()
        .bg(|| theme().muted)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text(tr(label))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground)
                .text_size(px(11.5)),
        )
}

fn tree(panel: Panel) -> impl IntoElement {
    let viewport = panel.views[panel.index];
    let folded = signal(std::collections::HashSet::<usize>::new());
    let rows = computed(move || {
        let folded = folded.get();
        viewport.components.with(|nodes| {
            let mut skip = None;
            let mut rows = Vec::new();
            for (i, n) in nodes.iter().enumerate() {
                if skip.is_some_and(|depth| n.depth > depth) {
                    continue;
                }
                skip = folded.contains(&i).then_some(n.depth);
                let branch = nodes.get(i + 1).is_some_and(|child| child.depth > n.depth);
                rows.push((i, n.depth, branch, n.widget_type.clone(), n.id.clone()));
            }
            rows
        })
    });
    view()
        .test_id("preview.component-tree")
        .size_full()
        .flex_col()
        .min_h(px(0.))
        .child(header("inspector.tree"))
        .child(
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(view().w_full().flex_col().child(each(
                    move || rows.get(),
                    |row| (row.0, row.1, row.2),
                    move |row, _| {
                        let (index, depth, branch, _, _) = row.get_untracked();
                        let active = move || viewport.selected.get() == Some(index);
                        let anchor = element_ref();
                        effect(move || {
                            if active() {
                                anchor.reveal(Default::default());
                            }
                        });
                        view()
                            .w_full()
                            .h(px(22.))
                            .flex_row()
                            .items_center()
                            .min_w(px(0.))
                            .pl(px((depth.min(12) * 10) as f32))
                            .style_when(active, |s| s.bg(|| theme().primary.opacity(0.16)))
                            .hover(|s| s.bg(|| theme().accent))
                            .child(
                                when(
                                    move || branch,
                                    move || {
                                        button()
                                            .w(px(16.))
                                            .h_full()
                                            .items_center()
                                            .justify_center()
                                            .expanded(move || {
                                                !folded.with(|items| items.contains(&index))
                                            })
                                            .on_press(move || {
                                                folded.update(|items| {
                                                    if !items.remove(&index) {
                                                        items.insert(index);
                                                    }
                                                })
                                            })
                                            .child(dynamic(move || {
                                                let closed =
                                                    folded.with(|items| items.contains(&index));
                                                lucide_icon(
                                                    if closed {
                                                        Lucide::ChevronRight
                                                    } else {
                                                        Lucide::ChevronDown
                                                    },
                                                    12.,
                                                    || color(theme().muted_foreground),
                                                )
                                                .into_element()
                                            }))
                                    },
                                )
                                .otherwise(|| view().w(px(16.))),
                            )
                            .child(
                                button()
                                    .test_id(&format!("preview.component-{index}"))
                                    .element_ref(&anchor)
                                    .selected(active)
                                    .flex_1()
                                    .h_full()
                                    .min_w(px(0.))
                                    .flex_row()
                                    .items_center()
                                    .on_press(move || select(panel, index))
                                    .child(
                                        text(move || {
                                            row.with(|(_, _, _, name, id)| format!("{name}  {id}"))
                                        })
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(|| theme().foreground),
                                    ),
                            )
                    },
                ))),
        )
}

pub(super) fn pane(panel: Panel) -> impl IntoElement {
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };
    let viewport = panel.views[panel.index];
    let filter = Filter::new();
    let plugin_extensions = signal(Vec::<open_deveco_core::plugin::PluginPreviewInspection>::new());
    let plugin_seq = Arc::new(AtomicU64::new(0));
    let cursor = computed(|| {
        (
            store::active_file_snapshot().map(|(path, _)| path),
            store::editor_cursor_pos().0,
        )
    });
    effect(move || {
        let (path, line) = cursor.get();
        let Some(path) = path else {
            return;
        };
        let Some(region) = viewport
            .regions
            .with(|regions| find_region_for_cursor(regions, Some(&path), line).cloned())
        else {
            return;
        };
        let selected = viewport.selected.get_untracked();
        let index = viewport.components.with(|nodes| {
            let matches = |node: &UiInspectorNode| {
                node.debug_line.as_ref().is_some_and(|p| {
                    p.line == region.line
                        && p.column == region.column
                        && std::path::Path::new(&p.file) == path
                })
            };
            selected
                .filter(|i| nodes.get(*i).is_some_and(matches))
                .or_else(|| nodes.iter().position(matches))
        });
        if index.is_some() {
            viewport.selected.set(index);
        }
    });
    let seq_for_effect = plugin_seq.clone();
    effect(move || {
        let index = viewport.selected.get().unwrap_or(0);
        let selected_preview_node = viewport.components.with(|nodes| {
            nodes.get(index).map(|node| open_deveco_core::PreviewNode {
                kind: node.widget_type.clone(),
                label: node.text.clone(),
                depth: node.depth,
                props: node.attributes.clone(),
            })
        });
        let snapshot = panel.snapshot.with(|snap| snap.clone());
        let seq = seq_for_effect.fetch_add(1, Ordering::AcqRel) + 1;
        let (Some(snap), Some(selected_node)) = (snapshot, selected_preview_node) else {
            plugin_extensions.set(Vec::new());
            return;
        };
        let preview = app_services().preview;
        if preview.plugin_preview_extensions().is_empty() {
            plugin_extensions.set(Vec::new());
            return;
        }
        let seq_done = seq_for_effect.clone();
        spawn(async move {
            let items =
                blocking(move || preview.inspect_with_plugins(&snap, Some(&selected_node))).await;
            if seq_done.load(Ordering::Acquire) == seq
                && let Ok(list) = items
            {
                plugin_extensions.set(list);
            }
        });
    });
    v_resizable()
        .size_full()
        .min_h(px(0.))
        .child(
            resizable_panel()
                .size(Some(px(124.)))
                .size_range(px(46.)..px(650.))
                .child(tree(panel)),
        )
        .child(
            resizable_panel().child(
                view()
                    .test_id("preview.attributes")
                    .size_full()
                    .min_h(px(0.))
                    .flex_col()
                    .child(header("inspector.attrs"))
                    .child(view().w_full().px_1().py_1().child(filter.input()))
                    .child(
                        scroll()
                            .w_full()
                            .flex_1()
                            .min_h(px(0.))
                            .child(dynamic(move || {
                                let index = viewport.selected.get().unwrap_or(0);
                                let mut list = view().w_full().min_w(px(0.)).flex_col().px_1();
                                if let Some(node) =
                                    viewport.components.with(|nodes| nodes.get(index).cloned())
                                {
                                    if node.rect.is_some() && !filter.searching() {
                                        list = list.child(filter.box_model(&node));
                                    }
                                    list = list.child(filter.groups(node.attributes.clone()));
                                    let extensions = plugin_extensions.get();
                                    let mut plugin_rows = Vec::new();
                                    for ext in extensions {
                                        if !ext.summary.is_empty()
                                            && filter.matches(&ext.title, &ext.summary)
                                        {
                                            plugin_rows.push(
                                                crate::panels::inspector::inspector_kv_row(
                                                    ext.title.clone(),
                                                    ext.summary,
                                                    true,
                                                )
                                                .into_element(),
                                            );
                                        }
                                        for (k, v) in ext.properties {
                                            if filter.matches(&k, &v) {
                                                plugin_rows.push(
                                                    crate::panels::inspector::inspector_kv_row(
                                                        k, v, true,
                                                    )
                                                    .into_element(),
                                                );
                                            }
                                        }
                                        for diag in ext.diagnostics {
                                            let key =
                                                format!("{} ({})", diag.component, diag.severity);
                                            if filter.matches(&key, &diag.message) {
                                                plugin_rows.push(
                                                    crate::panels::inspector::inspector_kv_row(
                                                        key,
                                                        diag.message,
                                                        true,
                                                    )
                                                    .into_element(),
                                                );
                                            }
                                        }
                                    }
                                    if !plugin_rows.is_empty() {
                                        list = list.child(
                                            text(tr("panels.preview_plugin_extensions"))
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(|| theme().ring),
                                        );
                                        for row in plugin_rows {
                                            list = list.child(row);
                                        }
                                    }
                                }
                                list.into_element()
                            })),
                    ),
            ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::plugin::{PluginPreviewInspection, PreviewExtensionSpec};
    use open_deveco_core::{CoreResult, PreviewService};
    use std::sync::Arc;

    struct Restore(open_deveco_core::AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    struct MockPreviewSvc;
    impl PreviewService for MockPreviewSvc {
        fn name(&self) -> &'static str {
            "mock-preview"
        }
        fn state(&self) -> PreviewState {
            PreviewState::Stopped
        }
        fn start_preview(&self, _: &std::path::Path) -> CoreResult<()> {
            Ok(())
        }
        fn stop_preview(&self) -> CoreResult<()> {
            Ok(())
        }
        fn render_snapshot(
            &self,
            _: &std::path::Path,
            _: Option<&str>,
            _: &ToolchainSettings,
        ) -> CoreResult<PreviewSnapshot> {
            unreachable!()
        }
        fn plugin_preview_extensions(&self) -> Vec<PreviewExtensionSpec> {
            vec![PreviewExtensionSpec {
                id: "prev.a11y".into(),
                plugin_id: "prev".into(),
                title: "A11y Audit".into(),
                ..Default::default()
            }]
        }
        fn inspect_with_plugins(
            &self,
            _: &PreviewSnapshot,
            _: Option<&PreviewNode>,
        ) -> Vec<PluginPreviewInspection> {
            vec![PluginPreviewInspection {
                extension_id: "prev.a11y".into(),
                plugin_id: "prev".into(),
                title: "A11y Audit".into(),
                summary: "1 node checked".into(),
                properties: vec![
                    ("a11yRole".into(), "button".into()),
                    ("contrastRatio".into(), "7.2".into()),
                ],
                diagnostics: vec![],
            }]
        }
    }

    #[test]
    fn preview_plugin_extensions_render_off_thread_and_honor_filter() -> Result<(), String> {
        let prev = app_services();
        let _restore = Restore(prev.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            preview: Arc::new(MockPreviewSvc),
            ..crate::services::test_services()
        });

        #[component]
        fn InspectHarness() -> impl IntoElement {
            let panel = Panel::new();
            untracked(|| {
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                panel.snapshot.set(Some(PreviewSnapshot {
                    component_name: "Index".into(),
                    ..Default::default()
                }));
                install(
                    panel.views[0],
                    vec![UiInspectorNode {
                        id: "btn_1".into(),
                        widget_type: "Button".into(),
                        text: "Go".into(),
                        ..Default::default()
                    }],
                );
                panel.views[0].selected.set(Some(0));
            });
            view().size_full().child(pane(panel))
        }

        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<InspectHarness>());
        cfg.viewport = Size::new(px(640.), px(640.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("a11yRole")?;
        app.wait_for("contrastRatio")?;
        app.type_text("id:inspector.attribute-search", "contrastRatio")?;
        app.wait_for("contrastRatio")?;
        app.wait_for_gone("a11yRole", Duration::from_secs(1))
    }
}
