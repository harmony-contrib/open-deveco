//! Each slot owns one mounted tool. The active tool in another slot must
//! never replace this tool's header, focus, or local controls.
use super::*;
use crate::store::dock::{self, Mode, Slot, Tool};
use nsh_core::desktop::WindowKind;

/// An open tool stays selected when another pane has keyboard focus.
pub(super) fn tool_focus() -> (ElementRef, Signal<bool>) {
    let panel = element_ref();
    let focused = signal(false);
    panel.on_focus_in(move || focused.set(true));
    panel.on_focus_out(move || focused.set(false));
    (panel, focused)
}

fn auxiliary_tools() -> View {
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().card)
        .child(
            view()
                .h(px(40.0))
                .flex_shrink_0()
                .bg(|| theme().sidebar)
                .px_3()
                .flex_row()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    tool_title(
                        || store::active_right_tab().icon(),
                        || store::active_right_tab().label(),
                    )
                    .flex_1(),
                )
                .child(icon_button(
                    Lucide::Minus,
                    tr("explorer.hide_right_panel"),
                    || false,
                    store::toggle_right_panel,
                )),
        )
        .child(
            when(
                || store::active_right_tab() == RightPanelTab::Obfuscation,
                crate::windows::signing::rules_panel,
            )
            .otherwise(|| {
                when(
                    || store::active_right_tab() == RightPanelTab::Documentation,
                    crate::modals::documentation::tool_panel,
                )
                .otherwise(|| {
                    when(
                        || store::active_right_tab() == RightPanelTab::ApiReference,
                        crate::panels::source::api,
                    )
                    .otherwise(|| {
                        scroll().flex_1().w_full().min_h(px(0.0)).child(
                            view()
                                .w_full()
                                .p_3()
                                .flex_col()
                                .child(when(
                                    || store::active_right_tab() == RightPanelTab::AppAnalyzer,
                                    crate::panels::quality::body,
                                ))
                                .child(when(
                                    || store::active_right_tab() == RightPanelTab::Hierarchy,
                                    crate::panels::source::hierarchy,
                                )),
                        )
                    })
                })
            }),
        )
}

fn panel(tool: Tool) -> AnyElement {
    use BottomTab as B;
    use RightPanelTab as R;
    // Called in a fresh reactive owner for each mounted panel.
    provide_context(tool);
    match tool {
        Tool::Left(_) => left_explorer_panel().into_element(),
        Tool::Bottom(t) => match t {
            B::BuildOutput => logs_panel().into_element(),
            B::Run => crate::panels::run_output::panel().into_element(),
            B::ApiChange => crate::panels::migration::panel().into_element(),
            B::MigrateAssistant => crate::panels::migration::migrate_panel().into_element(),
            B::Problems => problems_panel().into_element(),
            B::CodeLinter => crate::panels::problems::linter::panel().into_element(),
            B::CodeScanner => crate::panels::codescanner::panel().into_element(),
            B::ScreenMirroring => crate::windows::device::mirror_panel().into_element(),
            B::HiLog => hilog_panel().into_element(),
            B::PreviewerLog => previewer_log_panel().into_element(),
            B::Inspector => inspector_body().into_element(),
            B::UiGeneration => crate::panels::ui_generation::panel().into_element(),
            B::Profiler => profiler_panel().into_element(),
            B::SimulatorProfiler => crate::panels::simulator_profiler_panel().into_element(),
            B::Operation => crate::panels::cloud::analyzer().into_element(),
            B::Requestor => crate::panels::cloud::requestor().into_element(),
            B::Debug => debug_panel().into_element(),
            B::Find => crate::panels::search::pinned().into_element(),
            B::Todo => crate::panels::todo::todo_panel().into_element(),
            B::Tests => crate::panels::testing::panel().into_element(),
            B::Terminal => terminal_panel().into_element(),
            B::Git => crate::plugins::vcs::graph::panel().into_element(),
            B::References => references_panel().into_element(),
            B::Reports => store::report_panel().into_element(),
        },
        Tool::Ohpm => crate::windows::ohpm::panel().into_element(),
        Tool::Right(t) => match t {
            R::Previewer => previewer_body().into_element(),
            R::GraphicsProfiler => crate::panels::graphics_profiler_panel().into_element(),
            R::Simulator => crate::windows::device::simulator_panel().into_element(),
            R::DeviceFiles => crate::windows::device::files_panel().into_element(),
            R::Database => crate::panels::sandbox::panel().into_element(),
            R::Assistant => crate::panels::assistant::panel().into_element(),
            R::ApplicationAgent => crate::panels::application_agent::panel().into_element(),
            R::IncludeHierarchy => crate::panels::cpp::panel().into_element(),
            R::Notifications => crate::notices::timeline().into_element(),
            R::Hvigor => crate::panels::hvigor::panel().into_element(),
            R::QuickStart => quick_start::panel().into_element(),
            R::Kits => crate::panels::kit::panel().into_element(),
            R::Inspector => inspector_body().into_element(),
            R::Obfuscation | R::AppAnalyzer | R::Hierarchy | R::ApiReference | R::Documentation => {
                auxiliary_tools().into_element()
            }
        },
    }
}

