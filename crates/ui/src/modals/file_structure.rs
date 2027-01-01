//! Transient File Structure popup for jumping to the active document's symbols.
use crate::controls::{
    button, item_background, lucide_icon, modal_layer, modal_shell, option_checkbox, popup_key,
    secondary_button, semantic_icon, text_field,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::{self, structure::Row};
use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

fn jump_to(item: &open_deveco_core::StructureSymbol) {
    store::structure::close_popup();
    store::navigation::jump(
        item.selection.line.saturating_add(1),
        item.selection.column.saturating_add(1),
    );
}

fn symbol_row(value: ReadSignal<Row>, position: ReadSignal<usize>) -> impl IntoElement {
    let Row { index, item, .. } = value.get_untracked();
    let jump_item = item.clone();
    let code_label = store::document_symbol_code_label(&item.symbol);
    let name = item.symbol.name;
    let kind = item.symbol.kind;
    let detail = item.detail;
    let at = item.selection;
    let depth = item.symbol.depth;
    let active = move || store::structure::popup_selected() == position.get();
    let expanded = move || value.with(|row| row.expanded);
    let display_name = code_label
        .as_ref()
        .map(|label| label.text())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| format!("{name}{detail}"));
    let label_element = {
        let spans = code_label
            .as_ref()
            .map(|label| label.rendered_spans())
            .unwrap_or_default();
        let default_fg = move || {
            if active() {
                theme().sidebar_primary_foreground
            } else {
                theme().popover_foreground
            }
        };
        if spans.is_empty() {
            view().min_w(px(0.)).flex_shrink(1.).child(
                text(format!("{name}{detail}"))
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.5))
                    .line_height(LineHeight::Normal)
                    .text_color(default_fg),
            )
        } else {
            let mut label = view()
                .min_w(px(0.))
                .flex_shrink(1.)
                .flex_row()
                .items_center()
                .overflow_hidden();
            for (fragment, highlight_name) in spans {
                label = label.child(
                    text(fragment)
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || {
                            store::code_label_highlight_color(
                                highlight_name.as_deref(),
                                active(),
                                default_fg(),
                            )
                        }),
                );
            }
            label
        }
    };
    let badges = kind
        .split_whitespace()
        .filter(|part| part.starts_with('@') || matches!(*part, "private" | "protected" | "public"))
        .map(|part| {
            let decorator = part.starts_with('@');
            text(part.to_owned())
                .px(px(2.))
                .rounded(px(3.))
                .text_size(px(10.))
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
    let chevron = view()
        .w(px(16.))
        .h(px(20.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .child(when(
            move || expanded().is_some(),
            move || {
                button()
                    .test_id(&format!("file-structure-toggle-{index}"))
                    .accessibility_label(tr("source.expand"))
                    .expanded(expanded)
                    .on_press(move || {
                        let open = expanded().unwrap_or(false);
                        store::structure::set_popup_expanded(index, !open);
                    })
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
    view()
        .test_id(&format!("file-structure-row-{index}"))
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .pl(px((depth * 16) as f32))
        .child(chevron)
        .child(
            button()
                .test_id(&format!("file-structure-item-{index}"))
                .selected(active)
                .expanded(expanded)
                .accessibility_label(SharedString::from(format!("{display_name}, {kind}")))
                .tooltip(crate::controls::hint_tooltip(SharedString::from(format!(
                    "{display_name} · {kind} · {}:{}",
                    at.line + 1,
                    at.column + 1
                ))))
                .cursor_pointer()
                .flex_1()
                .min_w(px(0.))
                .flex_row()
                .items_center()
                .gap_2()
                .justify_start()
                .px_2()
                .py_1p5()
                .rounded(px(3.))
                .bg(move || item_background(active(), false))
                .hover(move |style| style.bg(move || item_background(active(), true)))
                .focus_visible(|style| style.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(move || jump_to(&jump_item))
                .child(semantic_icon(crate::icons::outline_icon(&kind), 15.))
                .child(label_element)
                .children(badges)
                .child(view().flex_1()),
        )
}

pub(crate) fn file_structure_modal() -> impl IntoElement {
    let items = store::structure::symbols();
    let rows = computed(move || {
        let query = store::structure::popup_query();
        let expanded = store::structure::popup_expanded();
        items.with(|items| store::structure::popup_visible_with(items, &query, &expanded))
    });
    super::dismiss_on_escape(move || {
        let selected = store::structure::popup_selected();
        let item = rows.with_untracked(|rows| rows.get(selected).map(|row| row.item.clone()));
        store::structure::escape_popup(items, item);
    });
    let jump_selected = move || {
        if !store::structure::popup_open() {
            return;
        }
        let selected = store::structure::popup_selected();
        let item = rows.with_untracked(|rows| {
            rows.get(selected)
                .filter(|row| row.matches)
                .or_else(|| rows.iter().skip(selected).find(|row| row.matches))
                .or_else(|| rows.iter().find(|row| row.matches))
                .map(|row| row.item.clone())
        });
        if let Some(item) = item {
            jump_to(&item);
        }
    };
    for (key, forward) in [("up", false), ("down", true)] {
        nsh_core::element::on_key_with(
            key,
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                over_focused: nsh_core::keymap::OverFocused::Always,
                repeat: true,
                ..Default::default()
            },
            move |_| {
                let len = rows.with_untracked(Vec::len);
                store::structure::move_popup_selection(if forward { 1 } else { -1 }, len);
            },
        );
    }
    for (key, forward) in [("left", false), ("right", true)] {
        nsh_core::element::on_key_with(
            key,
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                over_focused: nsh_core::keymap::OverFocused::Always,
                repeat: true,
                ..Default::default()
            },
            move |_| {
                let rows = rows.with_untracked(Clone::clone);
                store::structure::move_popup_horizontally(&rows, forward);
            },
        );
    }
    popup_key("enter", jump_selected);
    effect(move || {
        let len = rows.with(Vec::len);
        if len > 0 && store::structure::popup_selected() >= len {
            store::structure::set_popup_selected(len - 1);
        }
    });
    modal_layer(
        tr("menu.file_structure"),
        145,
        modal_shell(640.0)
            .test_id("file-structure-modal")
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text(tr("menu.file_structure"))
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().popover_foreground),
                    )
                    .when(store::structure::supports_inherited_members(), |header| {
                        header.child(
                            option_checkbox(
                                "structure.inherited",
                                store::structure::popup_inherited,
                                move |checked| {
                                    if store::structure::popup_inherited() != checked {
                                        store::structure::toggle_popup_inherited();
                                    }
                                },
                            )
                            .test_id("file-structure-inherited"),
                        )
                    }),
            )
            .child(
                text_field()
                    .test_id("file-structure-filter")
                    .auto_focus(true)
                    .submit_behavior(SubmitBehavior::Submit)
                    .w_full()
                    .h(px(32.))
                    .value(store::structure::popup_query)
                    .on_change(move |value: &str| {
                        store::structure::set_popup_query(value.to_owned());
                    })
                    .on_submit(move |_: &str| jump_selected())
                    .placeholder(tr_string("structure.filter")),
            )
            .child(when(
                move || rows.with(Vec::is_empty),
                || {
                    view().test_id("file-structure-empty").w_full().p_2().child(
                        text(move || {
                            if store::structure::popup_query().trim().is_empty() {
                                tr("explorer.no_outline")()
                            } else {
                                tr("structure.no_match")()
                            }
                        })
                        .text_size(px(12.))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().muted_foreground),
                    )
                },
            ))
            .child(when(
                move || !rows.with(Vec::is_empty),
                move || {
                    let list = each(
                        move || rows.get(),
                        |row| {
                            (
                                row.index,
                                row.item.symbol.name.clone(),
                                row.item.symbol.kind.clone(),
                                row.item.selection,
                            )
                        },
                        symbol_row,
                    );
                    scroll().w_full().max_h(px(360.)).child(
                        view()
                            .role(AccessibilityRole::Listbox)
                            .w_full()
                            .flex_col()
                            .gap_0p5()
                            .child(list),
                    )
                },
            ))
            .child(
                view().w_full().flex_row().justify_end().child(
                    secondary_button(tr("modals.cancel"), store::structure::cancel_popup)
                        .test_id("file-structure-cancel"),
                ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::OutlineSymbol;
    use std::time::Duration;

    const TIMEOUT: Duration = Duration::from_secs(1);

    fn outline_symbol(name: &str, kind: &str, line: u32, depth: usize) -> OutlineSymbol {
        OutlineSymbol {
            name: name.into(),
            kind: kind.into(),
            line,
            depth,
            ..Default::default()
        }
    }

    fn init() {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::highlighter::register_ide_languages();
        crate::projects::test_scope();
    }

    #[component]
    fn PopupHarness() -> impl IntoElement {
        init();
        store::seed_project_root(std::path::PathBuf::from("/samples/file-structure-957"));
        store::seed_plugin_editor_arkts(
            "@Entry\n@Component\nstruct Index {\n  @State message: string = ''\n\n  build() {\n    RelativeContainer() {\n      Column() {\n        Row() {}\n      }\n    }\n  }\n}",
        );
        store::seed_outline_symbols(vec![
            outline_symbol("Index", "@Entry @Component struct", 3, 0),
            outline_symbol("message", "@State field", 4, 1),
            outline_symbol("build", "method", 6, 1),
            outline_symbol("RelativeContainer", "component", 7, 2),
            outline_symbol("Column", "component", 8, 3),
            outline_symbol("Row", "component", 9, 4),
        ]);
        store::set_editor_cursor_pos(1, 1);
        store::select_left_stripe_tab(store::LeftToolTab::Bookmarks);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(text(|| {
                format!(
                    "Sidebar {} {}",
                    store::active_left_tab() == store::LeftToolTab::Bookmarks,
                    store::dock::show_left_sidebar()
                )
            }))
            .child(text(|| {
                format!("Selected {}", store::structure::popup_selected())
            }))
            .child(text(|| {
                format!("content={}", store::active_content().replace('\n', "|"))
            }))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::editor::editor_pane()),
            )
            .child(when(store::structure::popup_open, file_structure_modal))
    }

    fn start_popup() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PopupHarness>());
        config.viewport = Size::new(px(900.), px(620.));
        config.environment.os = Os::Linux;
        Headless::start(config).unwrap()
    }

    #[test]
    fn popup_filters_arrows_jumps_and_keeps_sidebar_state() -> Result<(), String> {
        let mut app = start_popup();
        app.wait_for("Cursor 1:1")?;
        app.wait_for("Sidebar true true")?;
        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-inherited")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("id:file-structure-row-1")?;
        app.wait_for("id:file-structure-row-2")?;
        assert!(app.screen().shows("Inherited members"));
        app.type_text("id:file-structure-filter", "bUilD")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("id:file-structure-row-2")?;
        app.wait_for_gone("id:file-structure-row-1", TIMEOUT)?;
        app.wait_for("Selected 1")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 6:3")?;
        app.wait_for("Sidebar true true")?;

        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("Selected 0")?;
        app.press_key("down")?;
        app.wait_for("Selected 1")?;
        app.press_key("down")?;
        app.wait_for("Selected 2")?;
        app.press_key("up")?;
        app.wait_for("Selected 1")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 6:3")?;
        app.wait_for("Sidebar true true")
    }

    #[test]
    fn escape_clears_filter_preserves_selection_and_enter_jumps() -> Result<(), String> {
        let mut app = start_popup();
        app.wait_for("Cursor 1:1")?;
        app.wait_for("id:workspace-editor")?;
        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-row-1")?;
        app.type_text("id:file-structure-filter", "message")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("id:file-structure-row-1")?;
        app.wait_for_gone("id:file-structure-row-2", TIMEOUT)?;
        app.wait_for("Selected 1")?;

        app.press_key("escape")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("id:file-structure-row-2")?;
        app.wait_for("Selected 1")?;
        app.wait_until("filter cleared", TIMEOUT, |screen| {
            screen
                .input_text("id:file-structure-filter")
                .is_ok_and(|text| text == Some(""))
        })?;
        assert!(app.screen().matches("id:file-structure-modal")?);

        app.press_key("enter")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 4:10")
    }

    #[component]
    fn EntryAbilityHarness() -> impl IntoElement {
        init();
        store::seed_project_root(std::path::PathBuf::from(
            "/samples/file-structure-1112-entry-ability",
        ));
        store::seed_plugin_editor_arkts(
            "import { UIAbility } from '@kit.AbilityKit';\n\nexport default class EntryAbility extends UIAbility {\n  onCreate(): void {}\n\n  onWindowStageCreate(): void {}\n\n  onWindowStageDestroy(): void {}\n}",
        );
        store::seed_outline_symbols(vec![
            outline_symbol("EntryAbility", "class", 3, 0),
            outline_symbol("onCreate", "method", 4, 1),
            outline_symbol("onWindowStageCreate", "method", 6, 1),
            outline_symbol("onWindowStageDestroy", "method", 8, 1),
        ]);
        store::set_editor_cursor_pos(1, 1);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(text(|| {
                format!("Selected {}", store::structure::popup_selected())
            }))
            .child(when(store::structure::popup_open, file_structure_modal))
    }

    #[test]
    fn escape_restores_entry_ability_filtered_rows_and_symbol_selection() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<EntryAbilityHarness>());
        config.viewport = Size::new(px(900.), px(620.));
        config.environment.os = Os::Linux;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Cursor 1:1")?;
        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-row-3")?;

        app.type_text("id:file-structure-filter", "onw")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("id:file-structure-row-2")?;
        app.wait_for("id:file-structure-row-3")?;
        app.wait_for_gone("id:file-structure-row-1", TIMEOUT)?;
        app.wait_for("Selected 1")?;
        app.press_key("down")?;
        app.wait_for("Selected 2")?;

        app.press_key("escape")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("id:file-structure-row-1")?;
        app.wait_for("Selected 3")?;
        app.wait_until("filter cleared", TIMEOUT, |screen| {
            screen
                .input_text("id:file-structure-filter")
                .is_ok_and(|text| text == Some(""))
        })?;
        assert!(app.screen().matches("id:file-structure-modal")?);

        app.press_key("enter")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 8:3")
    }

    #[test]
    fn second_escape_closes_modal_and_restores_editor_focus() -> Result<(), String> {
        let mut app = start_popup();
        app.wait_for("Cursor 1:1")?;
        app.wait_for("id:workspace-editor")?;
        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.type_text("id:file-structure-filter", "message")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for_gone("id:file-structure-row-2", TIMEOUT)?;
        app.wait_for("Selected 1")?;

        app.press_key("escape")?;
        app.wait_for("Selected 1")?;
        assert!(app.screen().matches("id:file-structure-modal")?);

        app.press_key("escape")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.press_key("q")?;
        app.wait_for("text:/content=.*q/")
    }

    #[test]
    fn popup_expands_arkts_containers_with_keyboard_and_mouse() -> Result<(), String> {
        let mut app = start_popup();
        app.wait_for("Cursor 1:1")?;
        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("id:file-structure-row-1")?;
        app.wait_for("id:file-structure-row-2")?;
        app.wait_for_gone("id:file-structure-row-3", TIMEOUT)?;

        app.press_key("down")?;
        app.wait_for("Selected 1")?;
        app.press_key("down")?;
        app.wait_for("Selected 2")?;
        app.press_key("right")?;
        app.wait_for("id:file-structure-row-3")?;
        app.wait_for("Selected 2")?;
        app.wait_for("Cursor 1:1")?;

        app.press_key("right")?;
        app.wait_for("Selected 3")?;
        app.press_key("right")?;
        app.wait_for("id:file-structure-row-4")?;
        app.wait_for("Cursor 1:1")?;
        app.press_key("down")?;
        app.wait_for("Selected 4")?;
        app.press_key("right")?;
        app.wait_for("id:file-structure-row-5")?;
        app.wait_for("Cursor 1:1")?;

        app.press_key("left")?;
        app.wait_for_gone("id:file-structure-row-5", TIMEOUT)?;
        app.wait_for("Selected 4")?;
        app.press_key("left")?;
        app.wait_for("Selected 3")?;
        app.press_key("left")?;
        app.wait_for_gone("id:file-structure-row-4", TIMEOUT)?;
        app.wait_for("Selected 3")?;
        app.press_key("left")?;
        app.wait_for("Selected 2")?;
        app.press_key("left")?;
        app.wait_for_gone("id:file-structure-row-3", TIMEOUT)?;
        app.wait_for("Selected 2")?;
        app.wait_for("Cursor 1:1")?;

        app.press("id:file-structure-toggle-2")?;
        app.wait_for("id:file-structure-row-3")?;
        app.wait_for("Cursor 1:1")?;
        app.press("id:file-structure-toggle-2")?;
        app.wait_for_gone("id:file-structure-row-3", TIMEOUT)?;
        app.wait_for("Cursor 1:1")?;

        app.press("id:file-structure-toggle-2")?;
        app.wait_for("id:file-structure-row-3")?;
        app.press("id:file-structure-toggle-3")?;
        app.wait_for("id:file-structure-row-4")?;
        app.press("id:file-structure-toggle-4")?;
        app.wait_for("id:file-structure-row-5")?;
        app.wait_for("Cursor 1:1")?;

        app.press_key("enter")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 6:3")?;

        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-row-2")?;
        app.press_key("down")?;
        app.wait_for("Selected 1")?;
        app.press_key("down")?;
        app.wait_for("Selected 2")?;
        app.press_key("right")?;
        app.wait_for("id:file-structure-row-3")?;
        app.press_key("right")?;
        app.wait_for("Selected 3")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 7:5")
    }

    #[component]
    fn EmptyHarness() -> impl IntoElement {
        init();
        store::seed_project_root(std::path::PathBuf::from(
            "/samples/file-structure-empty-957",
        ));
        store::seed_plugin_editor_arkts("struct Empty {}");
        store::seed_outline_symbols(Vec::new());
        store::set_editor_cursor_pos(1, 1);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(when(store::structure::popup_open, file_structure_modal))
    }

    #[test]
    fn popup_shows_empty_state_and_escape_keeps_cursor() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<EmptyHarness>());
        config.viewport = Size::new(px(900.), px(620.));
        config.environment.os = Os::Linux;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Cursor 1:1")?;
        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-empty")?;
        app.wait_for("No recognizable outline symbols in active file")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 1:1")?;

        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-empty")?;
        app.press_key("enter")?;
        app.wait_for("Cursor 1:1")?;
        app.wait_for("id:file-structure-modal")?;
        app.type_text("id:file-structure-filter", "missing")?;
        app.wait_for("No matching symbols")?;
        app.press_key("escape")?;
        app.wait_for("id:file-structure-empty")?;
        app.wait_for("No recognizable outline symbols in active file")?;
        assert!(app.screen().matches("id:file-structure-modal")?);
        app.press_key("escape")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 1:1")
    }

    #[component]
    fn UnsupportedLanguageHarness() -> impl IntoElement {
        init();
        store::seed_project_root(std::path::PathBuf::from(
            "/samples/file-structure-json5-957",
        ));
        store::test_seed_language_files(&[(
            "active.json5",
            open_deveco_core::LanguageId::Json5,
            "{\n  \"key\": 1\n}",
        )]);
        store::seed_outline_symbols(vec![outline_symbol("key", "key", 2, 0)]);
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(store::structure::open_popup)
                    .child(text("Open Structure")),
            )
            .child(when(store::structure::popup_open, file_structure_modal))
    }

    #[test]
    fn popup_hides_inherited_members_when_language_has_no_capability() -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<UnsupportedLanguageHarness>());
        config.viewport = Size::new(px(900.), px(620.));
        config.environment.os = Os::Linux;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Open Structure")?;
        app.press("Open Structure")?;
        app.wait_for("id:file-structure-row-0")?;
        assert_eq!(app.screen().count("id:file-structure-inherited")?, 0);
        assert!(!app.screen().shows("Inherited members"));
        Ok(())
    }

    #[component]
    fn UnsavedContentHarness() -> impl IntoElement {
        init();
        store::seed_project_root(std::path::PathBuf::from(
            "/samples/file-structure-unsaved-957",
        ));
        store::seed_test_files(&[(
            "active.ets",
            "struct Draft {\n      fresh() {}\n",
            false,
            true,
        )]);
        store::seed_outline_symbols(vec![outline_symbol("fresh", "method", 2, 0)]);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(when(store::structure::popup_open, file_structure_modal))
    }

    #[test]
    fn popup_jumps_using_unsaved_buffer_columns() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<UnsavedContentHarness>());
        config.viewport = Size::new(px(900.), px(620.));
        config.environment.os = Os::Linux;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Cursor 1:1")?;
        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-row-0")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 2:7")
    }

    #[component]
    fn IndexMessageHarness() -> impl IntoElement {
        init();
        store::seed_project_root(std::path::PathBuf::from(
            "/samples/file-structure-index-message-1113",
        ));
        store::seed_plugin_editor_arkts(
            "@Entry\n@Component\nstruct Index {\n  @State message: string = ''\n\n  build() {}\n}",
        );
        store::seed_outline_symbols(vec![
            outline_symbol("Index", "@Entry @Component struct", 3, 0),
            outline_symbol("message", "@State field", 4, 1),
            outline_symbol("build", "method", 6, 1),
        ]);
        store::set_editor_cursor_pos(1, 1);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(text(|| {
                format!("Selected {}", store::structure::popup_selected())
            }))
            .child(when(store::structure::popup_open, file_structure_modal))
    }

    #[test]
    fn popup_filter_shows_index_and_state_ancestor_chain() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<IndexMessageHarness>());
        config.viewport = Size::new(px(900.), px(620.));
        config.environment.os = Os::Linux;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Cursor 1:1")?;
        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("id:file-structure-row-1")?;
        app.wait_for("id:file-structure-row-2")?;

        app.type_text("id:file-structure-filter", "mes")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("id:file-structure-row-1")?;
        app.wait_for_gone("id:file-structure-row-2", TIMEOUT)?;
        assert!(app.screen().shows("Index"));
        assert!(app.screen().shows("@State"));
        app.wait_for("Selected 1")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 4:10")?;

        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-row-0")?;
        app.type_text("id:file-structure-filter", "mes")?;
        app.wait_for("Selected 1")?;
        app.clear("id:file-structure-filter")?;
        app.wait_for("id:file-structure-row-2")?;
        app.wait_for("Selected 0")
    }

    #[component]
    fn EntryAbilityAncestorHarness() -> impl IntoElement {
        init();
        store::seed_project_root(std::path::PathBuf::from(
            "/samples/file-structure-entry-ability-1113",
        ));
        store::seed_plugin_editor_arkts(
            "export default class EntryAbility extends UIAbility {\n  onCreate() {}\n\n  onWindowStageCreate() {}\n\n  onWindowStageDestroy() {}\n}",
        );
        store::seed_outline_symbols(vec![
            outline_symbol("EntryAbility", "class", 1, 0),
            outline_symbol("onCreate", "method", 2, 1),
            outline_symbol("onWindowStageCreate", "method", 4, 1),
            outline_symbol("onWindowStageDestroy", "method", 6, 1),
        ]);
        store::set_editor_cursor_pos(1, 1);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(text(|| {
                format!("Selected {}", store::structure::popup_selected())
            }))
            .child(when(store::structure::popup_open, file_structure_modal))
    }

    #[test]
    fn popup_filter_keeps_entry_ability_owner_for_matching_methods() -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<EntryAbilityAncestorHarness>());
        config.viewport = Size::new(px(900.), px(620.));
        config.environment.os = Os::Linux;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Cursor 1:1")?;
        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-row-0")?;

        app.type_text("id:file-structure-filter", "onw")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("id:file-structure-row-2")?;
        app.wait_for("id:file-structure-row-3")?;
        app.wait_for_gone("id:file-structure-row-1", TIMEOUT)?;
        assert!(app.screen().shows("EntryAbility"));
        app.wait_for("Selected 1")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 4:3")
    }

    #[component]
    fn DuplicateMethodHarness() -> impl IntoElement {
        init();
        store::seed_project_root(std::path::PathBuf::from(
            "/samples/file-structure-duplicate-method-1113",
        ));
        store::seed_plugin_editor_arkts(
            "class Alpha {\n  shared() {}\n}\n\nclass Beta {\n  shared() {}\n}",
        );
        store::seed_outline_symbols(vec![
            outline_symbol("Alpha", "class", 1, 0),
            outline_symbol("shared", "method", 2, 1),
            outline_symbol("Beta", "class", 5, 0),
            outline_symbol("shared", "method", 6, 1),
        ]);
        store::set_editor_cursor_pos(1, 1);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(text(|| {
                format!("Selected {}", store::structure::popup_selected())
            }))
            .child(when(store::structure::popup_open, file_structure_modal))
    }

    #[test]
    fn popup_enter_disambiguates_duplicate_method_owners_by_position() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DuplicateMethodHarness>());
        config.viewport = Size::new(px(900.), px(620.));
        config.environment.os = Os::Linux;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Cursor 1:1")?;
        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-row-0")?;

        app.type_text("id:file-structure-filter", "shared")?;
        app.wait_for("id:file-structure-row-0")?;
        app.wait_for("id:file-structure-row-1")?;
        app.wait_for("id:file-structure-row-2")?;
        app.wait_for("id:file-structure-row-3")?;
        app.wait_for("Selected 1")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 2:3")?;

        app.press_key("mod+f12")?;
        app.wait_for("id:file-structure-modal")?;
        app.wait_for("id:file-structure-row-0")?;
        app.type_text("id:file-structure-filter", "shared")?;
        app.wait_for("Selected 1")?;
        app.press_key("down")?;
        app.wait_for("Selected 2")?;
        app.press_key("down")?;
        app.wait_for("Selected 3")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:file-structure-modal", TIMEOUT)?;
        app.wait_for("Cursor 6:3")
    }
}
