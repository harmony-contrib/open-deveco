use super::*;
use super::{
    model::{self, Key, Node, Results, Tab},
    toolbar::Group,
};
use crate::controls::{hint_tooltip, lucide_icon, rows::Rows};
use nsh_core::element::{KeyOptions, on_key_with};
use open_deveco_core::model::TodoRule;

fn keys(anchor: ElementRef, activate: impl Fn() + Copy + 'static) {
    let focused = signal(false);
    anchor.on_focus_in(move || focused.set(true));
    anchor.on_focus_out(move || focused.set(false));
    effect(move || {
        if !focused.get() {
            return;
        }
        let opts = KeyOptions {
            for_focus: true,
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        };
        on_key_with("enter", opts, move |_| activate());
        if model::tab() != Tab::Current {
            for (keys, group) in [
                ("ctrl+m", Group::Modules),
                ("ctrl+p", Group::Packages),
                ("ctrl+f", Group::Flatten),
            ] {
                on_key_with(keys, opts, move |_| group.toggle());
            }
        }
    });
}

fn hit_label(item: &TodoMatch, rule: Option<&TodoRule>) -> View {
    let first = item.text.lines().next().unwrap_or_default();
    let mut label = text(if rule.is_some() {
        first.to_string()
    } else {
        format!("[{}] {first}", item.name)
    })
    .flex_1()
    .min_w(px(0.))
    .truncate()
    .text_size(px(12.))
    .text_color(|| theme().foreground);
    if let Some(rule) = rule {
        if rule.italic {
            label = label.italic();
        }
        if rule.bold {
            label = label.font_weight(FontWeight::BOLD);
        }
        if let Ok(c) = Hsla::parse_hex(&rule.foreground) {
            label = label.text_color(c);
        }
        if let Ok(c) = Hsla::parse_hex(&rule.background) {
            label = label.bg(c);
        }
        if let Ok(c) = Hsla::parse_hex(&rule.effect_color) {
            label = crate::highlighter::apply_todo_effect(label, rule.effect, c);
        }
    }
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
        .child(rule.map(|r| {
            text(match r.icon {
                TodoIcon::Check => "✓",
                TodoIcon::Question => "?",
                TodoIcon::Important => "!",
            })
            .text_size(px(13.))
            .font_weight(FontWeight::BOLD)
            .text_color(|| theme().primary)
        }))
        .child(
            text(format!("{}:{}", item.line, item.column))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(label)
}

fn row(
    rows: Rows,
    rank: usize,
    node: &Node,
    expanded: Option<bool>,
    entry: Option<&TodoMatch>,
    rule: Option<&TodoRule>,
    selected: Memo<Key>,
) -> View {
    let anchor = element_ref();
    let key = stored(node.key.clone());
    let active = move || key.with(|k| selected.with(|s| s == &*k));
    let choose = move || model::select(key.get());
    let toggle = move || {
        if expanded.is_some() {
            model::toggle(&key.get());
            rows.restore_after_render(rank);
        }
    };
    rows.bind(move || rank, node.level, anchor, move || expanded, toggle);
    anchor.on_focus_in(choose);
    let id = node.key.id();
    let accessible = entry.map_or_else(
        || node.text.clone(),
        |hit| format!("{}:{} {}", hit.line, hit.column, hit.text),
    );
    let entry = stored(entry.cloned());
    let activate = move || match entry.get() {
        Some(item) => todo::navigate(&item),
        None => toggle(),
    };
    keys(anchor, activate);
    effect(move || {
        if active() {
            anchor.reveal(Default::default());
        }
    });
    let mut body = view()
        .role(AccessibilityRole::TreeItem)
        .focusable(true)
        .element_ref(&anchor)
        .test_id(id)
        .label(SharedString::from(accessible.clone()))
        .accessibility_state(move || AccessibilityState {
            selected: active(),
            expanded,
            ..Default::default()
        })
        .on_press(move |event: &PressEvent| {
            anchor.focus();
            choose();
            if expanded.is_some()
                || event.clicks >= 2
                || model::options().with_untracked(|o| o.single_click)
            {
                activate()
            }
        })
        .tooltip(hint_tooltip(SharedString::from(accessible)))
        .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
        .flex_row()
        .items_center()
        .w_full()
        .min_w(px(0.))
        .flex_shrink_0()
        .h(px(23.))
        .pl(px(4. + node.level.min(12) as f32 * 12.))
        .pr_1()
        .gap_1()
        .rounded(px(3.))
        .bg(move || {
            if active() {
                theme().sidebar_accent
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().accent));
    if let Some(open) = expanded {
        body = body.child(lucide_icon(
            if open {
                Lucide::ChevronDown
            } else {
                Lucide::ChevronRight
            },
            12.,
            || color(theme().muted_foreground),
        ));
    }
    if let Some(label) = entry.with(|v| v.as_ref().map(|v| hit_label(v, rule))) {
        return body.child(label);
    }
    let icon = match node.key {
        Key::Root if model::tab() != Tab::Current => Lucide::ListTree,
        Key::File(_) | Key::Root => Lucide::FileCode,
        Key::Module(_) => Lucide::FolderRoot,
        _ => Lucide::Folder,
    };
    let caption = if node.key == Key::Root {
        node.text.clone()
    } else {
        format!("{} ({})", node.text, node.count)
    };
    body.child(lucide_icon(icon, 14., || color(theme().muted_foreground)))
        .child(
            text(caption)
                .text_size(px(12.))
                .truncate()
                .text_color(|| theme().sidebar_foreground),
        )
}

pub(super) fn panel(tree: Results) -> impl IntoElement {
    let rows = Rows::new();
    let selected = computed(move || {
        let s = model::selected();
        if tree.get().nodes.iter().any(|n| n.key == s) {
            s
        } else {
            Key::Root
        }
    });
    let rules = computed(|| index().with(|s| s.rules.clone()));
    let closed = computed(model::collapsed);
    scroll()
        .test_id("todo.list")
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .child(
            view()
                .w_full()
                .min_w(px(0.))
                .flex_col()
                .flex_shrink_0()
                .child(when(|| draft().with(|s| s.expanded), pattern_editor))
                .child(when(
                    || draft().with(|s| s.error.is_some()),
                    || {
                        view()
                            .test_id("todo.pattern-error")
                            .child(crate::panels::error_banner(|| {
                                draft().with(|s| s.error.clone().unwrap_or_default().into())
                            }))
                    },
                ))
                .child(when(
                    || index().with(|s| s.error.is_some()),
                    || {
                        crate::panels::error_banner(|| {
                            format!(
                                "{}: {}",
                                nsh_core::t!("todo.scan_failed"),
                                index().with(|s| s.error.clone().unwrap_or_default())
                            )
                            .into()
                        })
                    },
                ))
                .child(when(|| draft().with(|s| s.expanded), || dynamic(patterns)))
                .child(dynamic(move || {
                    let result = tree.get();
                    let rules = rules.get();
                    let closed = closed.get();
                    let mut list = view()
                        .w_full()
                        .flex_col()
                        .min_w(px(0.))
                        .p_1()
                        .flex_shrink_0();
                    for (rank, i) in result.visible(&closed).into_iter().enumerate() {
                        let node = &result.nodes[i];
                        let hit = node.hit.map(|i| &result.items[i]);
                        let rule = hit.and_then(|m| {
                            rules.as_ref()?.rules.iter().find(|r| r.pattern == m.name)
                        });
                        let expanded =
                            (hit.is_none() && node.count > 0).then(|| !closed.contains(&node.key));
                        list = list.child(row(rows, rank, node, expanded, hit, rule, selected));
                    }
                    list
                }))
                .child(when(
                    || index().with(|s| s.busy()),
                    || {
                        text(tr("panels.profiler_busy"))
                            .px_2()
                            .text_color(|| theme().muted_foreground)
                    },
                ))
                .child(when(
                    move || {
                        tree.get().nodes[0].count == 0
                            && !index().with(|s| s.busy())
                            && index().with(|s| s.error.is_none())
                    },
                    || {
                        view()
                            .test_id("todo.empty")
                            .px_2()
                            .child(text(tr("todo.empty")).text_color(|| theme().muted_foreground))
                    },
                )),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;
    use nsh_testing::Headless;
    use open_deveco_core::model::TodoRules;
    use std::path::PathBuf;

    const UTF16_SOURCE: &str =
        "// 😀 TODO demo\n// 🚀🔥🧪 FIXME check\n// 中文说明 TODO demo\n// TODO demo\n";

    static TREE_TEST_ROOT: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

    #[component]
    fn TreeUtf16Harness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let root = TREE_TEST_ROOT.lock().unwrap().clone().unwrap();
        let file = root.join("Markers.ets");
        let file_str = file.to_string_lossy().into_owned();
        store::seed_project_context(root.clone(), "tree-utf16", Vec::new());
        store::seed_test_files(&[(&file_str, UTF16_SOURCE, false, false)]);
        todo::index().update(|s| {
            s.root = Some(root);
            s.patterns = Some(open_deveco_core::TodoPattern::defaults());
            s.rules = Some(TodoRules::default());
            s.items = std::rc::Rc::new(vec![
                TodoMatch {
                    path: file.clone(),
                    line: 1,
                    column: 7,
                    name: "TODO".into(),
                    text: "TODO demo".into(),
                },
                TodoMatch {
                    path: file.clone(),
                    line: 2,
                    column: 11,
                    name: "FIXME".into(),
                    text: "FIXME check".into(),
                },
                TodoMatch {
                    path: file.clone(),
                    line: 3,
                    column: 9,
                    name: "TODO".into(),
                    text: "TODO demo".into(),
                },
                TodoMatch {
                    path: file,
                    line: 4,
                    column: 4,
                    name: "TODO".into(),
                    text: "TODO demo".into(),
                },
            ]);
        });
        model::options().update(|o| o.single_click = true);
        let results = model::results();
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                let (line, col) = store::editor_cursor_pos();
                format!("TargetCursor {line}:{col}")
            }))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .flex_row()
                    .child(view().w(px(450.)).h_full().child(panel(results)))
                    .child(
                        view()
                            .w(px(450.))
                            .h_full()
                            .child(super::super::preview::panel(results)),
                    ),
            )
    }

    #[test]
    fn todo_tree_renders_and_navigates_one_based_utf16_columns() -> Result<(), String> {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                *TREE_TEST_ROOT.lock().unwrap() = None;
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        *TREE_TEST_ROOT.lock().unwrap() = Some(root);
        let _reset = Reset;

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TreeUtf16Harness>());
            config.environment.os = nsh_core::platform::Os::Linux;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(960.), px(600.));
            let mut app = Headless::start(config).unwrap();

            for (label, line, col) in [
                ("1:7 TODO demo", 1, 7),
                ("2:11 FIXME check", 2, 11),
                ("3:9 TODO demo", 3, 9),
                ("4:4 TODO demo", 4, 4),
            ] {
                app.wait_for(label)?;
                app.press(label)?;
                app.wait_for(&format!("TargetCursor {line}:{col}"))?;
            }
        }
        Ok(())
    }
}