fn slot_content(slot: Slot, focus: ElementRef) -> View {
    let current = computed(move || dock::at(slot));
    let terminal = Tool::Bottom(BottomTab::Terminal);
    focus.on_focus_in(move || {
        if let Some(tool) = dock::at(slot) {
            dock::set_active_tool(Some(tool));
        }
    });
    view()
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .test_id(&format!("dock.{slot:?}"))
        .element_ref(&focus)
        .bg(|| theme().card)
        .child(dynamic(move || match current.get() {
            Some(t) if t != terminal => untracked(|| panel(t)),
            _ => view().hidden().into_element(),
        }))
        // Keep Ghostty's session and scrollback mounted across tab switches.
        .child(when(
            move || terminal.slot() == slot && terminal.mode() == Mode::Dock,
            move || panel(terminal),
        ))
}

fn edge_drop_slot(first: Slot, event: &DragEvent) -> Slot {
    let (a, b) = dock::pair(first);
    let horizontal = first == Slot::BottomLeft;
    let first_half = if horizontal {
        event.position.x.0 < event.size.width.0 / 2.
    } else {
        event.position.y.0 < event.size.height.0 / 2.
    };
    if first_half { a } else { b }
}

fn edge(first: Slot, focus: [ElementRef; 6]) -> View {
    let (a, b) = dock::pair(first);
    let horizontal = first == Slot::BottomLeft;
    let group = if horizontal {
        h_resizable()
    } else {
        v_resizable()
    };
    let length = signal(0.);
    let drop_slot = signal(None::<Slot>);
    let both = move || dock::at(a).is_some() && dock::at(b).is_some();
    let min = move || px((length.get() * 0.4_f32).min(if horizontal { 180. } else { 100. }));
    view()
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .relative()
        .can_drop(|value: &DragValue| dock::dragged_tool(value).is_some())
        .on_drag_over(move |event: &DragEvent| drop_slot.set(Some(edge_drop_slot(first, event))))
        .on_drag_leave(move |_: &DragEvent| drop_slot.set(None))
        .on_drop(move |event: &DragEvent| {
            let slot = edge_drop_slot(first, event);
            drop_slot.set(None);
            if let Some(tool) = dock::dragged_tool(&event.value) {
                tool.move_to(slot);
            }
        })
        .on_layout(move |bounds: &Bounds<Points>| {
            length.set(if horizontal {
                bounds.size.width.0
            } else {
                bounds.size.height.0
            })
        })
        .child(
            group
                .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                .child(
                    resizable_panel()
                        .visible(move || dock::at(a).is_some())
                        .min_size(min)
                        .size(move || both().then(|| px(length.get() * dock::split(a))))
                        .on_resize(move |v: &Points| {
                            let span = length.get_untracked();
                            if span > 0. {
                                dock::set_split(a, v.0 / span);
                            }
                        })
                        .child(slot_content(a, focus[a as usize])),
                )
                .child(
                    resizable_panel()
                        .visible(move || dock::at(b).is_some())
                        .min_size(min)
                        .child(slot_content(b, focus[b as usize])),
                ),
        )
        .child(when(
            move || drop_slot.get().is_some(),
            move || {
                let slot = drop_slot.get().unwrap_or(a);
                let first_half = slot == a;
                let preview = view()
                    .test_id("dock.drop-preview")
                    .pointer_events(PointerEvents::None)
                    .absolute();
                let preview = match (horizontal, first_half) {
                    (true, true) => preview.top_0().bottom_0().left_0().w(relative(0.5)),
                    (true, false) => preview.top_0().bottom_0().right_0().w(relative(0.5)),
                    (false, true) => preview.left_0().right_0().top_0().h(relative(0.5)),
                    (false, false) => preview.left_0().right_0().bottom_0().h(relative(0.5)),
                };
                preview
                    .bg(|| theme().ring.opacity(0.16))
                    .border_1()
                    .border_color(|| theme().ring)
                    .child(
                        view()
                            .test_id(&format!("dock.drop-preview.{slot:?}"))
                            .size_full(),
                    )
            },
        ))
}

