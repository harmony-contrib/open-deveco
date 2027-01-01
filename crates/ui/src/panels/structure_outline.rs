//! Left tool window for navigating the active editor's declarations.
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::controls::{
    button, context_menu_action, hint_tooltip, icon_button, icon_menu, icon_menu_check_action,
    item_background, lucide_icon, rows::Rows, semantic_icon, text_field, with_context_menu,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::{
    self,
    structure::{self, Options, Row},
};

pub(super) fn toolbar() -> impl IntoElement {
    let prefs = structure::options();
    let sorted = move || prefs.with(|o| o.sort);
    let sort = move || prefs.update(|o| o.sort = !o.sort);
    let menu = icon_menu(Lucide::EllipsisVertical, "structure.options", 26.)
        .child(icon_menu_check_action(sorted, tr("structure.sort"), sort))
        .child(icon_menu_check_action(
            move || prefs.with(|o| o.group),
            tr("structure.group"),
            move || prefs.update(|o| o.group = !o.group),
        ))
        .child(icon_menu_check_action(
            move || prefs.with(|o| o.fields),
            tr("structure.fields"),
            move || prefs.update(|o| o.fields = !o.fields),
        ))
        .child(icon_menu_check_action(
            move || prefs.with(|o| o.from_source),
            tr("structure.from_source"),
            move || prefs.update(|o| o.from_source = !o.from_source),
        ))
        .child(icon_menu_check_action(
            move || prefs.with(|o| o.to_source),
            tr("structure.to_source"),
            move || prefs.update(|o| o.to_source = !o.to_source),
        ));
    view()
        .flex_row()
        .items_center()
        .child(icon_button(
            Lucide::ArrowDownAZ,
            tr("structure.sort"),
            sorted,
            sort,
        ))
        .child(icon_button(
            Lucide::ChevronsUpDown,
            tr("explorer.expand_all"),
            || false,
            move || prefs.update(|o| o.fold_all(false)),
        ))
        .child(icon_button(
            Lucide::ChevronsDownUp,
            tr("explorer.collapse_all"),
            || false,
            move || prefs.update(|o| o.fold_all(true)),
        ))
        .child(menu)
}

fn row(
    rows: Rows,
    value: ReadSignal<Row>,
    rank: ReadSignal<usize>,
    prefs: Signal<Options>,
    selected: Signal<Option<usize>>,
) -> impl IntoElement {
    let Row { index, item, .. } = value.get_untracked();
    let code_label = store::document_symbol_code_label(&item.symbol);
    let name = item.symbol.name;
    let kind = item.symbol.kind;
    let at = item.selection;
    let depth = item.symbol.depth;
    let anchor = element_ref();
    let active = move || selected.get() == Some(index);
    let expanded = move || value.with(|r| r.expanded);
    let toggle = move || prefs.update(|o| o.toggle(index));
    let open = move || store::navigation::jump(at.line + 1, at.column + 1);
    rows.bind(move || rank.get(), depth, anchor, expanded, toggle);
    anchor.on_focus_in(move || {
        selected.set(Some(index));
        if prefs.with_untracked(|o| o.to_source) {
            structure::preview(at);
        }
    });
    effect(move || {
        if active() {
            anchor.reveal(Default::default());
        }
    });
    let chevron = view().w(px(16.)).h(px(20.)).flex_shrink_0().child(when(
        move || expanded().is_some(),
        move || {
            button()
                .test_id(&format!("structure.toggle:{index}"))
                .accessibility_label(tr("source.expand"))
                .on_press(toggle)
                .w_full()
                .h_full()
                .items_center()
                .justify_center()
                .child(
                    view()
                        .rotate(move || {
                            if expanded() == Some(true) {
                                deg(90.)
                            } else {
                                deg(0.)
                            }
                        })
                        .child(lucide_icon(Lucide::ChevronRight, 12., move || {
                            color(crate::controls::item_color(active()))
                        })),
                )
        },
    ));
    let badges = kind
        .split_whitespace()
        .filter(|s| s.starts_with('@') || matches!(*s, "private" | "protected" | "public"))
        .map(|s| {
            let decorator = s.starts_with('@');
            text(s.to_owned())
                .text_size(px(10.))
                .px(px(2.))
                .rounded(px(3.))
                .bg(move || {
                    if decorator {
                        theme().ring.opacity(0.1)
                    } else {
                        theme().muted
                    }
                })
                .text_color(move || {
                    if decorator {
                        crate::theme::link()
                    } else {
                        theme().muted_foreground
                    }
                })
                .into_element()
        });
    let display_name = code_label
        .as_ref()
        .map(|l| l.text())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{name}{}", item.detail));
    let label_element = {
        let spans = code_label
            .as_ref()
            .map(|l| l.rendered_spans())
            .unwrap_or_default();
        let default_fg = move || {
            if active() {
                theme().sidebar_primary_foreground
            } else {
                theme().sidebar_foreground
            }
        };
        if spans.is_empty() {
            view().min_w(px(0.)).flex_shrink(1.).child(
                text(format!("{name}{}", item.detail))
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(default_fg),
            )
        } else {
            let mut row_text = view()
                .min_w(px(0.))
                .flex_shrink(1.)
                .flex_row()
                .items_center()
                .overflow_hidden();
            for (fragment, highlight_name) in spans {
                row_text =
                    row_text.child(text(fragment).text_size(px(12.5)).text_color(move || {
                        store::code_label_highlight_color(
                            highlight_name.as_deref(),
                            active(),
                            default_fg(),
                        )
                    }));
            }
            row_text
        }
    };
    let trigger = view()
        .role(AccessibilityRole::TreeItem)
        .test_id(&format!("structure.node:{index}"))
        .focusable(true)
        .element_ref(&anchor)
        .label(SharedString::from(format!("{display_name}, {kind}")))
        .accessibility_state(move || AccessibilityState {
            selected: active(),
            expanded: expanded(),
            ..Default::default()
        })
        .on_press(move |event: &PressEvent| {
            if event.clicks == 1 {
                anchor.focus();
            } else {
                open();
            }
        })
        .tooltip(hint_tooltip(SharedString::from(format!(
            "{display_name} · {kind} · {}:{}",
            at.line + 1,
            at.column + 1
        ))))
        .min_w(px(0.))
        .flex_1()
        .h(px(22.))
        .px_1()
        .flex_row()
        .items_center()
        .gap_1()
        .rounded(px(4.))
        .bg(move || item_background(active(), false))
        .hover(|s| s.bg(move || item_background(active(), true)))
        .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
        .child(semantic_icon(crate::icons::outline_icon(&kind), 15.))
        .child(label_element)
        .children(badges);
    view()
        .flex_row()
        .items_center()
        .w_full()
        .min_w(px(0.))
        .pl(px((depth * 16) as f32))
        .child(chevron)
        .child(with_context_menu(
            trigger,
            [
                context_menu_action(
                    Some(Lucide::FileCode),
                    tr("context.open"),
                    None,
                    || false,
                    open,
                )
                .into_element(),
                context_menu_action(
                    Some(Lucide::Copy),
                    tr("context.copy_symbol"),
                    None,
                    || false,
                    move || {
                        store::copy_text_to_clipboard(
                            &nsh_core::t!("context.copy_symbol"),
                            name.clone(),
                        )
                    },
                )
                .into_element(),
            ],
        ))
}

pub fn structure_outline_body() -> impl IntoElement {
    let prefs = structure::options();
    let items = structure::symbols();
    let selected = structure::selection(items, prefs);
    let query = signal(String::new());
    let rows = Rows::new();
    let visible = computed(move || {
        items.with(|items| {
            prefs.with(|prefs| query.with(|query| structure::visible(items, prefs, query)))
        })
    });
    let tree = each(
        move || visible.get(),
        |row| {
            let s = &row.item;
            (
                row.index,
                s.symbol.depth,
                s.selection,
                s.symbol.name.clone(),
                s.symbol.kind.clone(),
                s.detail.clone(),
            )
        },
        move |value, rank| row(rows, value, rank, prefs, selected),
    );
    view()
        .flex_col()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(
            view().px_1p5().pb_1p5().flex_shrink_0().child(
                text_field()
                    .test_id("structure.filter")
                    .w_full()
                    .h(px(26.))
                    .placeholder(tr_string("structure.filter"))
                    .value(move || query.get())
                    .on_change(move |s: &str| query.set(s.to_owned()))
                    .on_submit(move |_: &str| {
                        if let Some(pos) = visible.with_untracked(|v| {
                            v.iter().find(|r| r.matches).map(|r| r.item.selection)
                        }) {
                            store::navigation::jump(pos.line + 1, pos.column + 1);
                        }
                    }),
            ),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_w(px(0.))
                .min_h(px(0.))
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.))
                        .px_1p5()
                        .flex_col()
                        .child(when(
                            move || visible.with(Vec::is_empty),
                            move || {
                                text(move || {
                                    if items.with(Vec::is_empty) {
                                        tr("explorer.no_outline")()
                                    } else {
                                        tr("structure.no_match")()
                                    }
                                })
                                .text_size(px(12.5))
                                .text_color(|| theme().muted_foreground)
                            },
                        ))
                        .child(tree),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn OutlineHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
        crate::store::seed_plugin_editor();
        crate::store::seed_outline_symbols(vec![open_deveco_core::OutlineSymbol {
            name: "build".into(),
            kind: "method".into(),
            line: 24,
            depth: 0,
            ..Default::default()
        }]);
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(structure_outline_body())
            .child(text(move || {
                let (line, col) = store::editor_cursor_pos();
                format!("cursor={line}:{col}")
            }))
    }

    #[test]
    fn clicking_outline_symbol_jumps_to_line() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OutlineHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(320.0), px(400.0));
        let mut app = Headless::start(config).expect("start outline harness");

        app.wait_for("build")?;
        app.press("build")?;
        app.wait_for("cursor=24:1")?;
        Ok(())
    }

    #[component]
    fn StructureCopyHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::seed_outline_symbols(vec![open_deveco_core::OutlineSymbol {
            name: "fn_UNIQUE_SYMBOL_MARKER_323".into(),
            kind: "method".into(),
            line: 12,
            depth: 0,
            ..Default::default()
        }]);
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(structure_outline_body())
            .child(text(|| format!("status={}", store::status_message())))
            .child(text(|| {
                let lines: Vec<_> = store::build_output::lines(store::build_output::Page::Build)
                    .into_iter()
                    .map(|l| l.to_string())
                    .collect();
                format!("build={}|{}", lines.len(), lines.join("\n"))
            }))
    }

    #[test]
    fn copy_symbol_keeps_symbol_name_out_of_status_and_build_output() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<StructureCopyHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(360.0), px(420.0));
        let mut app = Headless::start(config).expect("start structure copy harness");

        app.wait_for("id:structure.node:0")?;
        app.right_click("id:structure.node:0")?;
        app.wait_for("Copy Symbol Name")?;
        app.press("Copy Symbol Name")?;
        app.wait_for("status=Copy requested")?;
        assert_eq!(
            app.screen().clipboard(),
            Some("fn_UNIQUE_SYMBOL_MARKER_323")
        );
        assert!(
            !app.screen()
                .texts()
                .iter()
                .any(|t| t.starts_with("status=") && t.contains("UNIQUE_SYMBOL_MARKER_323"))
        );
        assert!(app.screen().shows("build=0|"));
        Ok(())
    }

    #[component]
    fn TreeHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
        store::seed_plugin_editor_arkts(
            "@Entry\n@Component\nstruct Index {\n  @State message: string = ''\n\n  build() {}\n}",
        );
        store::seed_outline_symbols(
            [
                ("Index", "@Entry @Component struct", 3, 0),
                ("message", "@State field", 4, 1),
                ("build", "method", 6, 1),
            ]
            .into_iter()
            .map(
                |(name, kind, line, depth)| open_deveco_core::OutlineSymbol {
                    name: name.into(),
                    kind: kind.into(),
                    line,
                    depth,
                    ..Default::default()
                },
            )
            .collect(),
        );
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(toolbar())
            .child(structure_outline_body())
            .child(text(move || {
                let (line, col) = store::editor_cursor_pos();
                format!("cursor={line}:{col}")
            }))
    }

    #[test]
    fn tree_arrows_preview_identifiers_and_keep_keyboard_navigation() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TreeHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(320.), px(400.));
        let mut app = Headless::start(config).expect("start structure");
        app.wait_for("@Component")?;
        app.press("id:structure.node:0")?;
        app.wait_for("cursor=3:8")?;
        app.press_key("down")?;
        app.wait_for("cursor=6:3")?;
        app.press_key("down")?;
        app.wait_for("cursor=4:10")?;
        app.press_key("left")?;
        app.wait_for("cursor=3:8")?;
        app.press_key("left")?;
        app.wait_for_gone("id:structure.node:2", std::time::Duration::from_secs(1))?;
        app.type_text("id:structure.filter", "bUilD")?;
        app.wait_for("id:structure.node:2")?;
        app.wait_for_gone("id:structure.node:1", std::time::Duration::from_secs(1))?;
        app.press_key("enter")?;
        app.wait_for("cursor=6:3")?;
        Ok(())
    }

    #[test]
    fn filtering_expands_ancestors_and_clearing_restores_collapse() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TreeHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(320.), px(400.));
        let mut app = Headless::start(config).expect("start structure");
        app.wait_for("id:structure.node:1")?;
        app.wait_for("id:structure.node:2")?;
        app.press("id:structure.toggle:0")?;
        app.wait_for_gone("id:structure.node:1", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("id:structure.node:2", std::time::Duration::from_secs(1))?;

        app.type_text("id:structure.filter", "mes")?;
        app.wait_for("id:structure.node:1")?;
        app.wait_for_gone("id:structure.node:2", std::time::Duration::from_secs(1))?;
        app.clear("id:structure.filter")?;
        app.wait_for_gone("id:structure.node:1", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("id:structure.node:2", std::time::Duration::from_secs(1))?;

        app.press("id:structure.toggle:0")?;
        app.wait_for("id:structure.node:1")?;
        app.wait_for("id:structure.node:2")?;
        Ok(())
    }

    #[test]
    fn structure_menu_hides_fields_and_enter_navigates_without_auto_scroll() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TreeHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(360.), px(430.));
        let mut app = Headless::start(config).expect("start structure");
        app.wait_for("id:structure.node:1")?;
        app.press("id:structure.node:0")?;
        app.wait_for("cursor=3:8")?;
        app.press("结构视图选项")?;
        app.press("显示字段")?;
        app.wait_for_gone("id:structure.node:1", std::time::Duration::from_secs(1))?;
        app.press("结构视图选项")?;
        app.press("单击打开")?;
        app.press("id:structure.node:2")?;
        app.wait_for("cursor=3:8")?;
        app.press_key("enter")?;
        app.wait_for("cursor=6:3")?;
        Ok(())
    }

    #[test]
    fn structure_options_expose_checkbox_state_and_keyboard_toggle() -> Result<(), String> {
        use nsh_core::Checked;

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TreeHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(360.), px(430.));
        let mut app = Headless::start(config).expect("start structure");
        app.wait_for("id:structure.node:1")?;
        app.press("结构视图选项")?;
        app.wait_for("role:menuitemcheckbox[按字母排序]")?;
        assert_eq!(app.screen().count("role:menuitemcheckbox[按字母排序]")?, 1);
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemcheckbox[按字母排序]")?
                .checked,
            Some(Checked::False)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemcheckbox[按类型分组]")?
                .checked,
            Some(Checked::True)
        );
        app.press_key("down")?;
        app.press_key("space")?;
        app.wait_for_gone(
            "role:menuitemcheckbox[按字母排序]",
            std::time::Duration::from_secs(1),
        )?;
        app.press("结构视图选项")?;
        app.wait_for("role:menuitemcheckbox[按字母排序]")?;
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemcheckbox[按字母排序]")?
                .checked,
            Some(Checked::True)
        );
        app.press_key("down")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for_gone(
            "role:menuitemcheckbox[按类型分组]",
            std::time::Duration::from_secs(1),
        )?;
        app.press("结构视图选项")?;
        app.wait_for("role:menuitemcheckbox[按类型分组]")?;
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemcheckbox[按类型分组]")?
                .checked,
            Some(Checked::False)
        );
        Ok(())
    }

    #[component]
    fn LabeledTreeHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
        store::seed_plugin_editor_arkts(
            "@Entry\n@Component\nstruct Index {\n  @State message: string = ''\n\n  build() {}\n}",
        );
        let active_path = store::active_file_path().unwrap();
        let label = open_deveco_core::CodeLabel {
            code: "pub fn build(): void".into(),
            spans: vec![
                open_deveco_core::CodeLabelSpan::Literal {
                    text: "pub fn ".into(),
                    highlight_name: Some("keyword".into()),
                },
                open_deveco_core::CodeLabelSpan::Literal {
                    text: "build".into(),
                    highlight_name: Some("title".into()),
                },
                open_deveco_core::CodeLabelSpan::Literal {
                    text: "(): void".into(),
                    highlight_name: None,
                },
            ],
            filter_range: open_deveco_core::CodeLabelRange { start: 7, end: 12 },
        };
        store::seed_document_symbol_code_labels(active_path, vec![((6, 1, "build".into()), label)]);
        store::seed_outline_symbols(
            [
                ("Index", "@Entry @Component struct", 3, 0),
                ("message", "@State field", 4, 1),
                ("build", "method", 6, 1),
            ]
            .into_iter()
            .map(
                |(name, kind, line, depth)| open_deveco_core::OutlineSymbol {
                    name: name.into(),
                    kind: kind.into(),
                    line,
                    depth,
                    ..Default::default()
                },
            )
            .collect(),
        );
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(toolbar())
            .child(structure_outline_body())
    }

    #[test]
    fn structure_outline_renders_and_filters_styled_code_labels() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<LabeledTreeHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(360.), px(430.));
        let mut app = Headless::start(config).expect("start structure");
        app.wait_for("pub fn ")?;
        app.wait_for("build")?;
        app.wait_for("(): void")?;
        app.type_text("id:structure.filter", "void")?;
        app.wait_for("id:structure.node:2")?;
        app.wait_for_gone("id:structure.node:1", std::time::Duration::from_secs(1))?;
        Ok(())
    }
}