fn main_row(focus: [ElementRef; 6]) -> View {
    use Slot::{LeftTop, RightTop};
    let width = signal(900_f32);
    let single = move || width.get() < 500.;
    let preferred = move |slot| dock::preferred_width(slot, width.get());
    let limit = move |left: bool| {
        let w = width.get();
        // Fixed panels do not shrink to fit the editor. Leave one pixel
        // per divider and fit the right panel beside the project tree.
        if single() {
            return px(w);
        }
        let slot = if left { LeftTop } else { RightTop };
        let bounds = dock::side_bounds(
            slot,
            w,
            store::show_left_sidebar(),
            store::show_right_panel(),
            dock::preferred_width(LeftTop, w),
        );
        px(bounds.max)
    };
    let side_panel = move |slot: Slot, left: bool| {
        let id = if left {
            "workspace-left"
        } else {
            "workspace-right"
        };
        resizable_panel()
            .fixed(true)
            .visible(move || {
                if store::distraction_free_layout() {
                    return false;
                }
                if left {
                    store::show_left_sidebar()
                } else {
                    store::show_right_panel()
                }
            })
            .size(move || px(preferred(slot)))
            .min_size(move || {
                px(if single() {
                    width.get()
                } else if left {
                    dock::LEFT_MIN
                } else {
                    dock::RIGHT_MIN
                })
            })
            .max_size(move || Some(limit(left)))
            .on_resize(move |v: &Points| {
                if width.get_untracked() >= dock::WORKSPACE_COMPACT_WIDTH {
                    dock::resize(slot, v.0);
                }
            })
            .child(edge(slot, focus).test_id(id))
    };
    view()
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .on_layout(move |bounds: &Bounds<Points>| {
            let w = bounds.size.width.0;
            if w > 0. {
                width.set(w);
                dock::set_viewport_width(w);
                store::compact_workspace(w < dock::WORKSPACE_COMPACT_WIDTH);
            }
        })
        .child(
            h_resizable()
                .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                .child(side_panel(LeftTop, true))
                .child(
                    resizable_panel()
                        .visible(move || {
                            store::distraction_free_layout()
                                || !single()
                                || !(store::show_left_sidebar() || store::show_right_panel())
                        })
                        .min_size(move || px(width.get().min(dock::EDITOR_MIN)))
                        .child(editor_pane()),
                )
                .child(side_panel(RightTop, false)),
        )
}

fn detached(t: Tool, mode: Mode) -> nsh_core::element::desktop::Window {
    if t == Tool::Right(RightPanelTab::ApiReference) && mode == Mode::Window {
        return crate::panels::source::api_window(t);
    }
    if t == Tool::Ohpm {
        return crate::windows::ohpm::detached_window(mode);
    }
    let kind = if mode == Mode::Float {
        WindowKind::Panel
    } else {
        WindowKind::Normal
    };
    crate::windows::tool_window(
        t.key(),
        kind,
        (820., 560.),
        crate::i18n::tr_string(t.key()),
        move || t.visible() && t.mode() == mode,
        move |open| {
            if !open && t.mode() == mode && t.visible() {
                t.set_mode(Mode::Dock);
            }
        },
        move || {
            crate::windows::track_tool_focus(t.key());
            crate::controls::isolate_floating_menus();
            view()
                .relative()
                .size_full()
                .min_w(px(0.))
                .min_h(px(0.))
                .flex_col()
                .bg(|| theme().card)
                .child(
                    crate::controls::viewport::title_bar(34.)
                        .bg(|| theme().sidebar)
                        .border_b_1()
                        .border_color(|| theme().border)
                        .child(
                            view()
                                .w_full()
                                .h_full()
                                .px_2()
                                .flex_row()
                                .items_center()
                                .child(tool_title(t.icon(), tr(t.key())).flex_1())
                                .child(icon_button(
                                    Lucide::PanelBottom,
                                    tr("dock.dock"),
                                    || false,
                                    move || t.set_mode(Mode::Dock),
                                )),
                        ),
                )
                .child(view().flex_1().w_full().min_h(px(0.)).child(panel(t)))
                .child(when(
                    move || dock::close_confirm_for_detached(t),
                    crate::workspace::tool_close::dialog,
                ))
                .child(floating_context_menu_layer())
        },
    )
}

pub(super) fn work_area() -> impl IntoElement {
    let tracking: [_; 6] = std::array::from_fn(|_| tool_focus());
    let refs = tracking.map(|p| p.0);
    let focus = tracking.map(|p| p.1);
    let height = signal(px(660.));
    let stripe = move |left| {
        scroll().w(px(40.)).flex_shrink_0().h_full().child(
            view()
                .w_full()
                .min_h(move || height.get())
                .child(stripes::stripe(left, focus)),
        )
    };
    let bottom = Slot::BottomLeft;
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_row()
        .on_layout(move |b: &Bounds<Points>| {
            height.set(b.size.height);
            dock::set_viewport_height(b.size.height.0);
        })
        .child(when(
            || !store::distraction_free_layout(),
            move || stripe(true),
        ))
        .child(
            view().flex_1().h_full().min_w(px(0.)).child(
                v_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .visible(|| {
                                store::distraction_free_layout() || !store::bottom_panel_maximized()
                            })
                            .min_size(move || {
                                let h = height.get().0;
                                px(h - dock::bottom_bounds(h).max)
                            })
                            .child(main_row(refs)),
                    )
                    .child(
                        resizable_panel()
                            .fixed(|| !store::bottom_panel_maximized())
                            .visible(|| {
                                !store::distraction_free_layout() && store::show_bottom_panel()
                            })
                            .size(move || {
                                px(dock::size(bottom).unwrap_or_else(|| {
                                    dock::preferred_bottom_height(height.get().0)
                                }))
                            })
                            .on_resize(move |v: &Points| {
                                if !store::bottom_panel_maximized() {
                                    dock::resize(bottom, v.0);
                                }
                            })
                            .min_size(move || px(dock::bottom_bounds(height.get().0).min))
                            .child(edge(bottom, refs).test_id("workspace-dock")),
                    ),
            ),
        )
        .child(when(
            || !store::distraction_free_layout(),
            move || stripe(false),
        ))
        .children(dock::tools().map(|t| {
            let mode = computed(move || t.mode());
            dynamic(move || match mode.get() {
                Mode::Dock => view().hidden().into_element(),
                m => untracked(|| detached(t, m).into_element()),
            })
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::geometry::point;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        workspace_shell()
    }

    fn workspace() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        Headless::start(config).unwrap()
    }

    // Find the divider by the panel edge. A panel may also have its own
    // splitters, and their accessibility order varies with the active tool.
    fn drag_divider(app: &mut Headless, x: Points, delta: f32) -> Result<(), String> {
        let screen = app.screen();
        for index in 0..screen.count("role:adjustable")? {
            let selector = format!("role:adjustable >> nth={index}");
            let Some(handle) = screen.layout(&selector)? else {
                continue;
            };
            let b = handle.bounds;
            if b.size.width < px(20.) && (b.origin.x.0 + b.size.width.0 / 2. - x.0).abs() < 6. {
                return app.drag(&selector, point(px(delta), px(0.)), Default::default());
            }
        }
        Err(format!("Missing vertical divider at {x:?}"))
    }

    #[test]
    fn wide_previewer_keeps_its_width_after_switching_tools() -> Result<(), String> {
        let mut app = workspace();
        app.wait_for("id:stripe.more")?;
        app.set_viewport(Size::new(px(1920.), px(1000.)))?;
        app.press("预览器")?;
        app.wait_for("刷新预览")?;
        let bounds = |app: &Headless| {
            app.screen()
                .layout("id:dock.RightTop")
                .map(|v| v.unwrap().bounds)
        };
        let before = bounds(&app)?;
        drag_divider(&mut app, before.origin.x, -220.)?;
        let wide = bounds(&app)?.size.width;
        assert!(
            wide > px(560.) && wide > before.size.width,
            "before {before:?}, now {wide:?}"
        );
        app.press("id:stripe.tool.hvigor.title >> Hvigor")?;
        assert!(bounds(&app)?.size.width < wide);
        app.press("预览器")?;
        app.wait_for("刷新预览")?;
        assert_eq!(bounds(&app)?.size.width, wide);
        Ok(())
    }

    #[component]
    fn ActiveToolHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::store::seed_plugin_editor();
        view()
            .size_full()
            .flex_col()
            .child(workspace_shell())
            .child(
                text(move || match store::dock::active_tool() {
                    Some(tool) => format!("Active tool {}", tool.key()),
                    None => "Active tool none".to_owned(),
                })
                .test_id("active-tool-state"),
            )
    }

    #[test]
    fn active_tool_tracks_opened_and_closed_tools() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ActiveToolHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:stripe.more")?;
        app.wait_for("Active tool none")?;

        app.press("Previewer")?;
        app.wait_for("Active tool tabs.previewer")?;
        app.press("Terminal")?;
        app.wait_for("Active tool tabs.terminal")?;
        app.press("Previewer")?;
        app.wait_for("Active tool tabs.terminal")?;
        app.press("Terminal")?;
        app.wait_for("Active tool none")?;
        Ok(())
    }

    #[cfg(feature = "terminal")]
    #[component]
    fn GroupedTerminalHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        store::split_tab(0, store::SplitDirection::Right);
        let mut keys = open_deveco_core::KeymapSettings::default();
        keys.overrides
            .entry(keys.preset)
            .or_default()
            .insert("window.group_tabs".into(), "ctrl+alt+g".into());
        crate::workbench::apply_keymap(keys);
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    format!(
                        "grouped={} active={:?} tabs={} split={} editor={:?}",
                        store::dock::tabs_grouped(dock::Tool::Bottom(BottomTab::Terminal)),
                        store::terminal::active(),
                        store::terminal::tabs().len(),
                        store::split_mode().is_some(),
                        store::active_file_index(),
                    )
                })
                .test_id("terminal-group-state"),
            )
            .child(workspace_shell())
    }

    #[cfg(feature = "terminal")]
    #[test]
    fn grouped_terminal_tabs_keep_selection_switch_close_and_escape_focus() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<GroupedTerminalHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("grouped terminal workspace");
        app.wait_for("id:terminal-group-state")?;
        app.wait_for("grouped=false active=None tabs=0 split=true editor=Some(0)")?;
        app.wait_for("id:stripe.more")?;

        app.press("Terminal")?;
        app.wait_for("id:terminal-tab-1")?;
        app.press("id:terminal-new")?;
        app.wait_for("id:terminal-tab-2")?;
        app.wait_for("grouped=false active=Some(2) tabs=2 split=true editor=Some(0)")?;

        app.press_key("ctrl+alt+g")?;
        app.wait_for("id:terminal.tabs.group")?;
        app.wait_for_gone("id:terminal-tab-2", Duration::from_secs(1))?;
        app.wait_for("grouped=true active=Some(2) tabs=2 split=true editor=Some(0)")?;

        app.press("id:terminal.tabs.group")?;
        app.wait_for("id:terminal.tabs.group.item-1")?;
        app.wait_for("id:terminal.tabs.group.item-2")?;
        app.press_key("down")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:terminal.tabs.group.item-1", Duration::from_secs(1))?;
        app.wait_for("grouped=true active=Some(2) tabs=2 split=true editor=Some(0)")?;

        app.press_key("enter")?;
        app.wait_for("id:terminal.tabs.group.item-1")?;
        app.press_key("enter")?;
        app.wait_for("grouped=true active=Some(1) tabs=2 split=true editor=Some(0)")?;
        app.wait_for_gone("id:terminal.tabs.group.item-1", Duration::from_secs(1))?;

        app.press_key("enter")?;
        app.wait_for("id:terminal.tabs.group.item-2")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("grouped=true active=Some(2) tabs=2 split=true editor=Some(0)")?;

        app.press("id:terminal.tabs.group")?;
        app.wait_for("id:terminal.tabs.group.close-2")?;
        app.press("id:terminal.tabs.group.close-2")?;
        app.wait_for("grouped=true active=Some(1) tabs=1 split=true editor=Some(0)")?;
        app.wait_for_gone("id:terminal.tabs.group.close-2", Duration::from_secs(1))?;
        app.wait_for("id:terminal.tabs.group")?;
        Ok(())
    }

    #[cfg(feature = "terminal")]
    #[component]
    fn TabSelectHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        store::terminal::reset();
        store::terminal::new_session();
        store::terminal::new_session();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        let origin = element_ref();
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    format!(
                        "tabs={} active={:?} tool={} editor={:?} file={:?}",
                        store::terminal::tabs().len(),
                        store::terminal::active(),
                        store::dock::active_tool().map_or("none", |tool| tool.key()),
                        store::open_tabs(),
                        store::active_file_index(),
                    )
                })
                .test_id("tab-select-state"),
            )
            .child(workspace_shell())
            .child(
                crate::controls::text_field_with_ref(origin)
                    .test_id("tab-select-origin")
                    .auto_focus(true),
            )
            .child(
                crate::controls::button()
                    .test_id("tab-select-focus")
                    .on_press(move || origin.focus())
                    .child(text("Focus origin")),
            )
            .child(crate::plugins::plugin_window())
    }

    #[cfg(feature = "terminal")]
    #[test]
    fn active_tool_tab_shortcuts_wrap_keep_editor_and_restore_focus_after_palette_cancel()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TabSelectHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("tab select workspace");
        app.wait_for("tabs=2 active=Some(2) tool=none editor=[0, 1] file=Some(0)")?;
        app.press("Terminal")?;
        app.wait_for("id:terminal-tab-2")?;
        app.wait_for("tabs=2 active=Some(2) tool=tabs.terminal editor=[0, 1] file=Some(0)")?;

        app.press("id:tab-select-focus")?;
        app.press_key("a")?;
        assert_eq!(app.screen().input_text("id:tab-select-origin")?, Some("a"));

        app.press_key("cmd+shift+]")?;
        app.wait_for("tabs=2 active=Some(1) tool=tabs.terminal editor=[0, 1] file=Some(0)")?;
        app.press("id:tab-select-focus")?;
        app.press_key("b")?;
        assert_eq!(app.screen().input_text("id:tab-select-origin")?, Some("ab"));
        app.press_key("cmd+shift+]")?;
        app.wait_for("tabs=2 active=Some(2) tool=tabs.terminal editor=[0, 1] file=Some(0)")?;
        app.press("id:tab-select-focus")?;
        app.press_key("cmd+shift+[")?;
        app.wait_for("tabs=2 active=Some(1) tool=tabs.terminal editor=[0, 1] file=Some(0)")?;

        app.press("id:tab-select-focus")?;
        app.press_key("cmd+shift+p")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Select Next Tab")?;
        app.wait_for("id:workbench.result-0")?;
        app.wait_for("Select Next Tab")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        app.wait_for("tabs=2 active=Some(1) tool=tabs.terminal editor=[0, 1] file=Some(0)")?;
        app.press_key("c")?;
        assert_eq!(
            app.screen().input_text("id:tab-select-origin")?,
            Some("abc")
        );
        Ok(())
    }

    #[component]
    fn ResizeShortcutHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        let mut keys = open_deveco_core::KeymapSettings::default();
        keys.overrides
            .entry(keys.preset)
            .or_default()
            .insert("window.resize_left".into(), "ctrl+alt+9".into());
        crate::workbench::apply_keymap(keys);
        crate::workbench::bind(false);
        let origin = element_ref();
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    format!(
                        "tool={} resized={}",
                        store::dock::active_tool().map_or("none", |tool| tool.key()),
                        store::dock::size(store::dock::Slot::RightTop).is_some(),
                    )
                })
                .test_id("resize-key-state"),
            )
            .child(workspace_shell())
            .child(
                crate::controls::text_field_with_ref(origin)
                    .test_id("resize-origin")
                    .auto_focus(true),
            )
            .child(
                crate::controls::button()
                    .test_id("resize-focus")
                    .on_press(move || origin.focus())
                    .child(text("Focus origin")),
            )
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn active_tool_resize_shortcut_keeps_input_and_palette_cancel_restores_focus()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ResizeShortcutHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("resize shortcut workspace");
        app.wait_for("tool=none resized=false")?;
        app.wait_for("id:stripe.more")?;

        app.press("Previewer")?;
        app.wait_for("tool=tabs.previewer resized=false")?;
        app.press("id:resize-focus")?;
        app.press_key("a")?;
        assert_eq!(app.screen().input_text("id:resize-origin")?, Some("a"));

        app.press_key("ctrl+alt+9")?;
        app.wait_for("tool=tabs.previewer resized=true")?;
        app.press("id:resize-focus")?;
        app.press_key("b")?;
        assert_eq!(app.screen().input_text("id:resize-origin")?, Some("ab"));

        app.press_key("cmd+shift+p")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Stretch to Left")?;
        app.wait_for("id:workbench.result-0")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        app.wait_for("tool=tabs.previewer resized=true")?;
        app.press_key("c")?;
        assert_eq!(app.screen().input_text("id:resize-origin")?, Some("abc"));
        Ok(())
    }

    #[test]
    fn debug_and_hilog_can_be_opened_and_closed_independently() -> Result<(), String> {
        let mut app = workspace();
        app.wait_for("id:stripe.more")?;
        let debug = "id:stripe.tool.tabs.debug >> 调试";
        let hilog = "id:stripe.tool.tabs.hilog >> HiLog";
        app.press(debug)?;
        app.right_click(hilog)?;
        app.press("移动至")?;
        app.press("底部右侧")?;
        app.wait_for("id:hilog.query")?;
        app.wait_for("id:debugger.idle")?;
        let left = app.screen().layout("id:dock.BottomLeft")?.unwrap().bounds;
        let right = app.screen().layout("id:dock.BottomRight")?.unwrap().bounds;
        assert!(left.size.width.0 > 500. && right.size.width.0 > 500.);
        assert!(left.origin.x + left.size.width <= right.origin.x);
        let config = app.screen().layout("id:debugger.configure")?.unwrap();
        let help = app.screen().layout("id:debugger.guide")?.unwrap();
        assert!(!config.clipped && !help.clipped);
        assert!(config.bounds.bottom() <= help.bounds.top());
        app.press("id:debugger.guide")?;
        app.wait_for("id:debugger.steps")?;
        drag_divider(&mut app, right.origin.x, 65.)?;
        let adjusted = app
            .screen()
            .layout("id:dock.BottomLeft")?
            .unwrap()
            .bounds
            .size
            .width;
        assert!(adjusted > left.size.width);
        app.press(debug)?;
        app.wait_for_gone("id:debugger.idle", Duration::from_secs(1))?;
        assert!(
            app.screen()
                .layout("id:dock.BottomRight")?
                .unwrap()
                .bounds
                .size
                .width
                .0
                > 1050.
        );
        app.press(debug)?;
        assert!(
            (app.screen()
                .layout("id:dock.BottomLeft")?
                .unwrap()
                .bounds
                .size
                .width
                .0
                - adjusted.0)
                .abs()
                <= 1.
        );
        app.press(hilog)?;
        app.wait_for_gone("id:hilog.query", Duration::from_secs(1))?;
        app.wait_for("id:debugger.idle")
    }

    #[component]
    fn PreviewLogHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::store::seed_plugin_editor();
        store::preview::reset();
        store::preview::append(
            0,
            "ArkTS:ERROR File: entry/src/main/ets/pages/Index.ets:12:3",
        );
        store::preview::append(0, "at render (entry/src/main/ets/pages/Index.ets:18:5)");
        workspace_shell()
    }

    #[test]
    fn previewer_log_entry_keeps_output_across_preview_and_right_tool_switches()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PreviewLogHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1280.), px(820.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:stripe.more")?;
        app.wait_for("id:stripe.tool.panels.preview_logs")?;
        app.press_key("alt+8")?;
        app.wait_for("id:preview-log")?;
        app.wait_for("id:preview.log-text")?;
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.contains("Index.ets:12:3"))
        );
        assert!(app.screen().in_selectable_view("id:preview.log-text")?);
        app.press("Previewer")?;
        app.wait_for("id:preview.refresh")?;
        app.press("Hide Auxiliary Panel")?;
        app.wait_for_gone("id:preview.refresh", Duration::from_secs(1))?;
        app.press("id:stripe.tool.hvigor.title >> Hvigor")?;
        app.wait_for("id:preview-log")?;
        app.wait_for("id:preview.log-text")?;
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.contains("Index.ets:12:3"))
        );
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.contains("Index.ets:18:5"))
        );
        Ok(())
    }

    #[test]
    fn independent_previewer_returns_to_its_slot_on_dock_or_native_close() -> Result<(), String> {
        let mut app = workspace();
        app.wait_for("id:stripe.more")?;
        for (mode, close) in [("浮动", false), ("窗口", true)] {
            app.right_click("预览器")?;
            app.press("视图模式")?;
            app.press(mode)?;
            app.wait_for("刷新预览")?;
            assert!(app.window_ids()?.iter().any(|id| id == "tabs.previewer"));
            if close {
                app.press_window_close("tabs.previewer")?;
            } else {
                app.press("停靠")?;
            }
            app.wait_for("刷新预览")?;
            app.wait_for("id:dock.RightTop")?;
            assert_eq!(app.window_ids()?, ["main"]);
        }
        Ok(())
    }

    #[component]
    fn OhpmDockHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::open_ohpm_window();
        crate::store::seed_ohpm_window(false);
        let tool = store::dock::Tool::Ohpm;
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || format!("placement {:?} {:?}", tool.slot(), tool.mode()))
                    .test_id("ohpm-test-placement"),
            )
            .child(
                text(
                    move || match store::dock::at(store::dock::Slot::RightBottom) {
                        Some(tool) => format!("visible {}", tool.key()),
                        None => "visible none".to_owned(),
                    },
                )
                .test_id("ohpm-test-visible"),
            )
            .child(
                text(move || {
                    format!(
                        "scope {}",
                        crate::windows::ohpm::selected_scope_for_test().short_label()
                    )
                })
                .test_id("ohpm-test-scope"),
            )
            .child(workspace_shell())
    }

    #[test]
    fn ohpm_index_switches_modes_preserves_state_and_restores_position() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OhpmDockHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1920.), px(1000.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.tool-header")?;
        app.wait_for("id:ohpm.query")?;
        app.wait_for("25 · 2/3")?;
        app.wait_for("entry (2)")?;
        assert_eq!(app.screen().input_text("id:ohpm.query")?, Some("demo"));
        assert!(app.screen().selected("id:ohpm.module.0")?);
        assert!(app.screen().enabled("id:ohpm.search")?);
        app.press("id:ohpm.scope.devDependencies")?;
        app.wait_for("scope devDependencies")?;

        // Dock -> Window -> Dock preserves query, module, scope and page.
        app.press("id:ohpm.options")?;
        app.press("View Mode")?;
        app.press("Window")?;
        app.wait_for("id:ohpm.window-title")?;
        assert!(
            app.window_ids()?
                .iter()
                .any(|id| id.starts_with("tabs.ohpm")),
            "{:?}",
            app.window_ids()?
        );
        assert_eq!(app.screen().input_text("id:ohpm.query")?, Some("demo"));
        app.wait_for("25 · 2/3")?;
        app.wait_for("entry (2)")?;
        app.press("id:ohpm.dock")?;
        app.wait_for("id:ohpm.tool-header")?;
        app.wait_for("scope devDependencies")?;
        assert_eq!(app.screen().input_text("id:ohpm.query")?, Some("demo"));
        app.wait_for("25 · 2/3")?;
        app.wait_for("entry (2)")?;
        assert_eq!(app.window_ids()?, ["main"]);

        // Move to a chosen dock slot, hide, and reopen there.
        app.press("id:ohpm.options")?;
        app.press("Move to")?;
        app.press("Right Bottom")?;
        app.wait_for("placement RightBottom Dock")?;
        app.wait_for("visible tabs.ohpm")?;
        app.press("id:ohpm.hide")?;
        app.wait_for_gone("id:ohpm.tool-header", Duration::from_secs(1))?;
        app.wait_for("visible none")?;
        app.wait_for("placement RightBottom Dock")?;
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "tabs.ohpm")?;
        app.wait_for("id:stripe.open.tabs.ohpm")?;
        app.press("id:stripe.open.tabs.ohpm")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        app.wait_for("id:ohpm.tool-header")?;
        app.wait_for("visible tabs.ohpm")?;
        app.wait_for("scope devDependencies")?;
        assert_eq!(app.screen().input_text("id:ohpm.query")?, Some("demo"));
        app.wait_for("25 · 2/3")?;

        // Hide in standalone mode keeps Window mode; reopening restores the
        // standalone window and Dock returns to the same slot.
        app.press("id:ohpm.options")?;
        app.press("View Mode")?;
        app.press("Window")?;
        app.wait_for("id:ohpm.window-title")?;
        assert_eq!(app.screen().input_text("id:ohpm.query")?, Some("demo"));
        app.press("id:ohpm.hide")?;
        app.wait_for("placement RightBottom Window")?;
        app.wait_for("visible none")?;
        app.wait_for_gone("id:ohpm.window-title", Duration::from_secs(1))?;
        assert_eq!(app.window_ids()?, ["main"]);
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "tabs.ohpm")?;
        app.wait_for("id:stripe.open.tabs.ohpm")?;
        app.press("id:stripe.open.tabs.ohpm")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        app.wait_for("id:ohpm.window-title")?;
        app.wait_for("id:ohpm.query")?;
        assert_eq!(app.screen().input_text("id:ohpm.query")?, Some("demo"));
        app.press("id:ohpm.dock")?;
        app.wait_for("id:ohpm.tool-header")?;
        app.wait_for("placement RightBottom Dock")?;
        app.wait_for("visible tabs.ohpm")?;
        assert_eq!(app.window_ids()?, ["main"]);
        assert_eq!(app.screen().input_text("id:ohpm.query")?, Some("demo"));
        app.wait_for("25 · 2/3")?;

        // Closing the native detached window returns to the original slot.
        app.press("id:ohpm.options")?;
        app.press("View Mode")?;
        app.press("Window")?;
        app.wait_for("id:ohpm.window-title")?;
        let window = app
            .window_ids()?
            .into_iter()
            .find(|id| id.starts_with("tabs.ohpm"))
            .ok_or_else(|| "missing OHPM Index window".to_owned())?;
        app.press_window_close(&window)?;
        app.wait_for("id:ohpm.tool-header")?;
        app.wait_for("placement RightBottom Dock")?;
        app.wait_for("visible tabs.ohpm")?;
        assert_eq!(app.window_ids()?, ["main"]);
        assert_eq!(app.screen().input_text("id:ohpm.query")?, Some("demo"));
        app.wait_for("25 · 2/3")?;
        Ok(())
    }

    #[component]
    fn OhpmDetailHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::open_ohpm_window();
        crate::store::seed_ohpm_window(false);
        crate::store::ohpm_detail::seed(
            open_deveco_core::OhpmRegistryPackage {
                id: Some("1".into()),
                name: "demo".into(),
                description: "Selected package".into(),
                org: None,
                author_name: String::new(),
                latest_version: "1.0.0".into(),
                license: "MIT".into(),
                keywords: Vec::new(),
                likes: 0,
                popularity: 0,
            },
            crate::store::ohpm_detail::DetailTab::Basic,
            crate::store::ohpm_detail::RepositoryState::Ready(None),
        );
        let switched = signal(false);
        effect(move || {
            if !switched.get_untracked() && crate::store::ohpm_detail::visible() {
                switched.set(true);
                untracked(|| {
                    store::dock::Tool::Ohpm.set_mode(store::dock::Mode::Window);
                });
            }
        });
        view().size_full().flex_col().child(workspace_shell())
    }

    #[test]
    fn ohpm_selected_package_survives_a_mode_switch() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OhpmDetailHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1600.), px(940.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.window-title")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("Selected package")?;
        assert!(
            app.window_ids()?
                .iter()
                .any(|id| id.starts_with("tabs.ohpm"))
        );
        assert_eq!(app.screen().input_text("id:ohpm.query")?, Some("demo"));
        Ok(())
    }

    #[component]
    fn OhpmKeyboardHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::seed_ohpm_window(false);
        let mut keys = open_deveco_core::KeymapSettings::default();
        keys.overrides
            .entry(keys.preset)
            .or_default()
            .insert("menu.open_ohpm".into(), "ctrl+alt+7".into());
        crate::workbench::apply_keymap(keys);
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || format!("content {}", store::active_content()))
                    .test_id("ohpm-test-editor"),
            )
            .child(workspace_shell())
    }

    #[test]
    fn ohpm_index_opens_from_keyboard_and_escape_returns_focus() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OhpmKeyboardHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1400.), px(900.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("content abc")?;
        app.press_key("ctrl+alt+7")?;
        app.wait_for("id:ohpm.tool-header")?;
        app.wait_for("id:ohpm.query")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.tool-header", Duration::from_secs(1))?;
        app.wait_for_gone("id:ohpm.query", Duration::from_secs(1))?;
        app.press_key("x")?;
        app.wait_for("content xabc")?;
        Ok(())
    }
}
