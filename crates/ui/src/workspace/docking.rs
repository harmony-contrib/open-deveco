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
            crate::panels::on_header_double_click(
                view()
                    .h(move || px(crate::theme::display::dock_header_height()))
                    .flex_shrink_0()
                    .bg(|| theme().sidebar)
                    .px_3()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(move || theme().border),
            )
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

fn plugin_panel(tool: Tool, id: &str) -> AnyElement {
    let owned_id = id.to_owned();
    let docked_body = crate::plugins::dock_tools::render_docked_panel(id);
    if !tool.mode().is_docked() {
        return docked_body;
    }
    let header_id = owned_id.clone();
    view()
        .w_full()
        .h_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().card)
        .child(
            crate::panels::on_header_double_click(
                view()
                    .w_full()
                    .h(move || px(crate::theme::display::dock_header_height()))
                    .flex_shrink_0()
                    .bg(|| theme().sidebar)
                    .px_3()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_b_1()
                    .border_color(|| theme().border),
            )
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .child(crate::plugins::dock_tools::icon_element(
                        &owned_id,
                        14.,
                        || color(theme().muted_foreground),
                    ))
                    .child(
                        text(move || crate::plugins::dock_tools::title(&header_id))
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(crate::plugins::dock_tools::docked_header_badge(&owned_id)),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(crate::plugins::dock_tools::header_action_buttons(&owned_id))
                    .child(stripes::tool_options(tool, "ohpm_index.options"))
                    .child(crate::panels::maximize_button())
                    .child(icon_button(
                        Lucide::Minus,
                        tr("explorer.hide_tool"),
                        || false,
                        move || tool.toggle(),
                    )),
            ),
        )
        .child(view().flex_1().w_full().min_h(px(0.)).child(docked_body))
        .into_element()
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
            B::Services => crate::panels::services::panel().into_element(),
        },
        Tool::Ohpm => crate::windows::ohpm::panel().into_element(),
        Tool::Plugin(p) => plugin_panel(tool, p.id()),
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
    let host = nsh_core::element::desktop::current_window();
    effect(move || {
        let Some((target, seq)) = dock::focus_request() else {
            return;
        };
        if !target.mode().is_docked() || dock::at(slot) != Some(target) {
            return;
        }
        dock::clear_focus_request(seq);
        dock::set_active_tool(Some(target));
        host.focus();
        let has_inner_focus = matches!(
            target,
            Tool::Right(RightPanelTab::Notifications | RightPanelTab::ApiReference)
                | Tool::Left(LeftToolTab::Bookmarks | LeftToolTab::Search)
        ) || {
            #[cfg(feature = "terminal")]
            {
                target == Tool::Bottom(BottomTab::Terminal)
                    && !crate::companion::terminal_unavailable()
            }
            #[cfg(not(feature = "terminal"))]
            false
        };
        if !has_inner_focus {
            crate::projects::after_render(move || focus.focus());
        }
    });
    view()
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .test_id(&format!("dock.{slot:?}"))
        .element_ref(&focus)
        .focusable(move || current.get().is_some())
        .bg(|| theme().card)
        .child(dynamic(move || match current.get() {
            Some(t) if t != terminal => untracked(|| panel(t)),
            _ => view().hidden().into_element(),
        }))
        // Keep Ghostty's session and scrollback mounted across tab switches.
        .child(when(
            move || terminal.slot() == slot && terminal.mode().is_docked(),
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
                            if span > 0. && dock::maximized_edge().is_none() {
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
        let edge_kind = if left {
            dock::DockEdge::Left
        } else {
            dock::DockEdge::Right
        };
        let maximized =
            move || !store::distraction_free_layout() && dock::maximized_edge() == Some(edge_kind);
        resizable_panel()
            .fixed(move || !maximized())
            .visible(move || {
                if store::distraction_free_layout() {
                    return false;
                }
                if dock::maximized_edge().is_some_and(|e| e != edge_kind) {
                    return false;
                }
                if left {
                    store::show_left_sidebar()
                } else {
                    store::show_right_panel()
                }
            })
            .size(move || {
                px(if maximized() {
                    width.get()
                } else {
                    preferred(slot)
                })
            })
            .min_size(move || {
                px(if single() || maximized() {
                    width.get()
                } else if left {
                    dock::LEFT_MIN
                } else {
                    dock::RIGHT_MIN
                })
            })
            .max_size(move || (!maximized()).then(|| limit(left)))
            .on_resize(move |v: &Points| {
                if width.get_untracked() >= dock::WORKSPACE_COMPACT_WIDTH
                    && dock::maximized_edge().is_none()
                {
                    dock::resize(slot, v.0);
                }
            })
            .child(edge(slot, focus).test_id(id))
    };
    let any_maximized =
        move || !store::distraction_free_layout() && dock::maximized_edge().is_some();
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
                                || (!any_maximized()
                                    && (!single()
                                        || !(store::show_left_sidebar()
                                            || store::show_right_panel())))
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
    let kind = if matches!(mode, Mode::Float | Mode::Undock) {
        WindowKind::Panel
    } else {
        WindowKind::Normal
    };
    crate::windows::tool_window(
        t.key(),
        kind,
        (820., 560.),
        move || t.title_string(),
        move || t.visible() && t.mode() == mode,
        move |open| {
            if !open && t.mode() == mode && t.visible() {
                t.set_mode(Mode::Dock);
            }
        },
        move || {
            crate::controls::isolate_floating_menus();
            crate::windows::track_tool_focus(t.key());
            let header_title = if let Some(pid) = t.plugin_id() {
                let title_id = pid.to_owned();
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .child(crate::plugins::dock_tools::icon_element(pid, 14., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        text(move || crate::plugins::dock_tools::title(&title_id))
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(crate::plugins::dock_tools::docked_header_badge(pid))
                    .into_element()
            } else {
                tool_title(t.icon(), tr(t.key())).flex_1().into_element()
            };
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
                                .gap_1()
                                .on_press(move |event: &PressEvent| {
                                    if event.clicks == 2 {
                                        dock::toggle_maximize_tool(t);
                                    }
                                })
                                .focusable(false)
                                .child(header_title)
                                .when_some(t.plugin_id(), |row, pid| {
                                    row.child(crate::plugins::dock_tools::header_action_buttons(
                                        pid,
                                    ))
                                })
                                .child(
                                    icon_button(
                                        Lucide::PanelBottom,
                                        tr("dock.dock"),
                                        || false,
                                        move || t.set_mode(Mode::Dock),
                                    )
                                    .test_id(&format!("detached-dock-{}", t.key())),
                                ),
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
    dock::mount_dock_area();
    let tracking: [_; 6] = std::array::from_fn(|_| tool_focus());
    let refs = tracking.map(|p| p.0);
    let focus = tracking.map(|p| p.1);
    let height = signal(px(660.));
    let stripe = move |left| {
        view()
            .w(move || px(crate::theme::display::stripe_rail_width()))
            .h(move || height.get())
            .flex_shrink_0()
            .overflow_hidden()
            .child(stripes::stripe(left, focus))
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
        .child(when(store::tool_window_bars_visible, move || stripe(true)))
        .child(
            view().flex_1().h_full().min_w(px(0.)).child(
                v_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .visible(|| {
                                store::distraction_free_layout()
                                    || dock::maximized_edge() != Some(dock::DockEdge::Bottom)
                            })
                            .min_size(move || {
                                let h = height.get().0;
                                px(h - dock::bottom_bounds(h).max)
                            })
                            .child(main_row(refs)),
                    )
                    .child(
                        resizable_panel()
                            .fixed(|| dock::maximized_edge() != Some(dock::DockEdge::Bottom))
                            .visible(|| {
                                !store::distraction_free_layout()
                                    && store::show_bottom_panel()
                                    && dock::maximized_edge()
                                        .is_none_or(|e| e == dock::DockEdge::Bottom)
                            })
                            .size(move || {
                                px(dock::size(bottom).unwrap_or_else(|| {
                                    dock::preferred_bottom_height(height.get().0)
                                }))
                            })
                            .on_resize(move |v: &Points| {
                                if dock::maximized_edge().is_none() {
                                    dock::resize(bottom, v.0);
                                }
                            })
                            .min_size(move || px(dock::bottom_bounds(height.get().0).min))
                            .child(edge(bottom, refs).test_id("workspace-dock")),
                    ),
            ),
        )
        .child(when(store::tool_window_bars_visible, move || stripe(false)))
        .children(dock::builtin_tools().map(|t| {
            let mode = computed(move || t.mode());
            dynamic(move || match mode.get() {
                Mode::Dock | Mode::DockUnpinned => view().hidden().into_element(),
                m => untracked(|| detached(t, m).into_element()),
            })
        }))
        .child(each(
            dock::detached_plugin_tools,
            |(t, m)| (t.key(), *m as u8),
            |item, _| {
                let (t, m) = item.get_untracked();
                detached(t, m)
            },
        ))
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
        app.wait_for("id:stripe.tool.tabs.ohpm")?;
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "tabs.ohpm")?;
        app.wait_for("No matching tool windows")?;
        assert!(app.screen().layout("id:stripe.open.tabs.ohpm")?.is_none());
        app.press_key("escape")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        app.press("id:stripe.tool.tabs.ohpm >> OHPM Index")?;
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
        app.wait_for("id:stripe.tool.tabs.ohpm")?;
        app.press("id:stripe.tool.tabs.ohpm >> OHPM Index")?;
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

    #[component]
    fn EdgeMaximizeHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();

        let project = Tool::Left(LeftToolTab::Project);
        let bookmarks = Tool::Left(LeftToolTab::Bookmarks);
        let previewer = Tool::Right(RightPanelTab::Previewer);
        let assistant = Tool::Right(RightPanelTab::Assistant);
        let profiler = Tool::Bottom(BottomTab::Profiler);
        let build = Tool::Bottom(BottomTab::BuildOutput);

        project.move_to(Slot::LeftTop);
        bookmarks.move_to(Slot::LeftBottom);
        previewer.move_to(Slot::RightTop);
        assistant.move_to(Slot::RightBottom);
        profiler.move_to(Slot::BottomLeft);
        build.move_to(Slot::BottomRight);

        dock::resize(Slot::LeftTop, 288.);
        dock::resize(Slot::RightTop, 336.);
        dock::resize(Slot::BottomLeft, 212.);
        dock::set_split(Slot::LeftTop, 0.42);
        dock::set_split(Slot::RightTop, 0.36);
        dock::set_split(Slot::BottomLeft, 0.45);

        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(text(move || format!("edge={:?}", dock::maximized_edge())))
                    .child(text(move || {
                        format!("pslot={:?} pmode={:?}", profiler.slot(), profiler.mode())
                    }))
                    .child(text(move || {
                        format!(
                            "ls={:?} rs={:?} bs={:?} sp=({:.2},{:.2},{:.2})",
                            dock::size(Slot::LeftTop),
                            dock::size(Slot::RightTop),
                            dock::size(Slot::BottomLeft),
                            dock::split(Slot::LeftTop),
                            dock::split(Slot::RightTop),
                            dock::split(Slot::BottomLeft),
                        )
                    })),
            )
            .child(workspace_shell())
    }

    #[test]
    fn moved_tools_maximize_and_restore_each_edge_with_button_and_double_click()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<EdgeMaximizeHarness>());
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1280.), px(760.));
        let mut app = Headless::start(config).expect("edge maximize harness");

        app.wait_for("id:profiler-dock")?;
        app.wait_for("id:dock.LeftTop")?;
        app.wait_for("id:dock.RightTop")?;
        app.wait_for("id:dock.BottomLeft")?;

        let bottom_orig = app.screen().layout("id:dock.BottomLeft")?.unwrap().bounds;
        app.press("id:profiler-dock >> Maximize Tool Window")?;
        app.wait_for("edge=Some(Bottom)")?;
        assert!(
            app.screen()
                .layout("id:profiler-dock")?
                .unwrap()
                .bounds
                .size
                .height
                > px(620.)
        );
        assert!(app.screen().layout("id:dock.LeftTop")?.is_none());
        app.press("id:profiler-dock >> Restore Tool Window")?;
        app.wait_for("edge=None")?;
        assert_eq!(
            app.screen().layout("id:dock.BottomLeft")?.unwrap().bounds,
            bottom_orig
        );

        // Move Profiler to LeftTop and verify button + header double-click parity.
        app.right_click("id:stripe.tool.tabs.profiler >> Profiler")?;
        app.press("Move to")?;
        app.press("Left Top")?;
        app.wait_for("pslot=LeftTop pmode=Dock")?;
        app.wait_for("id:dock.LeftTop >> id:profiler-dock")?;
        let left_orig = app.screen().layout("id:dock.LeftTop")?.unwrap().bounds;
        assert!(
            (left_orig.size.width.0 - 288.).abs() <= 1.5,
            "{left_orig:?}"
        );

        app.press("id:profiler-dock >> Maximize Tool Window")?;
        app.wait_for("edge=Some(Left)")?;
        let left_max = app.screen().layout("id:dock.LeftTop")?.unwrap().bounds;
        assert!(left_max.size.width >= px(1180.), "{left_max:?}");
        assert!(left_max.size.height > left_orig.size.height, "{left_max:?}");
        assert!(app.screen().layout("id:dock.RightTop")?.is_none());
        assert!(app.screen().layout("id:dock.BottomLeft")?.is_none());

        app.press("id:profiler-dock >> Restore Tool Window")?;
        app.wait_for("edge=None")?;
        assert_eq!(
            app.screen().layout("id:dock.LeftTop")?.unwrap().bounds,
            left_orig
        );
        app.wait_for("ls=Some(288.0) rs=Some(336.0) bs=Some(212.0) sp=(0.42,0.36,0.45)")?;

        // Title-bar double-click in LeftTop behaves identically.
        app.press("id:profiler-dock >> id:tool-header")?;
        app.press("id:profiler-dock >> id:tool-header")?;
        app.wait_for("edge=Some(Left)")?;
        app.press("id:profiler-dock >> id:tool-header")?;
        app.press("id:profiler-dock >> id:tool-header")?;
        app.wait_for("edge=None")?;
        assert_eq!(
            app.screen().layout("id:dock.LeftTop")?.unwrap().bounds,
            left_orig
        );

        // Move Profiler to RightTop and verify button + header double-click parity.
        app.right_click("id:stripe.tool.tabs.profiler >> Profiler")?;
        app.press("Move to")?;
        app.press("Right Top")?;
        app.wait_for("pslot=RightTop pmode=Dock")?;
        app.wait_for("id:dock.RightTop >> id:profiler-dock")?;
        let right_orig = app.screen().layout("id:dock.RightTop")?.unwrap().bounds;
        assert!(
            (right_orig.size.width.0 - 336.).abs() <= 1.5,
            "{right_orig:?}"
        );

        app.press("id:profiler-dock >> Maximize Tool Window")?;
        app.wait_for("edge=Some(Right)")?;
        let right_max = app.screen().layout("id:dock.RightTop")?.unwrap().bounds;
        assert!(right_max.size.width >= px(1180.), "{right_max:?}");
        assert!(
            right_max.size.height > right_orig.size.height,
            "{right_max:?}"
        );
        assert!(app.screen().layout("id:dock.LeftTop")?.is_none());
        assert!(app.screen().layout("id:dock.BottomLeft")?.is_none());

        app.press("id:profiler-dock >> Restore Tool Window")?;
        app.wait_for("edge=None")?;
        assert_eq!(
            app.screen().layout("id:dock.RightTop")?.unwrap().bounds,
            right_orig
        );
        app.wait_for("ls=Some(288.0) rs=Some(336.0) bs=Some(212.0) sp=(0.42,0.36,0.45)")?;

        app.press("id:profiler-dock >> id:tool-header")?;
        app.press("id:profiler-dock >> id:tool-header")?;
        app.wait_for("edge=Some(Right)")?;
        app.press("id:profiler-dock >> id:tool-header")?;
        app.press("id:profiler-dock >> id:tool-header")?;
        app.wait_for("edge=None")?;
        assert_eq!(
            app.screen().layout("id:dock.RightTop")?.unwrap().bounds,
            right_orig
        );
        Ok(())
    }

    #[component]
    fn DetachedMaximizeHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();

        let profiler = Tool::Bottom(BottomTab::Profiler);
        let build = Tool::Bottom(BottomTab::BuildOutput);
        profiler.move_to(Slot::LeftTop);
        build.move_to(Slot::BottomLeft);

        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(text(move || format!("edge={:?}", dock::maximized_edge())))
                    .child(text(move || format!("pmode={:?}", profiler.mode())))
                    .child(text(move || format!("bmode={:?}", build.mode())))
                    .child(text(move || format!("pslot={:?}", profiler.slot()))),
            )
            .child(workspace_shell())
    }

    #[test]
    fn detached_float_and_window_tools_disable_maximize_and_ignore_double_click()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DetachedMaximizeHarness>());
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1280.), px(760.));
        let mut app = Headless::start(config).expect("detached maximize harness");

        app.wait_for("id:profiler-dock")?;
        app.wait_for("id:build-content")?;
        assert!(
            app.screen()
                .enabled("id:profiler-dock >> Maximize Tool Window")?
        );

        // Detach Profiler to Float mode: toolbar Maximize is disabled with localized reason,
        // double-click is ignored, and workspace remains unmaximized.
        app.right_click("id:stripe.tool.tabs.profiler >> Profiler")?;
        app.press("View Mode")?;
        app.press("Float")?;
        app.wait_for("pmode=Float")?;
        assert!(
            !app.screen()
                .enabled("id:profiler-dock >> Maximize Tool Window")?
        );
        assert_eq!(
            app.screen()
                .accessibility_description("id:profiler-dock >> Maximize Tool Window")?
                .as_deref(),
            Some("Dock the tool window to maximize it")
        );
        app.press("id:profiler-dock >> id:tool-header")?;
        app.press("id:profiler-dock >> id:tool-header")?;
        app.wait_for("edge=None")?;
        app.wait_for("pmode=Float")?;
        app.wait_for("bmode=Dock")?;
        app.wait_for("pslot=LeftTop")?;

        // Stripe context menu also shows the disabled reason while detached.
        app.right_click("id:stripe.tool.tabs.profiler >> Profiler")?;
        app.wait_for("Dock the tool window to maximize it")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "Dock the tool window to maximize it",
            Duration::from_secs(1),
        )?;

        // Switch Profiler to Window mode: still disabled with localized reason.
        app.right_click("id:stripe.tool.tabs.profiler >> Profiler")?;
        app.press("View Mode")?;
        app.press("Window")?;
        app.wait_for("pmode=Window")?;
        assert!(
            !app.screen()
                .enabled("id:profiler-dock >> Maximize Tool Window")?
        );
        assert_eq!(
            app.screen()
                .accessibility_description("id:profiler-dock >> Maximize Tool Window")?
                .as_deref(),
            Some("Dock the tool window to maximize it")
        );
        app.press("id:profiler-dock >> id:tool-header")?;
        app.press("id:profiler-dock >> id:tool-header")?;
        app.wait_for("edge=None")?;
        app.wait_for("pmode=Window")?;
        app.wait_for("bmode=Dock")?;
        app.wait_for("pslot=LeftTop")?;

        // Dock Profiler back into its preserved LeftTop slot -> Maximize works again.
        app.press("Dock")?;
        app.wait_for("pmode=Dock")?;
        app.wait_for("bmode=Dock")?;
        app.wait_for("pslot=LeftTop")?;
        assert!(
            app.screen()
                .enabled("id:profiler-dock >> Maximize Tool Window")?
        );
        assert_eq!(
            app.screen()
                .accessibility_description("id:profiler-dock >> Maximize Tool Window")?
                .as_deref(),
            Some("Maximize Tool Window")
        );
        app.press("id:profiler-dock >> Maximize Tool Window")?;
        app.wait_for("edge=Some(Left)")?;
        app.press("id:profiler-dock >> Restore Tool Window")?;
        app.wait_for("edge=None")?;

        // Detach BuildOutput to Float mode and verify its More menu explains why Maximize is disabled.
        app.right_click("id:stripe.tool.tabs.build >> Build")?;
        app.press("View Mode")?;
        app.press("Float")?;
        app.wait_for("bmode=Float")?;
        app.press("Build Options")?;
        app.wait_for("Maximize Tool Window")?;
        app.wait_for("Dock the tool window to maximize it")?;
        Ok(())
    }

    struct NoopTerminalService;

    impl open_deveco_core::TerminalService for NoopTerminalService {
        fn name(&self) -> &'static str {
            "noop-pty"
        }

        fn open_session(
            &self,
            _: &std::path::Path,
            _: Option<&std::path::Path>,
            _: u16,
            _: u16,
        ) -> open_deveco_core::CoreResult<u64> {
            Ok(1)
        }

        fn write_input(&self, _: u64, _: &[u8]) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn resize_session(&self, _: u64, _: u16, _: u16) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn drain_output(&self, _: u64) -> open_deveco_core::CoreResult<Option<Vec<u8>>> {
            Ok(None)
        }

        fn close_session(&self, _: u64) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
    }

    struct RestoreAppServices(open_deveco_core::AppServices);

    impl Drop for RestoreAppServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn BottomSplitRestoreHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();

        let build = Tool::Bottom(BottomTab::BuildOutput);
        let terminal = Tool::Bottom(BottomTab::Terminal);
        build.move_to(Slot::BottomLeft);
        terminal.move_to(Slot::BottomRight);
        dock::resize(Slot::BottomLeft, 212.);
        dock::set_split(Slot::BottomLeft, 0.45);

        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(text(move || format!("edge={:?}", dock::maximized_edge())))
                    .child(text(move || {
                        format!("split={:.2}", dock::split(Slot::BottomLeft))
                    })),
            )
            .child(workspace_shell())
    }

    #[test]
    fn side_by_side_bottom_panels_restore_editor_in_one_click_from_either_panel()
    -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreAppServices(original.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            terminal: std::sync::Arc::new(NoopTerminalService),
            ..original
        });

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<BottomSplitRestoreHarness>());
            config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
            config.environment.os = Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1280.), px(760.));
            let mut app = Headless::start(config).expect("bottom split restore harness");

            app.wait_for("id:workspace-editor")?;
            app.wait_for("id:build-content")?;
            app.wait_for("id:terminal-dock")?;
            app.wait_for("edge=None")?;
            app.wait_for("split=0.45")?;

            let left_orig = app.screen().layout("id:dock.BottomLeft")?.unwrap().bounds;
            let right_orig = app.screen().layout("id:dock.BottomRight")?.unwrap().bounds;

            // 1. Maximize Build -> open Terminal More menu -> click Restore once -> editor returns immediately.
            app.press("id:dock.BottomLeft >> label:Build Options")?;
            app.wait_for("Maximize Tool Window")?;
            app.press("Maximize Tool Window")?;
            app.wait_for("edge=Some(Bottom)")?;
            app.wait_for_gone("id:workspace-editor", Duration::from_secs(1))?;

            app.press("id:dock.BottomRight >> label:Terminal Options")?;
            app.wait_for("Restore Tool Window")?;
            app.press("Restore Tool Window")?;
            app.wait_for("edge=None")?;
            app.wait_for("id:workspace-editor")?;
            app.wait_for("split=0.45")?;
            assert_eq!(
                app.screen().layout("id:dock.BottomLeft")?.unwrap().bounds,
                left_orig
            );
            assert_eq!(
                app.screen().layout("id:dock.BottomRight")?.unwrap().bounds,
                right_orig
            );

            // 2. Reverse order: maximize Terminal -> open Build More menu -> click Restore once.
            app.press("id:dock.BottomRight >> label:Terminal Options")?;
            app.wait_for("Maximize Tool Window")?;
            app.press("Maximize Tool Window")?;
            app.wait_for("edge=Some(Bottom)")?;
            app.wait_for_gone("id:workspace-editor", Duration::from_secs(1))?;

            app.press("id:dock.BottomLeft >> label:Build Options")?;
            app.wait_for("Restore Tool Window")?;
            app.press("Restore Tool Window")?;
            app.wait_for("edge=None")?;
            app.wait_for("id:workspace-editor")?;
            app.wait_for("split=0.45")?;
            assert_eq!(
                app.screen().layout("id:dock.BottomLeft")?.unwrap().bounds,
                left_orig
            );
            assert_eq!(
                app.screen().layout("id:dock.BottomRight")?.unwrap().bounds,
                right_orig
            );

            // 3. Title-bar double-click maximize in Build restores editor cleanly from Terminal titlebar.
            app.press("id:dock.BottomLeft >> text:Build >> nth=0")?;
            app.press("id:dock.BottomLeft >> text:Build >> nth=0")?;
            app.wait_for("edge=Some(Bottom)")?;
            app.wait_for_gone("id:workspace-editor", Duration::from_secs(1))?;

            app.press("id:dock.BottomRight >> text:Terminal >> nth=0")?;
            app.press("id:dock.BottomRight >> text:Terminal >> nth=0")?;
            app.wait_for("edge=None")?;
            app.wait_for("id:workspace-editor")?;
            app.wait_for("split=0.45")?;
            assert_eq!(
                app.screen().layout("id:dock.BottomLeft")?.unwrap().bounds,
                left_orig
            );
            assert_eq!(
                app.screen().layout("id:dock.BottomRight")?.unwrap().bounds,
                right_orig
            );
        }
        Ok(())
    }

    fn bookmarks_dock_shell(mode: open_deveco_core::ThemeMode) -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::theme::preview(
            open_deveco_core::ThemeSettings {
                mode,
                ..Default::default()
            },
            None,
        );
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_project_root(std::path::PathBuf::from("/samples/deveco-bookmarks-341"));
        store::seed_plugin_editor_arkts("line 1\nline 2\nline 3\nline 4\nline 5\nline 6");
        store::set_editor_cursor_pos(1, 1);
        store::select_left_stripe_tab(store::LeftToolTab::Git);
        view()
            .size_full()
            .flex_col()
            .child(workspace_shell())
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(text(|| {
                        format!(
                            "commit={} bookmarks={}",
                            store::LeftToolTab::Git.visible(),
                            store::LeftToolTab::Bookmarks.visible(),
                        )
                    }))
                    .child(text(|| {
                        format!(
                            "bk={:?}",
                            store::dock::at(Slot::LeftBottom).map(|t| t.key())
                        )
                    }))
                    .child(text(|| {
                        let (line, col) = store::editor_cursor_pos();
                        format!("file={:?} cur={line}:{col}", store::active_file_index())
                    }))
                    .child(text(|| {
                        format!(
                            "buf={}",
                            store::active_content().lines().next().unwrap_or_default()
                        )
                    }))
                    .child(
                        crate::controls::secondary_button("Add Target Bookmark", || {
                            store::select_file(0);
                            store::set_editor_cursor_pos(4, 3);
                            store::navigation::toggle_bookmark_with_mnemonic('1', "Target line");
                        })
                        .test_id("bookmarks-dock.add-target"),
                    )
                    .child(
                        crate::controls::secondary_button("Switch To Second File", || {
                            store::select_file(1);
                            store::set_editor_cursor_pos(1, 1);
                        })
                        .test_id("bookmarks-dock.switch-other"),
                    ),
            )
    }

    #[component]
    fn BookmarksDockLight() -> impl IntoElement {
        bookmarks_dock_shell(open_deveco_core::ThemeMode::Light)
    }

    #[component]
    fn BookmarksDockDark() -> impl IntoElement {
        bookmarks_dock_shell(open_deveco_core::ThemeMode::Dark)
    }

    fn run_bookmarks_dock_flow<C>() -> Result<(), String>
    where
        C: nsh_core::element::Component,
        C::Props: Default,
    {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<C>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1240.), px(800.));
        let mut app = Headless::start(config).expect("bookmarks dock workspace");
        let timeout = Duration::from_secs(2);

        app.wait_for("commit=true bookmarks=false")?;
        app.wait_for("id:dock.LeftTop")?;
        assert!(app.screen().layout("id:dock.LeftBottom")?.is_none());

        // More Tool Windows: Bookmarks leads group 0 and Escape cancels without opening it.
        app.press("id:stripe.more")?;
        app.wait_for("id:stripe.open.tabs.bookmarks")?;
        let bookmarks_y = app
            .screen()
            .layout("id:stripe.open.tabs.bookmarks")?
            .unwrap()
            .bounds
            .origin
            .y;
        let resource_y = app
            .screen()
            .layout("id:stripe.open.tabs.resource")?
            .unwrap()
            .bounds
            .origin
            .y;
        assert!(bookmarks_y < resource_y);
        app.press_key("escape")?;
        app.wait_for_gone("id:stripe.search", timeout)?;
        assert_eq!(app.screen().count("id:bookmarks.panel")?, 0);

        // Keyboard entry mod+2 (cmd+2 on macOS) opens Bookmarks in Slot::LeftBottom
        // alongside Commit in Slot::LeftTop, with project-named empty default node selected.
        app.press_key("cmd+2")?;
        app.wait_for("id:dock.LeftBottom >> id:bookmarks.panel")?;
        app.wait_for("id:dock.LeftTop")?;
        app.wait_for("commit=true bookmarks=true")?;
        let top_bounds = app.screen().layout("id:dock.LeftTop")?.unwrap().bounds;
        let bottom_bounds = app.screen().layout("id:dock.LeftBottom")?.unwrap().bounds;
        assert!(top_bounds.size.height > px(80.), "{top_bounds:?}");
        assert!(bottom_bounds.size.height > px(80.), "{bottom_bounds:?}");
        assert!(
            bottom_bounds.origin.y > top_bounds.origin.y,
            "LeftBottom should stack below LeftTop: top={top_bounds:?}, bottom={bottom_bounds:?}"
        );
        app.wait_for("bk=Some(\"tabs.bookmarks\")")?;
        app.wait_for("id:bookmarks.list-0 >> open-deveco")?;
        app.wait_for("id:bookmarks.empty")?;
        assert!(app.screen().selected("id:bookmarks.list-0")?);

        // Escape inside empty Bookmarks tree keeps panel docked and returns focus to editor.
        app.press_key("escape")?;
        app.wait_for("id:bookmarks.panel")?;
        app.press_key("x")?;
        app.wait_for("buf=xline 1")?;

        // Hiding Bookmarks via mod+2 leaves resident bottom-left stripe icon intact.
        app.press_key("cmd+2")?;
        app.wait_for_gone("id:bookmarks.panel", timeout)?;
        app.wait_for("commit=true bookmarks=false")?;
        app.wait_for("id:stripe.tool.tabs.bookmarks")?;

        // Add bookmark at line 4 col 3, switch away to second file, reopen via stripe icon,
        // select item-0, jump, hide, reopen via cmd+2 -> restores item-0 selection & jumps.
        app.press("id:bookmarks-dock.add-target")?;
        app.press("id:bookmarks-dock.switch-other")?;
        app.wait_for("file=Some(1) cur=1:1")?;

        app.press("id:stripe.tool.tabs.bookmarks >> Bookmarks")?;
        app.wait_for("id:dock.LeftBottom >> id:bookmarks.panel")?;
        app.wait_for("id:bookmarks.item-0")?;
        app.press("id:bookmarks.item-0")?;
        app.wait_for("file=Some(0) cur=4:3")?;
        assert!(app.screen().selected("id:bookmarks.item-0")?);

        app.press("id:bookmarks-dock.switch-other")?;
        app.wait_for("file=Some(1) cur=1:1")?;
        app.press_key("cmd+2")?;
        app.wait_for_gone("id:bookmarks.panel", timeout)?;
        app.wait_for("id:stripe.tool.tabs.bookmarks")?;

        app.press_key("cmd+2")?;
        app.wait_for("id:dock.LeftBottom >> id:bookmarks.panel")?;
        app.wait_for("commit=true bookmarks=true")?;
        assert!(app.screen().selected("id:bookmarks.item-0")?);
        app.press_key("enter")?;
        app.wait_for("file=Some(0) cur=4:3")?;
        Ok(())
    }

    #[test]
    fn bookmarks_tool_window_opens_bottom_left_coexists_with_commit_and_restores_selection_across_themes()
    -> Result<(), String> {
        run_bookmarks_dock_flow::<BookmarksDockLight>()?;
        run_bookmarks_dock_flow::<BookmarksDockDark>()
    }

    mod plugin_workspace_e2e {
        use super::*;
        use open_deveco_core::plugin::{
            Catalog, Command, Extension, PluginInfo, PluginService, Request, Response,
            ui::{
                AnnotationLocation, BadgeTone, EditorBannerAction, EditorBannerItem, PanelV2,
                RichAnnotation, StatusBarAlignment, StatusBarTone, StatusBarWidgetOutput,
                ToolWindowBadge, ToolWindowUpdate, UnderlineStyle, VirtualTextPlacement,
                WidgetNode,
            },
        };
        use std::sync::{Arc, Mutex};

        struct E2ePluginService {
            catalog: Mutex<Catalog>,
            events: Mutex<Vec<String>>,
        }

        impl E2ePluginService {
            fn new(catalog: Catalog) -> Self {
                Self {
                    catalog: Mutex::new(catalog),
                    events: Mutex::new(Vec::new()),
                }
            }
        }

        impl PluginService for E2ePluginService {
            fn catalog(&self) -> Arc<Catalog> {
                Arc::new(self.catalog.lock().unwrap().clone())
            }

            fn invoke(&self, req: Request) -> Result<Response, String> {
                if req.kind == "extension" && req.command == "demo.overlay" {
                    let gutter = RichAnnotation {
                        kind: "gutter".into(),
                        line: 0,
                        column: 0,
                        title: "CPU Flame".into(),
                        color: "#ff5500".into(),
                        svg: Some(
                            r#"<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="5"/></svg>"#
                                .into(),
                        ),
                        tooltip_markdown: Some("**Self time**: `42ms`".into()),
                        popover: Some(
                            serde_json::to_value(PanelV2::new(
                                "Flame Details",
                                WidgetNode::Column {
                                    id: "col".into(),
                                    children: vec![WidgetNode::Text {
                                        id: "body".into(),
                                        text: "Hot Path Breakdown".into(),
                                    }],
                                },
                            ))
                            .unwrap(),
                        ),
                        navigate: Some(AnnotationLocation {
                            path: Some("Index.ets".into()),
                            line: 0,
                            column: 6,
                        }),
                        ..Default::default()
                    };
                    let span = RichAnnotation {
                        kind: "decoration".into(),
                        line: 0,
                        column: 6,
                        end_line: Some(0),
                        end_column: Some(11),
                        color: "#2288ff".into(),
                        background_color: Some("#2288ff20".into()),
                        underline: Some(UnderlineStyle::Wavy),
                        italic: true,
                        bold: true,
                        virtual_text: Some("// 42ms".into()),
                        virtual_text_placement: Some(VirtualTextPlacement::Eol),
                        ..Default::default()
                    };
                    return Ok(Response {
                        data: serde_json::json!({ "annotations": [gutter, span] }),
                        ..Default::default()
                    });
                }
                Ok(Response::default())
            }

            fn invoke_background(&self, req: Request) -> Result<Response, String> {
                if req.kind == "extension" && req.command == "demo.banner" {
                    return Ok(Response {
                        data: serde_json::json!({
                            "banners": [EditorBannerItem {
                                id: "perf-warn".into(),
                                message: "Hotspots detected in active buffer".into(),
                                severity: open_deveco_core::plugin::ui::BannerSeverity::Warning,
                                dismissible: true,
                                persistent_dismiss: false,
                                actions: vec![EditorBannerAction {
                                    label: "Fix Hotspots".into(),
                                    command: "demo.sync".into(),
                                    primary: true,
                                    ..Default::default()
                                }],
                            }]
                        }),
                        ..Default::default()
                    });
                }
                if req.kind == "command" && req.command == "demo.sync" {
                    self.events.lock().unwrap().push("demo.sync".into());
                    let state = StatusBarWidgetOutput {
                        text: "Synced".into(),
                        icon: Some("check".into()),
                        spinning: false,
                        tone: StatusBarTone::Success,
                        tooltip_markdown: Some("**Sync complete**".into()),
                        visible: Some(true),
                        ..Default::default()
                    };
                    return Ok(Response {
                        data: serde_json::json!({
                            "tool_window": ToolWindowUpdate {
                                title: Some("Demo Explorer".into()),
                                badge: Some(ToolWindowBadge {
                                    count: Some(150),
                                    tone: BadgeTone::Error,
                                    ..Default::default()
                                }),
                                ..Default::default()
                            },
                            "status_bar_widget": {
                                "id": "demo.left_pill",
                                "state": state
                            }
                        }),
                        ..Default::default()
                    });
                }
                Ok(Response::default())
            }
        }

        fn e2e_catalog() -> Catalog {
            Catalog {
                generation: 1,
                workspace_active: true,
                plugins: vec![PluginInfo {
                    id: "demo".into(),
                    name: "Demo".into(),
                    enabled: true,
                    authorized: true,
                    global_authorized: true,
                    permissions: vec!["editor.read-document".into()],
                    ..Default::default()
                }],
                commands: vec![Command {
                    id: "demo.sync".into(),
                    plugin_id: "demo".into(),
                    title: "Sync".into(),
                    ..Default::default()
                }],
                extensions: vec![
                    Extension {
                        id: "demo.explorer".into(),
                        plugin_id: "demo".into(),
                        point: "ui.toolWindow".into(),
                        version: 1,
                        executable: false,
                        config: serde_json::json!({
                            "title": "Demo Explorer",
                            "icon": "activity",
                            "svg": "<svg viewBox=\"0 0 16 16\"><rect x=\"2\" y=\"2\" width=\"12\" height=\"12\"/></svg>",
                            "anchor": "left",
                            "dockable": true,
                            "badge": { "count": 4, "tone": "info" },
                            "header_actions": [{
                                "id": "sync",
                                "title": "Sync Explorer",
                                "icon": "refresh-cw",
                                "command": "demo.sync"
                            }],
                            "tabs": [
                                {
                                    "id": "overview",
                                    "title": "Overview",
                                    "text": "Explorer Overview Body"
                                },
                                {
                                    "id": "settings",
                                    "title": "Settings",
                                    "text": "Explorer Settings Tab"
                                }
                            ]
                        }),
                    },
                    Extension {
                        id: "demo.metrics".into(),
                        plugin_id: "demo".into(),
                        point: "ui.toolWindow".into(),
                        version: 1,
                        executable: false,
                        config: serde_json::json!({
                            "title": "Demo Metrics",
                            "icon": "gauge",
                            "anchor": "bottom",
                            "dockable": true,
                            "text": "Metrics Panel Body"
                        }),
                    },
                    Extension {
                        id: "demo.left_pill".into(),
                        plugin_id: "demo".into(),
                        point: "ui.statusBarWidget".into(),
                        version: 1,
                        executable: false,
                        config: serde_json::json!({
                            "title": "Unsynced",
                            "icon": "refresh-cw",
                            "alignment": StatusBarAlignment::Left,
                            "command": "demo.sync",
                            "spinning": true,
                            "tone": StatusBarTone::Warning
                        }),
                    },
                    Extension {
                        id: "demo.live_sync".into(),
                        plugin_id: "demo".into(),
                        point: "ui.statusBarWidget".into(),
                        version: 1,
                        executable: false,
                        config: serde_json::json!({
                            "title": "Health",
                            "icon": "activity",
                            "alignment": StatusBarAlignment::Right,
                            "tone": StatusBarTone::Info,
                            "tooltip": "Cluster telemetry",
                            "popover": {
                                "panel_v2": PanelV2::new(
                                    "Telemetry",
                                    WidgetNode::Column {
                                        id: "c".into(),
                                        children: vec![WidgetNode::Text {
                                            id: "t".into(),
                                            text: "Workspace Sync Details".into(),
                                        }],
                                    },
                                )
                            }
                        }),
                    },
                    Extension {
                        id: "demo.banner".into(),
                        plugin_id: "demo".into(),
                        point: "ui.editorBanner".into(),
                        version: 1,
                        executable: true,
                        config: serde_json::json!({ "extensions": ["ets"] }),
                    },
                    Extension {
                        id: "demo.overlay".into(),
                        plugin_id: "demo".into(),
                        point: "ui.editorAnnotations".into(),
                        version: 1,
                        executable: true,
                        config: serde_json::json!({ "extensions": ["ets"] }),
                    },
                ],
                ..Default::default()
            }
        }

        static E2E_SVC: Mutex<Option<Arc<E2ePluginService>>> = Mutex::new(None);

        fn e2e_workspace(mode: open_deveco_core::ThemeMode) -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::theme::preview(
                open_deveco_core::ThemeSettings {
                    mode,
                    ..Default::default()
                },
                None,
            );
            crate::i18n::init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            let svc = E2E_SVC.lock().unwrap().as_ref().unwrap().clone();
            crate::plugins::set_test_service(svc.clone());
            store::seed_project_root(std::path::PathBuf::from("/samples/e2e-458"));
            store::banners::seed_editor_document(
                "/samples/e2e-458/Index.ets",
                "const value = 42;\nexport default value;\n",
            );
            store::split_tab(0, store::SplitDirection::Right);
            store::focus_group(store::GroupId::PRIMARY);
            view()
                .size_full()
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .child(crate::controls::secondary_button("Float Explorer", || {
                            Tool::Plugin(dock::PluginToolId::intern("demo.explorer"))
                                .set_mode(Mode::Float);
                        }))
                        .child(crate::controls::secondary_button(
                            "Revoke Plugins",
                            move || {
                                {
                                    let mut cat = svc.catalog.lock().unwrap();
                                    cat.generation += 1;
                                    cat.extensions.clear();
                                    cat.plugins[0].enabled = false;
                                }
                                crate::plugins::refresh_catalog();
                            },
                        )),
                )
                .child(view().flex_1().min_h(px(0.)).child(workspace_shell()))
        }

        #[component]
        fn E2eLight() -> impl IntoElement {
            e2e_workspace(open_deveco_core::ThemeMode::Light)
        }

        #[component]
        fn E2eDark() -> impl IntoElement {
            e2e_workspace(open_deveco_core::ThemeMode::Dark)
        }

        fn run_e2e_flow<C>(scheme: nsh_core::platform::ColorScheme) -> Result<(), String>
        where
            C: nsh_core::element::Component,
            C::Props: Default,
        {
            let svc = Arc::new(E2ePluginService::new(e2e_catalog()));
            *E2E_SVC.lock().unwrap() = Some(svc.clone());
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<C>());
            config.environment.os = Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1360.), px(820.));
            let mut app = Headless::start(config).unwrap();
            let timeout = Duration::from_secs(2);

            // 1. Left & bottom plugin tool window stripes appear automatically with badge "4"
            app.wait_for("id:stripe.tool.plugin:demo.explorer")?;
            app.wait_for("id:stripe.tool.plugin:demo.metrics")?;
            app.wait_for("id:stripe.badge.plugin:demo.explorer >> 4")?;

            // 2. Click left stripe icon -> mounts Demo Explorer docked inside id:dock.LeftTop
            app.press("id:stripe.tool.plugin:demo.explorer >> label:Demo Explorer")?;
            app.wait_for("id:dock.LeftTop >> id:plugin-docked-tool-demo.explorer")?;
            app.wait_for("Explorer Overview Body")?;

            // Switch docked tabs and trigger header action -> updates badge to "99+" & left status widget
            app.press("id:plugin-docked-tab-demo.explorer-settings")?;
            app.wait_for("Explorer Settings Tab")?;
            app.press("id:plugin-tw-action-demo.explorer-sync")?;
            app.wait_for("id:stripe.badge.plugin:demo.explorer >> 99+")?;
            app.wait_for("id:plugin-status-widgets-left >> Synced")?;

            // 3. Switch Demo Explorer to Mode::Float -> detached window opens; clicking Dock docks it back
            let windows_before = app.window_ids()?;
            app.press("Float Explorer")?;
            app.wait_for("id:detached-dock-plugin:demo.explorer")?;
            let windows_after = app.window_ids()?;
            assert!(windows_after.len() > windows_before.len());
            app.wait_for("Explorer Settings Tab")?;
            // Click real detached window Dock button -> restores back to Slot::LeftTop
            app.press("id:detached-dock-plugin:demo.explorer")?;
            app.wait_for("id:dock.LeftTop >> id:plugin-docked-tool-demo.explorer")?;

            // 4. Right status bar widget renders in workspace status bar and opens PanelV2 popover
            app.wait_for(
                "id:plugin-status-widgets-right >> id:plugin-status-widget-demo.live_sync",
            )?;
            app.press("id:plugin-status-widget-demo.live_sync")?;
            app.wait_for("Workspace Sync Details")?;
            app.press_key("escape")?;
            app.wait_for_gone("Workspace Sync Details", timeout)?;

            // 5. Split panes simultaneously display plugin editor banners & interactive SVG gutter markers
            app.wait_for("id:editor-banners >> id:editor-banner.plugin")?;
            app.wait_for("id:editor-banners.split >> id:editor-banner.plugin")?;
            app.wait_for("id:editor-gutter >> id:gutter-plugin-1")?;
            app.wait_for("id:editor-gutter.split >> id:gutter-plugin-1")?;
            app.hover("id:editor-gutter >> id:gutter-plugin-1")?;
            app.wait_for("Self time: 42ms")?;
            app.press("id:editor-gutter >> id:gutter-plugin-1")?;
            app.wait_for("Hot Path Breakdown")?;
            app.press_key("escape")?;
            app.wait_for_gone("Hot Path Breakdown", timeout)?;

            // 6. Disabling plugin retires stripe icons, docked panel, status widgets, banners, and gutter icons
            app.press("Revoke Plugins")?;
            app.wait_for_gone("id:stripe.tool.plugin:demo.explorer", timeout)?;
            app.wait_for_gone("id:plugin-docked-tool-demo.explorer", timeout)?;
            app.wait_for_gone("id:plugin-status-widget-demo.live_sync", timeout)?;
            app.wait_for_gone("id:editor-banner.plugin", timeout)?;
            app.wait_for_gone("id:editor-gutter >> id:gutter-plugin-1", timeout)?;
            app.wait_for_gone("id:editor-gutter.split >> id:gutter-plugin-1", timeout)?;
            Ok(())
        }

        #[test]
        fn plugin_ui_extensions_work_end_to_end_across_workspace_shell_and_themes()
        -> Result<(), String> {
            run_e2e_flow::<E2eLight>(nsh_core::platform::ColorScheme::Light)?;
            run_e2e_flow::<E2eDark>(nsh_core::platform::ColorScheme::Dark)
        }
    }

    #[component]
    fn HideActiveToolHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        crate::store::seed_plugin_editor();
        store::set_ui_language(LanguageOption::En);

        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    format!(
                        "active={} proj={} bm={} preview={} content={}",
                        dock::active_tool().map_or("none", |t| t.key()),
                        LeftToolTab::Project.visible(),
                        LeftToolTab::Bookmarks.visible(),
                        RightPanelTab::Previewer.visible(),
                        store::active_content().replace('\n', "|"),
                    )
                })
                .test_id("hide-tool-state"),
            )
            .child(workspace_shell())
            .child(
                view()
                    .absolute()
                    .right(px(4.))
                    .bottom(px(4.))
                    .flex_row()
                    .gap_1()
                    .child(
                        crate::controls::secondary_button("Focus Editor", || {
                            crate::plugins::EditorTarget::active().focus_source();
                        })
                        .test_id("hide-focus-editor"),
                    )
                    .child(
                        crate::controls::secondary_button("Focus Bookmarks", || {
                            crate::panels::bookmarks::request_focus();
                        })
                        .test_id("hide-focus-bookmarks"),
                    )
                    .child(
                        crate::controls::popup(Placement::Top)
                            .trigger(
                                crate::controls::secondary_button("Open Popover", || {})
                                    .test_id("hide-open-popover"),
                            )
                            .child(text("ToolPopoverBody").p_2()),
                    )
                    .child(
                        crate::controls::secondary_button("Theme Dark", || {
                            nsh_core::element::set_color_scheme(crate::Appearance::Dark);
                        })
                        .test_id("hide-theme-dark"),
                    )
                    .child(
                        crate::controls::secondary_button("Theme Light", || {
                            nsh_core::element::set_color_scheme(crate::Appearance::Light);
                        })
                        .test_id("hide-theme-light"),
                    )
                    .child(
                        crate::controls::secondary_button("Float Previewer", || {
                            dock::Tool::Right(RightPanelTab::Previewer).set_mode(Mode::Float);
                        })
                        .test_id("hide-float-previewer"),
                    )
                    .child(
                        crate::controls::secondary_button("Window Previewer", || {
                            dock::Tool::Right(RightPanelTab::Previewer).set_mode(Mode::Window);
                        })
                        .test_id("hide-window-previewer"),
                    ),
            )
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn hide_active_tool_routes_by_focus_preserves_siblings_and_returns_editor_focus()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<HideActiveToolHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1400.), px(860.));
        let mut app = Headless::start(config).expect("hide active tool harness");

        app.wait_for("id:stripe.more")?;
        app.wait_for("text:/proj=true bm=false preview=false/")?;

        // Open Bookmarks alongside Project on the left edge (`LeftTop` + `LeftBottom`).
        app.press("id:stripe.more")?;
        app.wait_for("id:stripe.open.tabs.bookmarks")?;
        app.press("id:stripe.open.tabs.bookmarks")?;
        app.wait_for("id:dock.LeftBottom >> id:bookmarks.panel")?;
        app.wait_for("text:/active=tabs\\.bookmarks proj=true bm=true/")?;

        // Returning focus to the editor clears active_tool; Shift+Escape must not hide panels.
        app.press("id:hide-focus-editor")?;
        app.wait_for("text:/active=none proj=true bm=true/")?;
        app.press_key("shift+escape")?;
        app.press_key("x")?;
        app.wait_for("text:/active=none proj=true bm=true.*content=.*x/")?;

        // Refocus Bookmarks, then hide ONLY Bookmarks via Window -> Active Tool Window menu.
        app.press("id:hide-focus-bookmarks")?;
        app.press("id:bookmarks.list-0")?;
        app.wait_for("text:/active=tabs\\.bookmarks proj=true bm=true/")?;
        app.press("Main Menu")?;
        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.press("Hide Active Tool Window")?;
        app.wait_for_gone("id:bookmarks.panel", Duration::from_secs(1))?;
        app.wait_for("text:/active=none proj=true bm=false/")?;
        app.press_key("y")?;
        app.wait_for("text:/content=.*y/")?;

        // With an overlay popover open, Shift+Escape must not prematurely hide the tool;
        // Escape dismisses the popover first, and then Shift+Escape hides Bookmarks only.
        app.press_key("ctrl+2")?;
        app.wait_for("id:dock.LeftBottom >> id:bookmarks.panel")?;
        app.wait_for("text:/active=tabs\\.bookmarks proj=true bm=true/")?;
        app.press("id:hide-open-popover")?;
        app.wait_for("ToolPopoverBody")?;
        app.press_key("shift+escape")?;
        app.wait_for("id:bookmarks.panel")?;
        app.press_key("escape")?;
        app.wait_for_gone("ToolPopoverBody", Duration::from_secs(1))?;
        app.press("id:hide-theme-dark")?;
        app.press("id:bookmarks.list-0")?;
        app.wait_for("text:/active=tabs\\.bookmarks proj=true bm=true/")?;
        app.press_key("shift+escape")?;
        app.wait_for_gone("id:bookmarks.panel", Duration::from_secs(1))?;
        app.wait_for("text:/active=none proj=true bm=false/")?;
        app.press_key("z")?;
        app.wait_for("text:/content=.*z/")?;

        // Detached Float and Window tool windows obey the same Shift+Escape rule and preserve mode.
        app.press("id:hide-theme-light")?;
        app.press("id:hide-float-previewer")?;
        app.wait_for("id:preview.zoom-percent")?;
        assert!(
            app.window_ids()?
                .iter()
                .any(|id| id.starts_with("tabs.previewer")),
            "expected detached Float window in {:?}",
            app.window_ids()?
        );
        app.press("id:preview.zoom-percent")?;
        app.wait_for("text:/preview=true/")?;
        app.wait_for("text:/active=tabs\\.previewer/")?;
        app.press_key("shift+escape")?;
        app.wait_for_gone("id:preview.zoom-percent", Duration::from_secs(1))?;
        app.wait_for("text:/active=none proj=true bm=false preview=false/")?;
        assert_eq!(app.window_ids()?, ["main"]);
        app.press_key("w")?;
        app.wait_for("text:/content=.*w/")?;

        app.press("id:hide-window-previewer")?;
        app.wait_for("id:preview.zoom-percent")?;
        assert!(
            app.window_ids()?
                .iter()
                .any(|id| id.starts_with("tabs.previewer")),
            "expected detached Window in {:?}",
            app.window_ids()?
        );
        app.press("id:preview.zoom-percent")?;
        app.wait_for("text:/preview=true/")?;
        app.wait_for("text:/active=tabs\\.previewer/")?;
        app.press_key("shift+escape")?;
        app.wait_for_gone("id:preview.zoom-percent", Duration::from_secs(1))?;
        app.wait_for("text:/active=none proj=true bm=false preview=false/")?;
        assert_eq!(app.window_ids()?, ["main"]);
        app.press_key("q")?;
        app.wait_for("text:/content=.*q/")?;
        Ok(())
    }

    #[test]
    fn hide_active_tool_isolates_projects_and_handles_plugin_dock_tools() -> Result<(), String> {
        let holder = tempfile::tempdir().expect("tempdir");
        let root_a = holder.path().join("win-a");
        let root_b = holder.path().join("win-b");
        std::fs::create_dir_all(&root_a).expect("root_a");
        std::fs::create_dir_all(&root_b).expect("root_b");
        static DOCK_ISOLATION_FIXTURE: std::sync::Mutex<
            Option<(std::path::PathBuf, std::path::PathBuf)>,
        > = std::sync::Mutex::new(None);
        *DOCK_ISOLATION_FIXTURE.lock().expect("fixture lock") = Some((root_a, root_b));

        #[component]
        fn IsolatedDockHarness() -> impl IntoElement {
            let (root_a, root_b) = DOCK_ISOLATION_FIXTURE
                .lock()
                .expect("fixture lock")
                .clone()
                .expect("fixture dirs");
            let services = crate::services::app_services();
            let svc_b = services.clone();
            view()
                .child(
                    crate::desktop_window()
                        .id("dock-win-a".to_owned())
                        .title(|| "Dock Win A".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                100,
                                "dock-win-a",
                                root_a.clone(),
                                services.clone(),
                                crate::Appearance::Light,
                                || {
                                    let bookmarks = dock::Tool::Left(LeftToolTab::Bookmarks);
                                    let project = dock::Tool::Left(LeftToolTab::Project);
                                    bookmarks.set_mode(Mode::Dock);
                                    project.set_mode(Mode::Dock);
                                    dock::set_active_tool(Some(bookmarks));
                                    text(move || {
                                        format!(
                                            "winA active={} bm={} proj={}",
                                            dock::active_tool().map_or("none", |t| t.key()),
                                            bookmarks.visible(),
                                            project.visible(),
                                        )
                                    })
                                    .test_id("dock-win-a-state")
                                },
                            )
                        }),
                )
                .child(
                    crate::desktop_window()
                        .id("dock-win-b".to_owned())
                        .title(|| "Dock Win B".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                101,
                                "dock-win-b",
                                root_b.clone(),
                                svc_b.clone(),
                                crate::Appearance::Light,
                                || {
                                    let plugin = dock::Tool::Plugin(dock::PluginToolId::intern(
                                        "demo.inspector",
                                    ));
                                    let left = dock::Tool::Left(LeftToolTab::Project);
                                    let bottom = dock::Tool::Bottom(BottomTab::BuildOutput);
                                    let previewer = dock::Tool::Right(RightPanelTab::Previewer);
                                    left.set_mode(Mode::Dock);
                                    bottom.set_mode(Mode::Dock);
                                    plugin.set_mode(Mode::Dock);
                                    dock::set_active_tool(Some(plugin));
                                    view()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            text(move || {
                                                format!(
                                                    "winB active={} plugin={} proj={} build={} preview={}",
                                                    dock::active_tool().map_or("none", |t| t.key()),
                                                    plugin.visible(),
                                                    left.visible(),
                                                    bottom.visible(),
                                                    previewer.visible(),
                                                )
                                            })
                                            .test_id("dock-win-b-state"),
                                        )
                                        .child(
                                            crate::controls::secondary_button(
                                                "Hide Plugin",
                                                move || {
                                                    dock::set_active_tool(Some(plugin));
                                                    dock::hide_active_tool();
                                                },
                                            )
                                            .test_id("dock-win-b-hide-plugin"),
                                        )
                                        .child(
                                            crate::controls::secondary_button(
                                                "Open Previewer",
                                                move || {
                                                    previewer.set_mode(Mode::Dock);
                                                    dock::set_active_tool(Some(previewer));
                                                },
                                            )
                                            .test_id("dock-win-b-open-previewer"),
                                        )
                                        .child(
                                            crate::controls::secondary_button(
                                                "Hide Previewer",
                                                move || {
                                                    dock::set_active_tool(Some(previewer));
                                                    dock::hide_active_tool();
                                                },
                                            )
                                            .test_id("dock-win-b-hide-previewer"),
                                        )
                                },
                            )
                        }),
                )
        }

        let mut config = EngineConfig::new(nsh_engine::Root::of::<IsolatedDockHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).expect("isolated dock tool harness");

        app.wait_for("id:dock-win-a >> text:winA active=tabs.bookmarks bm=true proj=true")?;
        app.wait_for(
            "id:dock-win-b >> text:winB active=plugin:demo.inspector plugin=true proj=true build=true preview=false",
        )?;

        app.press("id:dock-win-b >> id:dock-win-b-hide-plugin")?;
        app.wait_for(
            "id:dock-win-b >> text:winB active=none plugin=false proj=true build=true preview=false",
        )?;
        app.wait_for("id:dock-win-a >> text:winA active=tabs.bookmarks bm=true proj=true")?;

        app.press("id:dock-win-b >> id:dock-win-b-open-previewer")?;
        app.wait_for(
            "id:dock-win-b >> text:winB active=tabs.previewer plugin=false proj=true build=true preview=true",
        )?;
        app.press("id:dock-win-b >> id:dock-win-b-hide-previewer")?;
        app.wait_for(
            "id:dock-win-b >> text:winB active=none plugin=false proj=true build=true preview=false",
        )?;
        app.wait_for("id:dock-win-a >> text:winA active=tabs.bookmarks bm=true proj=true")?;
        Ok(())
    }

    #[component]
    fn HideSideToolsHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let mut keymap = open_deveco_core::KeymapSettings::default();
        keymap
            .overrides
            .entry(open_deveco_core::KeymapPreset::DevEco)
            .or_default()
            .insert("window.hide_side_tools".into(), "ctrl+shift+f11".into());
        crate::workbench::apply_keymap(keymap);
        crate::workbench::bind(false);
        crate::store::seed_plugin_editor();
        store::set_ui_language(LanguageOption::En);

        let project = dock::Tool::Left(LeftToolTab::Project);
        let bookmarks = dock::Tool::Left(LeftToolTab::Bookmarks);
        let previewer = dock::Tool::Right(RightPanelTab::Previewer);
        let terminal = dock::Tool::Bottom(BottomTab::Terminal);
        let run = dock::Tool::Bottom(BottomTab::Run);
        let docs = dock::Tool::Right(RightPanelTab::Documentation);

        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    format!(
                        "active={} side={} proj={} bm={} preview={} term={} run={} docs={} mode={} width={:.0} split={:.2} content={}",
                        dock::active_tool().map_or("none", |t| t.key()),
                        dock::has_visible_side_tools(),
                        project.visible(),
                        bookmarks.visible(),
                        previewer.visible(),
                        terminal.visible(),
                        run.visible(),
                        docs.visible(),
                        matches!(previewer.mode(), Mode::DockUnpinned),
                        dock::size(Slot::LeftTop).unwrap_or(0.),
                        dock::split(Slot::LeftTop),
                        store::active_content().replace('\n', "|"),
                    )
                })
                .test_id("hide-side-state"),
            )
            .child(workspace_shell())
            .child(
                view()
                    .absolute()
                    .right(px(4.))
                    .bottom(px(4.))
                    .flex_row()
                    .gap_1()
                    .child(
                        crate::controls::secondary_button("Setup All Side And Bottom", move || {
                            if !store::stripe_tool_pinned(bookmarks.key()) {
                                store::toggle_stripe_pin(bookmarks.key());
                            }
                            terminal.move_to(Slot::RightBottom);
                            previewer.set_mode(Mode::Dock);
                            docs.set_mode(Mode::Float);
                            project.set_mode(Mode::Dock);
                            bookmarks.set_mode(Mode::Dock);
                            run.set_mode(Mode::Dock);
                            dock::resize(Slot::LeftTop, 312.);
                            dock::set_split(Slot::LeftTop, 0.62);
                            dock::set_active_tool(None);
                        })
                        .test_id("hide-side-setup"),
                    )
                    .child(
                        crate::controls::secondary_button("Focus Editor", || {
                            crate::plugins::EditorTarget::active().focus_source();
                        })
                        .test_id("hide-side-focus-editor"),
                    )
                    .child(
                        crate::controls::secondary_button("Reopen Side Panels", move || {
                            if !project.visible() {
                                project.toggle();
                            }
                            if !bookmarks.visible() {
                                bookmarks.toggle();
                            }
                            if !terminal.visible() {
                                terminal.toggle();
                            }
                            if !previewer.visible() {
                                previewer.toggle();
                            }
                            dock::set_active_tool(Some(bookmarks));
                            crate::panels::bookmarks::request_focus();
                        })
                        .test_id("hide-side-reopen"),
                    )
                    .child(
                        crate::controls::secondary_button("Unpin Previewer", move || {
                            previewer.set_mode(Mode::DockUnpinned);
                            dock::set_active_tool(Some(bookmarks));
                            crate::panels::bookmarks::request_focus();
                        })
                        .test_id("hide-side-unpin-previewer"),
                    )
                    .child(
                        crate::controls::secondary_button("Reopen Previewer", move || {
                            if !previewer.visible() {
                                previewer.toggle();
                            }
                        })
                        .test_id("hide-side-reopen-previewer"),
                    )
                    .child(
                        crate::controls::secondary_button("Focus Bottom Run", move || {
                            bookmarks.set_mode(Mode::Dock);
                            dock::set_active_tool(Some(run));
                        })
                        .test_id("hide-side-focus-run"),
                    )
                    .child(
                        crate::controls::secondary_button("Prepare Palette Check", move || {
                            docs.set_mode(Mode::Dock);
                            if !project.visible() {
                                project.toggle();
                            }
                            if !bookmarks.visible() {
                                bookmarks.toggle();
                            }
                            dock::set_active_tool(Some(bookmarks));
                            crate::panels::bookmarks::request_focus();
                        })
                        .test_id("hide-side-palette-setup"),
                    )
                    .child(
                        crate::controls::secondary_button("Theme Dark", || {
                            nsh_core::element::set_color_scheme(crate::Appearance::Dark);
                        })
                        .test_id("hide-side-theme-dark"),
                    )
                    .child(
                        crate::controls::secondary_button("Theme Light", || {
                            nsh_core::element::set_color_scheme(crate::Appearance::Light);
                        })
                        .test_id("hide-side-theme-light"),
                    ),
            )
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn hide_side_tool_windows_collapses_side_slots_preserves_bottom_float_and_focus()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<HideSideToolsHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1400.), px(860.));
        let mut app = Headless::start(config).expect("hide side tools harness");

        app.wait_for("id:stripe.more")?;
        app.wait_for("id:hide-side-setup")?;
        app.press("id:hide-side-setup")?;
        app.wait_for(
            "text:/side=true proj=true bm=true preview=true term=true run=true docs=true/",
        )?;
        app.press("id:hide-side-focus-editor")?;
        app.wait_for(
            "text:/active=none side=true proj=true bm=true preview=true term=true run=true docs=true/",
        )?;

        // Escape dismisses Main Menu submenus progressively without hiding panels.
        app.press("Main Menu")?;
        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Hide Side Tool Windows")?;
        app.press_key("escape")?;
        app.wait_for_gone("Hide Side Tool Windows", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Active Tool Window", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Window", Duration::from_secs(1))?;
        app.wait_for(
            "text:/side=true proj=true bm=true preview=true term=true run=true docs=true/",
        )?;

        // Invoking via Main Menu collapses all 4 side partitions even with editor focused,
        // keeps Run + Float open, and keeps editor typing intact.
        app.press("Main Menu")?;
        app.wait_for("Window")?;
        app.press("Window")?;
        app.wait_for("Active Tool Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Hide Side Tool Windows")?;
        app.press("Hide Side Tool Windows")?;
        app.wait_for_gone("id:bookmarks.panel", Duration::from_secs(1))?;
        app.wait_for(
            "text:/active=none side=false proj=false bm=false preview=false term=false run=true docs=true/",
        )?;
        app.press_key("a")?;
        app.wait_for("text:/content=.*a/")?;

        // Reopening restores saved width, split ratio, and stripe pin.
        app.press("id:hide-side-reopen")?;
        app.wait_for(
            "text:/active=tabs\\.bookmarks side=true proj=true bm=true preview=true term=true.*width=312 split=0\\.62/",
        )?;

        // DockUnpinned side panel + detached Float Documentation + focused side tool:
        // keyboard shortcut collapses all side panels under Dark theme, preserves Run & Float,
        // returns focus to editor, and keeps DockUnpinned mode on reopen.
        app.press("id:hide-side-unpin-previewer")?;
        app.wait_for(
            "text:/active=tabs\\.bookmarks side=true.*preview=true.*docs=true.*mode=true/",
        )?;
        app.press("id:hide-side-theme-dark")?;
        app.press("id:bookmarks.list-0")?;
        app.wait_for("text:/active=tabs\\.bookmarks side=true/")?;
        app.press_key("ctrl+shift+f11")?;
        app.wait_for_gone("id:bookmarks.panel", Duration::from_secs(1))?;
        app.wait_for(
            "text:/active=none side=false proj=false bm=false preview=false term=false run=true docs=true/",
        )?;
        app.press_key("b")?;
        app.wait_for("text:/content=.*b/")?;
        app.press("id:hide-side-reopen-previewer")?;
        app.wait_for("text:/preview=true.*mode=true/")?;

        // When bottom Run owns focus, Hide Side Tool Windows preserves Run visibility and focus.
        app.press("id:hide-side-focus-run")?;
        app.wait_for("text:/active=tabs\\.run side=true.*bm=true.*run=true/")?;
        app.press_key("ctrl+shift+f11")?;
        app.wait_for_gone("id:bookmarks.panel", Duration::from_secs(1))?;
        app.wait_for(
            "text:/active=tabs\\.run side=false proj=false bm=false preview=false term=false run=true docs=true/",
        )?;
        app.press("id:hide-side-theme-light")?;

        // Find Action exposes Hide Side Tool Windows: Escape cancels while preserving panels,
        // and Enter executes the command and returns focus to editor.
        app.press("id:hide-side-palette-setup")?;
        app.press("id:bookmarks.list-0")?;
        app.wait_for("text:/active=tabs\\.bookmarks side=true proj=true bm=true.*docs=true/")?;
        app.press("Main Menu")?;
        app.wait_for("Help")?;
        app.press("Help")?;
        app.wait_for("Find Action…")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Hide Side Tool Windows")?;
        app.wait_for("id:workbench.result-0 >> Hide Side Tool Windows")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        app.wait_for("text:/side=true proj=true bm=true.*docs=true/")?;

        app.press("Main Menu")?;
        app.wait_for("Help")?;
        app.press("Help")?;
        app.wait_for("Find Action…")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Hide Side Tool Windows")?;
        app.wait_for("id:workbench.result-0 >> Hide Side Tool Windows")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        app.wait_for_gone("id:bookmarks.panel", Duration::from_secs(1))?;
        app.wait_for(
            "text:/active=none side=false proj=false bm=false preview=false term=false run=true docs=false/",
        )?;
        app.press_key("c")?;
        app.wait_for("text:/content=.*c/")?;
        Ok(())
    }

    #[test]
    fn hide_side_tool_windows_isolates_multiple_project_windows() -> Result<(), String> {
        let holder = tempfile::tempdir().expect("tempdir");
        let root_a = holder.path().join("side-a");
        let root_b = holder.path().join("side-b");
        std::fs::create_dir_all(&root_a).expect("root_a");
        std::fs::create_dir_all(&root_b).expect("root_b");
        static SIDE_ISOLATION_FIXTURE: std::sync::Mutex<
            Option<(std::path::PathBuf, std::path::PathBuf)>,
        > = std::sync::Mutex::new(None);
        *SIDE_ISOLATION_FIXTURE.lock().expect("fixture lock") = Some((root_a, root_b));

        #[component]
        fn MultiWindowSideHarness() -> impl IntoElement {
            let (root_a, root_b) = SIDE_ISOLATION_FIXTURE
                .lock()
                .expect("fixture lock")
                .clone()
                .expect("fixture dirs");
            let services = crate::services::app_services();
            let svc_b = services.clone();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            view()
                .child(
                    crate::desktop_window()
                        .id("side-win-a".to_owned())
                        .title(|| "Side Win A".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                110,
                                "side-win-a",
                                root_a.clone(),
                                services.clone(),
                                crate::Appearance::Light,
                                || {
                                    let proj = dock::Tool::Left(LeftToolTab::Project);
                                    let bm = dock::Tool::Left(LeftToolTab::Bookmarks);
                                    proj.set_mode(Mode::Dock);
                                    bm.set_mode(Mode::Dock);
                                    text(move || {
                                        format!(
                                            "winA side={} proj={} bm={}",
                                            dock::has_visible_side_tools(),
                                            proj.visible(),
                                            bm.visible(),
                                        )
                                    })
                                },
                            )
                        }),
                )
                .child(
                    crate::desktop_window()
                        .id("side-win-b".to_owned())
                        .title(|| "Side Win B".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                111,
                                "side-win-b",
                                root_b.clone(),
                                svc_b.clone(),
                                crate::Appearance::Light,
                                || {
                                    let proj = dock::Tool::Left(LeftToolTab::Project);
                                    let run = dock::Tool::Bottom(BottomTab::Run);
                                    proj.set_mode(Mode::Dock);
                                    run.set_mode(Mode::Dock);
                                    view()
                                        .flex_col()
                                        .gap_1()
                                        .child(text(move || {
                                            format!(
                                                "winB side={} proj={} run={}",
                                                dock::has_visible_side_tools(),
                                                proj.visible(),
                                                run.visible(),
                                            )
                                        }))
                                        .child(
                                            crate::controls::secondary_button(
                                                "Hide Side Tools B",
                                                dock::hide_side_tools,
                                            )
                                            .test_id("win-b-hide-side"),
                                        )
                                },
                            )
                        }),
                )
        }

        let mut config = EngineConfig::new(nsh_engine::Root::of::<MultiWindowSideHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).expect("multi window side harness");

        app.wait_for("id:side-win-a >> text:winA side=true proj=true bm=true")?;
        app.wait_for("id:side-win-b >> text:winB side=true proj=true run=true")?;
        app.press("id:side-win-b >> id:win-b-hide-side")?;
        app.wait_for("id:side-win-b >> text:winB side=false proj=false run=true")?;
        app.wait_for("id:side-win-a >> text:winA side=true proj=true bm=true")?;
        Ok(())
    }

    #[component]
    fn HideAllHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        crate::store::seed_plugin_editor();
        store::set_ui_language(LanguageOption::En);

        let project = dock::Tool::Left(LeftToolTab::Project);
        let bookmarks = dock::Tool::Left(LeftToolTab::Bookmarks);
        let previewer = dock::Tool::Right(RightPanelTab::Previewer);
        let run = dock::Tool::Bottom(BottomTab::Run);
        #[cfg(feature = "terminal")]
        let terminal = {
            crate::store::terminal::reset();
            crate::store::terminal::new_session();
            dock::Tool::Bottom(BottomTab::Terminal)
        };

        project.set_mode(Mode::Dock);
        bookmarks.set_mode(Mode::Dock);
        previewer.set_mode(Mode::Dock);
        run.set_mode(Mode::Dock);
        run.move_to(Slot::BottomRight);
        #[cfg(feature = "terminal")]
        terminal.set_mode(Mode::Dock);
        dock::resize(Slot::LeftTop, 316.);
        dock::resize(Slot::BottomLeft, 232.);
        dock::set_split(Slot::LeftTop, 0.61);

        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    #[cfg(feature = "terminal")]
                    let sessions = crate::store::terminal::tabs().len();
                    #[cfg(not(feature = "terminal"))]
                    let sessions = 1usize;
                    #[cfg(feature = "terminal")]
                    let term_vis = terminal.visible();
                    #[cfg(not(feature = "terminal"))]
                    let term_vis = true;
                    format!(
                        "active={} visible={} restore={} proj={} bm={} preview={} run={} term={} lw={} bh={} split={:.2} df={} sess={} content={}",
                        dock::active_tool().map_or("none", |t| t.key()),
                        dock::has_visible_tools(),
                        dock::can_restore_all_tools(),
                        project.visible(),
                        bookmarks.visible(),
                        previewer.visible(),
                        run.visible(),
                        term_vis,
                        dock::size(Slot::LeftTop).unwrap_or(0.),
                        dock::size(Slot::BottomLeft).unwrap_or(0.),
                        dock::split(Slot::LeftTop),
                        store::distraction_free_layout(),
                        sessions,
                        store::active_content().replace('\n', "|"),
                    )
                })
                .test_id("hide-all-state"),
            )
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(
                        crate::controls::secondary_button("Focus Bookmarks", move || {
                            dock::set_active_tool(Some(bookmarks));
                            crate::panels::bookmarks::request_focus();
                        })
                        .test_id("hide-all-focus-bookmarks"),
                    )
                    .child(
                        crate::controls::popup(Placement::Bottom)
                            .trigger(
                                crate::controls::secondary_button("All Popover", || {})
                                    .test_id("hide-all-open-popover"),
                            )
                            .child(text("HideAllPopoverBody").p_2()),
                    )
                    .child(
                        crate::controls::secondary_button("Theme Dark", || {
                            nsh_core::element::set_color_scheme(crate::Appearance::Dark);
                        })
                        .test_id("hide-all-theme-dark"),
                    )
                    .child(
                        crate::controls::secondary_button("Theme Light", || {
                            nsh_core::element::set_color_scheme(crate::Appearance::Light);
                        })
                        .test_id("hide-all-theme-light"),
                    )
                    .child(
                        crate::controls::secondary_button("Float Previewer", || {
                            dock::Tool::Right(RightPanelTab::Previewer).set_mode(Mode::Float);
                        })
                        .test_id("hide-all-float-previewer"),
                    ),
            )
            .child(workspace_shell())
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn hide_all_windows_collapses_restores_layout_keeps_sessions_and_routes_shortcuts()
    -> Result<(), String> {
        static LIVE_TERMINAL_OPENED: std::sync::atomic::AtomicUsize =
            std::sync::atomic::AtomicUsize::new(0);
        static LIVE_TERMINAL_CLOSED: std::sync::atomic::AtomicUsize =
            std::sync::atomic::AtomicUsize::new(0);
        struct LiveTerminalService;

        impl open_deveco_core::TerminalService for LiveTerminalService {
            fn name(&self) -> &'static str {
                "live-noop-pty"
            }

            fn open_session(
                &self,
                _: &std::path::Path,
                _: Option<&std::path::Path>,
                _: u16,
                _: u16,
            ) -> open_deveco_core::CoreResult<u64> {
                LIVE_TERMINAL_OPENED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(1)
            }

            fn write_input(&self, _: u64, _: &[u8]) -> open_deveco_core::CoreResult<()> {
                Ok(())
            }

            fn resize_session(&self, _: u64, _: u16, _: u16) -> open_deveco_core::CoreResult<()> {
                Ok(())
            }

            fn drain_output(&self, _: u64) -> open_deveco_core::CoreResult<Option<Vec<u8>>> {
                Ok(Some(Vec::new()))
            }

            fn close_session(&self, _: u64) -> open_deveco_core::CoreResult<()> {
                LIVE_TERMINAL_CLOSED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }
        }

        let original = crate::services::app_services();
        let _restore = RestoreAppServices(original.clone());
        LIVE_TERMINAL_OPENED.store(0, std::sync::atomic::Ordering::SeqCst);
        LIVE_TERMINAL_CLOSED.store(0, std::sync::atomic::Ordering::SeqCst);
        crate::services::set_app_services(open_deveco_core::AppServices {
            terminal: std::sync::Arc::new(LiveTerminalService),
            ..original
        });

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<HideAllHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1400.), px(860.));
        let mut app = Headless::start(config).expect("hide all harness");

        app.wait_for("id:stripe.more")?;
        app.wait_for("id:workspace-toolbar")?;
        app.wait_for("id:workspace-footer")?;
        app.wait_for("id:dock.LeftBottom >> id:bookmarks.panel")?;
        #[cfg(feature = "terminal")]
        app.wait_for("id:terminal-dock")?;
        app.wait_for(
            "text:/visible=true restore=false proj=true bm=true preview=true run=true term=true lw=316 bh=232 split=0\\.61 df=false sess=1/",
        )?;
        assert_eq!(
            LIVE_TERMINAL_CLOSED.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        #[cfg(feature = "terminal")]
        app.wait_until("terminal PTY opened", Duration::from_secs(2), |_| {
            LIVE_TERMINAL_OPENED.load(std::sync::atomic::Ordering::SeqCst) >= 1
        })?;

        // Focus Bookmarks, then trigger Hide All Windows from Main Menu -> Window -> Active Tool Window.
        app.press("id:hide-all-focus-bookmarks")?;
        app.wait_for("text:/active=tabs\\.bookmarks/")?;
        app.press("Main Menu")?;
        app.wait_for("Window")?;
        app.press("Window")?;
        app.wait_for("Active Tool Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Hide All Windows")?;
        app.press("Hide All Windows")?;

        app.wait_for_gone("id:bookmarks.panel", Duration::from_secs(1))?;
        app.wait_for("id:workspace-toolbar")?;
        app.wait_for("id:workspace-footer")?;
        app.wait_for(
            "text:/active=none visible=false restore=true proj=false bm=false preview=false run=false term=false.*df=false sess=1/",
        )?;
        assert_eq!(
            LIVE_TERMINAL_CLOSED.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        app.press_key("k")?;
        app.wait_for("text:/content=.*k/")?;

        // Main Menu -> Window -> Active Tool Window now shows Restore Windows; clicking restores exact layout.
        app.press("Main Menu")?;
        app.wait_for("Window")?;
        app.press("Window")?;
        app.wait_for("Active Tool Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Restore Windows")?;
        app.press("Restore Windows")?;
        app.wait_for("id:dock.LeftBottom >> id:bookmarks.panel")?;
        app.wait_for(
            "text:/visible=true restore=false proj=true bm=true preview=true run=true term=true lw=316 bh=232 split=0\\.61 df=false sess=1/",
        )?;
        assert_eq!(
            LIVE_TERMINAL_CLOSED.load(std::sync::atomic::Ordering::SeqCst),
            0
        );

        // Open overlay popover blocks mod+shift+f12; Escape dismisses popover first,
        // then mod+shift+f12 hides all under Dark theme and returns focus to editor.
        app.press("id:hide-all-open-popover")?;
        app.wait_for("HideAllPopoverBody")?;
        app.press_key("ctrl+shift+f12")?;
        app.wait_for("id:bookmarks.panel")?;
        app.press_key("escape")?;
        app.wait_for_gone("HideAllPopoverBody", Duration::from_secs(1))?;

        app.press("id:hide-all-theme-dark")?;
        app.press("id:hide-all-focus-bookmarks")?;
        app.wait_for("text:/active=tabs\\.bookmarks/")?;
        app.press_key("ctrl+shift+f12")?;
        app.wait_for_gone("id:bookmarks.panel", Duration::from_secs(1))?;
        app.wait_for(
            "text:/active=none visible=false restore=true proj=false bm=false preview=false run=false term=false.*sess=1/",
        )?;
        app.press_key("m")?;
        app.wait_for("text:/content=.*m/")?;

        // Pressing mod+shift+f12 a second time restores exact layout under Dark theme.
        app.press_key("ctrl+shift+f12")?;
        app.wait_for("id:dock.LeftBottom >> id:bookmarks.panel")?;
        app.wait_for(
            "text:/visible=true restore=false proj=true bm=true preview=true run=true term=true lw=316 bh=232 split=0\\.61/",
        )?;

        // Find Action exposes Hide All Windows / Restore Windows cleanly with Escape cancel.
        app.press("id:hide-all-theme-light")?;
        app.press("Main Menu")?;
        app.wait_for("Help")?;
        app.press("Help")?;
        app.wait_for("Find Action…")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Hide All Windows")?;
        app.wait_for("id:workbench.result-0 >> Hide All Windows")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        app.wait_for("text:/visible=true restore=false proj=true bm=true/")?;

        app.press("Main Menu")?;
        app.wait_for("Help")?;
        app.press("Help")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Hide All Windows")?;
        app.wait_for("id:workbench.result-0 >> Hide All Windows")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:bookmarks.panel", Duration::from_secs(1))?;
        app.wait_for("text:/visible=false restore=true/")?;

        // Opening one tool manually while hidden supersedes old snapshot:
        // next mod+shift+f12 hides and restores only that newly opened tool.
        app.press_key("alt+1")?;
        app.wait_for(
            "text:/visible=true restore=false proj=true bm=false preview=false run=false/",
        )?;
        app.press_key("ctrl+shift+f12")?;
        app.wait_for("text:/visible=false restore=true proj=false/")?;

        app.press("Main Menu")?;
        app.wait_for("Help")?;
        app.press("Help")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Restore Windows")?;
        app.wait_for("id:workbench.result-0 >> Restore Windows")?;
        app.press_key("enter")?;
        app.wait_for(
            "text:/visible=true restore=false proj=true bm=false preview=false run=false term=false/",
        )?;

        // Focused detached Float window obeys mod+shift+f12, closes cleanly, and restores together with docked tools.
        app.press("id:hide-all-float-previewer")?;
        app.wait_for("id:preview.zoom-percent")?;
        app.press("id:preview.zoom-percent")?;
        app.wait_for("text:/active=tabs\\.previewer.*proj=true.*preview=true/")?;
        app.press_key("ctrl+shift+f12")?;
        app.wait_for_gone("id:preview.zoom-percent", Duration::from_secs(1))?;
        app.wait_for(
            "text:/active=none visible=false restore=true proj=false bm=false preview=false/",
        )?;
        assert_eq!(app.window_ids()?, ["main"]);
        app.press_key("n")?;
        app.wait_for("text:/content=.*n/")?;
        app.press_key("ctrl+shift+f12")?;
        app.wait_for("id:preview.zoom-percent")?;
        assert!(
            app.window_ids()?
                .iter()
                .any(|id| id.starts_with("tabs.previewer")),
            "expected detached Float Previewer restored in {:?}",
            app.window_ids()?
        );
        app.wait_for("text:/visible=true restore=false proj=true.*preview=true/")?;
        Ok(())
    }

    #[test]
    fn hide_all_windows_isolates_projects_and_detached_tools() -> Result<(), String> {
        let holder = tempfile::tempdir().expect("tempdir");
        let root_a = holder.path().join("all-win-a");
        let root_b = holder.path().join("all-win-b");
        std::fs::create_dir_all(&root_a).expect("root_a");
        std::fs::create_dir_all(&root_b).expect("root_b");
        static MULTI_ALL_FIXTURE: std::sync::Mutex<
            Option<(std::path::PathBuf, std::path::PathBuf)>,
        > = std::sync::Mutex::new(None);
        *MULTI_ALL_FIXTURE.lock().expect("fixture lock") = Some((root_a, root_b));

        #[component]
        fn MultiWindowHideAllHarness() -> impl IntoElement {
            let (root_a, root_b) = MULTI_ALL_FIXTURE
                .lock()
                .expect("fixture lock")
                .clone()
                .expect("fixture dirs");
            let services = crate::services::app_services();
            let svc_b = services.clone();
            view()
                .child(
                    crate::desktop_window()
                        .id("all-win-a".to_owned())
                        .title(|| "All Win A".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                104,
                                "all-win-a",
                                root_a.clone(),
                                services.clone(),
                                crate::Appearance::Light,
                                || {
                                    let proj = dock::Tool::Left(LeftToolTab::Project);
                                    let run = dock::Tool::Bottom(BottomTab::Run);
                                    proj.set_mode(Mode::Dock);
                                    run.set_mode(Mode::Dock);
                                    text(move || {
                                        format!(
                                            "winA vis={} restore={} proj={} run={}",
                                            dock::has_visible_tools(),
                                            dock::can_restore_all_tools(),
                                            proj.visible(),
                                            run.visible(),
                                        )
                                    })
                                    .test_id("all-win-a-state")
                                },
                            )
                        }),
                )
                .child(
                    crate::desktop_window()
                        .id("all-win-b".to_owned())
                        .title(|| "All Win B".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                105,
                                "all-win-b",
                                root_b.clone(),
                                svc_b.clone(),
                                crate::Appearance::Light,
                                || {
                                    let proj = dock::Tool::Left(LeftToolTab::Project);
                                    let previewer = dock::Tool::Right(RightPanelTab::Previewer);
                                    let docs = dock::Tool::Right(RightPanelTab::Documentation);
                                    let plugin = dock::Tool::Plugin(dock::PluginToolId::intern(
                                        "demo.inspector",
                                    ));
                                    proj.set_mode(Mode::DockUnpinned);
                                    previewer.set_mode(Mode::Float);
                                    docs.set_mode(Mode::Window);
                                    plugin.set_mode(Mode::Dock);
                                    view()
                                        .flex_col()
                                        .gap_1()
                                        .child(text(move || {
                                            format!(
                                                "winB vis={} restore={} proj={} preview={} docs={} plugin={}",
                                                dock::has_visible_tools(),
                                                dock::can_restore_all_tools(),
                                                proj.visible(),
                                                previewer.visible(),
                                                docs.visible(),
                                                plugin.visible(),
                                            )
                                        }))
                                        .child(
                                            crate::controls::secondary_button(
                                                "Toggle All B",
                                                dock::toggle_all_tools,
                                            )
                                            .test_id("win-b-toggle-all"),
                                        )
                                },
                            )
                        }),
                )
        }

        let mut config = EngineConfig::new(nsh_engine::Root::of::<MultiWindowHideAllHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).expect("multi window hide all harness");

        app.wait_for("id:all-win-a >> text:winA vis=true restore=false proj=true run=true")?;
        app.wait_for(
            "id:all-win-b >> text:winB vis=true restore=false proj=true preview=true docs=true plugin=true",
        )?;

        app.press("id:all-win-b >> id:win-b-toggle-all")?;
        app.wait_for(
            "id:all-win-b >> text:winB vis=false restore=true proj=false preview=false docs=false plugin=false",
        )?;
        app.wait_for("id:all-win-a >> text:winA vis=true restore=false proj=true run=true")?;

        app.press("id:all-win-b >> id:win-b-toggle-all")?;
        app.wait_for(
            "id:all-win-b >> text:winB vis=true restore=false proj=true preview=true docs=true plugin=true",
        )?;
        app.wait_for("id:all-win-a >> text:winA vis=true restore=false proj=true run=true")?;
        Ok(())
    }

    #[test]
    fn jump_to_last_tool_restores_focus_reopens_hidden_and_switches_modes_and_themes()
    -> Result<(), String> {
        #[component]
        fn JumpLastHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::projects::test_focus_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            crate::workbench::apply_keymap(Default::default());
            crate::workbench::bind(false);
            store::seed_sample_workspace_tree();
            crate::store::seed_plugin_editor();
            store::set_ui_language(LanguageOption::En);

            let project = dock::Tool::Left(LeftToolTab::Project);
            let bookmarks = dock::Tool::Left(LeftToolTab::Bookmarks);
            let previewer = dock::Tool::Right(RightPanelTab::Previewer);
            let plugin = dock::Tool::Plugin(dock::PluginToolId::intern("demo.jump"));
            let probe = signal(0u32);

            view()
                .size_full()
                .flex_col()
                .child(
                    text(move || {
                        let _ = probe.get();
                        format!(
                            "active={} last={} can={} proj={} bm={} bm_unpinned={} preview={} plugin={} content={}",
                            dock::active_tool().map_or("none", |t| t.key()),
                            dock::last_focused_tool().map_or("none", |t| t.key()),
                            dock::can_jump_to_last_tool(),
                            project.visible(),
                            bookmarks.visible(),
                            matches!(bookmarks.mode(), Mode::DockUnpinned),
                            previewer.visible(),
                            plugin.visible(),
                            store::active_content().replace('\n', "|"),
                        )
                    })
                    .test_id("jump-last-state"),
                )
                .child(workspace_shell())
                .child(
                    view()
                        .absolute()
                        .right(px(4.))
                        .bottom(px(4.))
                        .flex_row()
                        .gap_1()
                        .child(
                            crate::controls::secondary_button("Focus Editor", || {
                                crate::plugins::EditorTarget::active().focus_source();
                            })
                            .test_id("jump-focus-editor"),
                        )
                        .child(
                            crate::controls::secondary_button("Focus Bookmarks", move || {
                                if !bookmarks.visible() {
                                    bookmarks.toggle();
                                }
                                dock::set_active_tool(Some(bookmarks));
                                crate::panels::bookmarks::request_focus();
                            })
                            .test_id("jump-focus-bookmarks"),
                        )
                        .child(
                            crate::controls::secondary_button("Unpin Bookmarks", move || {
                                bookmarks.set_mode(Mode::DockUnpinned);
                            })
                            .test_id("jump-unpin-bookmarks"),
                        )
                        .child(
                            crate::controls::secondary_button("Float Previewer", move || {
                                previewer.set_mode(Mode::Float);
                            })
                            .test_id("jump-float-previewer"),
                        )
                        .child(
                            crate::controls::secondary_button("Mount Plugin", move || {
                                let catalog = open_deveco_core::plugin::Catalog {
                                    extensions: vec![open_deveco_core::plugin::Extension {
                                        id: "demo.jump".into(),
                                        plugin_id: "demo".into(),
                                        point: "ui.toolWindow".into(),
                                        version: 1,
                                        executable: false,
                                        config: serde_json::json!({
                                            "title": "Demo Jump",
                                            "anchor": "left",
                                            "dockable": true,
                                            "text": "Demo Jump Body"
                                        }),
                                    }],
                                    ..Default::default()
                                };
                                crate::plugins::dock_tools::sync_catalog(&catalog);
                                plugin.set_mode(Mode::Dock);
                                probe.update(|v| *v += 1);
                            })
                            .test_id("jump-mount-plugin"),
                        )
                        .child(
                            crate::controls::secondary_button("Retire Plugin", move || {
                                crate::plugins::dock_tools::retire_all();
                                probe.update(|v| *v += 1);
                            })
                            .test_id("jump-retire-plugin"),
                        )
                        .child(
                            crate::controls::secondary_button("Remove Top", move || {
                                if let Some(top) = dock::last_focused_tool() {
                                    top.remove();
                                }
                                probe.update(|v| *v += 1);
                            })
                            .test_id("jump-remove-top"),
                        )
                        .child(
                            crate::controls::popup(Placement::Top)
                                .trigger(
                                    crate::controls::secondary_button("Open Popover", || {})
                                        .test_id("jump-open-popover"),
                                )
                                .child(text("JumpPopoverBody").p_2()),
                        )
                        .child(
                            crate::controls::secondary_button("Theme Dark", || {
                                nsh_core::element::set_color_scheme(crate::Appearance::Dark);
                            })
                            .test_id("jump-theme-dark"),
                        )
                        .child(
                            crate::controls::secondary_button("Theme Light", || {
                                nsh_core::element::set_color_scheme(crate::Appearance::Light);
                            })
                            .test_id("jump-theme-light"),
                        ),
                )
                .child(crate::plugins::plugin_window())
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<JumpLastHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1400.), px(860.));
        let mut app = Headless::start(config).expect("jump to last tool harness");

        app.wait_for("id:stripe.more")?;
        app.wait_for("text:/active=none last=none can=false proj=true bm=false/")?;

        // 1. Before any tool was focused, F12 is a no-op and typing stays in editor.
        app.press("id:jump-focus-editor")?;
        app.press_key("f12")?;
        app.press_key("j")?;
        app.wait_for("text:/active=none last=none can=false.*content=jabc/")?;

        // 2. Focus Project (A) -> Bookmarks (B) -> already-open Project (A): MRU updates to A.
        app.press("id:dock.LeftTop >> entry")?;
        app.wait_for("text:/active=tabs\\.project last=tabs\\.project can=true/")?;
        app.press("id:jump-focus-bookmarks")?;
        app.wait_for("id:dock.LeftBottom >> id:bookmarks.panel")?;
        app.press("id:bookmarks.list-0")?;
        app.wait_for("text:/active=tabs\\.bookmarks last=tabs\\.bookmarks can=true/")?;
        app.press("id:dock.LeftTop >> entry")?;
        app.wait_for("text:/active=tabs\\.project last=tabs\\.project can=true/")?;

        // 3. Switch to Editor -> type 'k' -> F12 jumps back to Project and keeps keystrokes out of Editor.
        app.press("id:jump-focus-editor")?;
        app.press_key("k")?;
        app.wait_for("text:/active=none last=tabs\\.project can=true.*content=jkabc/")?;
        app.press_key("f12")?;
        app.wait_for("text:/active=tabs\\.project last=tabs\\.project can=true/")?;
        app.press_key("z")?;
        app.press_key("shift+escape")?;
        app.wait_for("text:/active=none last=tabs\\.project can=true proj=false/")?;
        app.press_key("m")?;
        app.wait_for("text:/content=jkmabc/")?;

        // 4. Open popover overlay -> F12 is ignored until Escape dismisses popover.
        app.press("id:jump-open-popover")?;
        app.wait_for("JumpPopoverBody")?;
        app.press_key("f12")?;
        app.wait_for("text:/active=none.*proj=false/")?;
        app.press_key("escape")?;
        app.wait_for_gone("JumpPopoverBody", Duration::from_secs(1))?;

        // 5. Invoke via Main Menu -> Window -> Active Tool Window -> Jump to Last Tool Window.
        app.press("Main Menu")?;
        app.wait_for("Window")?;
        app.press("Window")?;
        app.wait_for("Active Tool Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Jump to Last Tool Window")?;
        app.press("Jump to Last Tool Window")?;
        app.wait_for("text:/active=tabs\\.project last=tabs\\.project.*proj=true/")?;

        // 6. Focus stays in Project until Shift+Escape closes it back to Editor.
        app.press_key("q")?;
        app.press_key("shift+escape")?;
        app.wait_for("text:/active=none.*proj=false/")?;
        app.press_key("n")?;
        app.wait_for("text:/content=jkmnabc/")?;

        // 7. Find Action supports Jump to Last Tool Window + Escape cancel + Dark theme reopen.
        app.press("id:jump-theme-dark")?;
        app.press("Main Menu")?;
        app.wait_for("Help")?;
        app.press("Help")?;
        app.wait_for("Find Action…")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Jump to Last Tool Window")?;
        app.wait_for("id:workbench.result-0 >> Jump to Last Tool Window")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        app.wait_for("text:/proj=false/")?;

        app.press("Main Menu")?;
        app.wait_for("Help")?;
        app.press("Help")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Jump to Last Tool Window")?;
        app.wait_for("id:workbench.result-0 >> Jump to Last Tool Window")?;
        app.press_key("enter")?;
        app.wait_for("text:/active=tabs\\.project.*proj=true/")?;

        // 8. Bookmarks Dock (Escape returns to editor keeping Bookmarks visible -> F12 refocuses),
        // then DockUnpinned (Focus Editor collapses Bookmarks -> F12 reopens & focuses -> Escape collapses).
        app.press("id:jump-focus-bookmarks")?;
        app.press("id:bookmarks.list-0")?;
        app.wait_for("text:/active=tabs\\.bookmarks last=tabs\\.bookmarks.*bm=true/")?;
        app.press_key("escape")?;
        app.wait_for("text:/active=none last=tabs\\.bookmarks.*bm=true/")?;
        app.press_key("p")?;
        app.wait_for("text:/content=jkmnpabc/")?;
        app.press_key("f12")?;
        app.wait_for("text:/active=tabs\\.bookmarks last=tabs\\.bookmarks.*bm=true/")?;

        app.press("id:jump-unpin-bookmarks")?;
        app.wait_for("text:/bm_unpinned=true/")?;
        app.press("id:jump-focus-editor")?;
        app.wait_for("text:/active=none last=tabs\\.bookmarks.*bm=false/")?;
        app.press_key("f12")?;
        app.wait_for("id:bookmarks.panel")?;
        app.wait_for(
            "text:/active=tabs\\.bookmarks last=tabs\\.bookmarks.*bm=true bm_unpinned=true/",
        )?;
        app.press_key("escape")?;
        app.wait_for("text:/active=none.*bm=false/")?;

        // 9. Detached Float tool focuses on F12 and reopens + focuses on F12 when closed.
        app.press("id:jump-theme-light")?;
        app.press("id:jump-float-previewer")?;
        app.wait_for("id:preview.zoom-percent")?;
        app.press("id:preview.zoom-percent")?;
        app.wait_for("text:/active=tabs\\.previewer last=tabs\\.previewer.*preview=true/")?;
        app.press("id:jump-focus-editor")?;
        app.wait_for("text:/active=none last=tabs\\.previewer.*preview=true/")?;
        app.press_key("f12")?;
        app.wait_for("text:/active=tabs\\.previewer last=tabs\\.previewer/")?;
        app.press_key("shift+escape")?;
        app.wait_for_gone("id:preview.zoom-percent", Duration::from_secs(1))?;
        assert_eq!(app.window_ids()?, ["main"]);
        app.press_key("f12")?;
        app.wait_for("id:preview.zoom-percent")?;
        app.wait_for("text:/active=tabs\\.previewer last=tabs\\.previewer.*preview=true/")?;
        assert!(
            app.window_ids()?
                .iter()
                .any(|id| id.starts_with("tabs.previewer")),
            "expected Float Previewer reopened in {:?}",
            app.window_ids()?
        );

        // 10. Plugin tool opens & focuses via F12; retiring plugin skips safely to earlier MRU.
        app.press("id:jump-mount-plugin")?;
        app.wait_for("text:/active=plugin:demo\\.jump last=plugin:demo\\.jump.*plugin=true/")?;
        app.press_key("shift+escape")?;
        app.wait_for("text:/active=none last=plugin:demo\\.jump.*plugin=false/")?;
        app.press_key("f12")?;
        app.wait_for("text:/active=plugin:demo\\.jump.*plugin=true/")?;
        app.press("id:jump-retire-plugin")?;
        app.wait_for("text:/last=tabs\\.previewer can=true.*plugin=false/")?;

        // 11. Removing MRU tools walks backward down history cleanly until empty & disabled.
        app.press("id:jump-remove-top")?;
        app.wait_for("text:/last=tabs\\.bookmarks can=true/")?;
        app.press("id:jump-remove-top")?;
        app.wait_for("text:/last=tabs\\.project can=true/")?;
        app.press("id:jump-remove-top")?;
        app.wait_for("text:/last=none can=false/")?;
        app.press("id:jump-focus-editor")?;
        app.press_key("f12")?;
        app.press_key("w")?;
        app.wait_for("text:/active=none last=none can=false.*content=jkmnpwabc/")?;
        Ok(())
    }

    #[test]
    fn jump_to_last_tool_isolates_projects_across_windows() -> Result<(), String> {
        let holder = tempfile::tempdir().expect("tempdir");
        let root_a = holder.path().join("jump-win-a");
        let root_b = holder.path().join("jump-win-b");
        std::fs::create_dir_all(&root_a).expect("root_a");
        std::fs::create_dir_all(&root_b).expect("root_b");
        static MULTI_JUMP_FIXTURE: std::sync::Mutex<
            Option<(std::path::PathBuf, std::path::PathBuf)>,
        > = std::sync::Mutex::new(None);
        *MULTI_JUMP_FIXTURE.lock().expect("fixture lock") = Some((root_a, root_b));

        #[component]
        fn MultiWindowJumpLastHarness() -> impl IntoElement {
            let (root_a, root_b) = MULTI_JUMP_FIXTURE
                .lock()
                .expect("fixture lock")
                .clone()
                .expect("fixture dirs");
            let services = crate::services::app_services();
            let svc_b = services.clone();
            view()
                .child(
                    crate::desktop_window()
                        .id("jump-win-a".to_owned())
                        .title(|| "Jump Win A".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                106,
                                "jump-win-a",
                                root_a.clone(),
                                services.clone(),
                                crate::Appearance::Light,
                                || {
                                    let run = dock::Tool::Bottom(BottomTab::Run);
                                    run.set_mode(Mode::Dock);
                                    dock::set_active_tool(Some(run));
                                    dock::hide_active_tool();
                                    view()
                                        .flex_col()
                                        .child(text(move || {
                                            format!(
                                                "winA last={} active={} run={}",
                                                dock::last_focused_tool()
                                                    .map_or("none", |t| t.key()),
                                                dock::active_tool().map_or("none", |t| t.key()),
                                                run.visible(),
                                            )
                                        }))
                                        .child(
                                            crate::controls::secondary_button(
                                                "Jump A",
                                                dock::jump_to_last_tool,
                                            )
                                            .test_id("win-a-jump-last"),
                                        )
                                },
                            )
                        }),
                )
                .child(
                    crate::desktop_window()
                        .id("jump-win-b".to_owned())
                        .title(|| "Jump Win B".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                107,
                                "jump-win-b",
                                root_b.clone(),
                                svc_b.clone(),
                                crate::Appearance::Dark,
                                || {
                                    let bookmarks = dock::Tool::Left(LeftToolTab::Bookmarks);
                                    view()
                                        .flex_col()
                                        .child(text(move || {
                                            format!(
                                                "winB last={} can={} active={} bm={}",
                                                dock::last_focused_tool()
                                                    .map_or("none", |t| t.key()),
                                                dock::can_jump_to_last_tool(),
                                                dock::active_tool().map_or("none", |t| t.key()),
                                                bookmarks.visible(),
                                            )
                                        }))
                                        .child(
                                            crate::controls::secondary_button(
                                                "Focus BM B",
                                                move || {
                                                    bookmarks.set_mode(Mode::Dock);
                                                    dock::set_active_tool(Some(bookmarks));
                                                    dock::hide_active_tool();
                                                },
                                            )
                                            .test_id("win-b-seed-bm"),
                                        )
                                        .child(
                                            crate::controls::secondary_button(
                                                "Jump B",
                                                dock::jump_to_last_tool,
                                            )
                                            .test_id("win-b-jump-last"),
                                        )
                                },
                            )
                        }),
                )
        }

        let mut config = EngineConfig::new(nsh_engine::Root::of::<MultiWindowJumpLastHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).expect("multi window jump last harness");

        app.wait_for("id:jump-win-a >> text:winA last=tabs.run active=none run=false")?;
        app.wait_for("id:jump-win-b >> text:winB last=none can=false active=none bm=false")?;

        app.press("id:jump-win-b >> id:win-b-seed-bm")?;
        app.wait_for(
            "id:jump-win-b >> text:winB last=tabs.bookmarks can=true active=none bm=false",
        )?;
        app.wait_for("id:jump-win-a >> text:winA last=tabs.run active=none run=false")?;

        app.press("id:jump-win-b >> id:win-b-jump-last")?;
        app.wait_for(
            "id:jump-win-b >> text:winB last=tabs.bookmarks can=true active=tabs.bookmarks bm=true",
        )?;
        app.wait_for("id:jump-win-a >> text:winA last=tabs.run active=none run=false")?;

        app.press("id:jump-win-a >> id:win-a-jump-last")?;
        app.wait_for("id:jump-win-a >> text:winA last=tabs.run active=tabs.run run=true")?;
        Ok(())
    }

    #[test]
    fn jump_to_last_tool_restores_inner_focus_across_terminal_search_and_references()
    -> Result<(), String> {
        #[cfg(feature = "terminal")]
        static PTY_INPUT: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());
        #[cfg(feature = "terminal")]
        struct PtyTerminalService;

        #[cfg(feature = "terminal")]
        impl open_deveco_core::TerminalService for PtyTerminalService {
            fn name(&self) -> &'static str {
                "recording-pty"
            }

            fn open_session(
                &self,
                _: &std::path::Path,
                _: Option<&std::path::Path>,
                _: u16,
                _: u16,
            ) -> open_deveco_core::CoreResult<u64> {
                Ok(1)
            }

            fn write_input(&self, _: u64, data: &[u8]) -> open_deveco_core::CoreResult<()> {
                PTY_INPUT.lock().expect("pty lock").extend_from_slice(data);
                Ok(())
            }

            fn resize_session(&self, _: u64, _: u16, _: u16) -> open_deveco_core::CoreResult<()> {
                Ok(())
            }

            fn drain_output(&self, _: u64) -> open_deveco_core::CoreResult<Option<Vec<u8>>> {
                Ok(Some(Vec::new()))
            }

            fn close_session(&self, _: u64) -> open_deveco_core::CoreResult<()> {
                Ok(())
            }
        }

        #[cfg(feature = "terminal")]
        let original = crate::services::app_services();
        #[cfg(feature = "terminal")]
        let _restore = RestoreAppServices(original.clone());
        #[cfg(feature = "terminal")]
        {
            PTY_INPUT.lock().expect("pty lock").clear();
            crate::services::set_app_services(open_deveco_core::AppServices {
                terminal: std::sync::Arc::new(PtyTerminalService),
                ..original
            });
        }

        #[component]
        fn JumpInnerFocusHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::projects::test_focus_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            crate::workbench::apply_keymap(Default::default());
            crate::workbench::bind(false);
            store::seed_sample_workspace_tree();
            crate::store::seed_plugin_editor();
            #[cfg(feature = "terminal")]
            crate::store::terminal::reset();
            store::set_ui_language(LanguageOption::En);

            let api_ref = dock::Tool::Right(RightPanelTab::ApiReference);
            let bottom_refs = dock::Tool::Bottom(BottomTab::References);
            let search = dock::Tool::Left(LeftToolTab::Search);
            #[cfg(feature = "terminal")]
            let term = dock::Tool::Bottom(BottomTab::Terminal);

            view()
                .size_full()
                .flex_col()
                .child(
                    text(move || {
                        #[cfg(feature = "terminal")]
                        let term_vis = term.visible();
                        #[cfg(not(feature = "terminal"))]
                        let term_vis = false;
                        format!(
                            "active={} last={} api={} refs={} search={} term={} api_q={} content={}",
                            dock::active_tool().map_or("none", |t| t.key()),
                            dock::last_focused_tool().map_or("none", |t| t.key()),
                            api_ref.visible(),
                            bottom_refs.visible(),
                            search.visible(),
                            term_vis,
                            crate::store::source::reference::browser().with(|s| s.query.clone()),
                            store::active_content().replace('\n', "|"),
                        )
                    })
                    .test_id("inner-jump-state"),
                )
                .child(workspace_shell())
                .child(
                    view()
                        .absolute()
                        .right(px(4.))
                        .bottom(px(4.))
                        .flex_row()
                        .gap_1()
                        .child(
                            crate::controls::secondary_button("Focus Editor", || {
                                crate::plugins::EditorTarget::active().focus_source();
                            })
                            .test_id("inner-focus-editor"),
                        )
                        .child(
                            crate::controls::secondary_button("Open ApiRef", move || {
                                if !api_ref.visible() {
                                    api_ref.toggle();
                                }
                                dock::set_active_tool(Some(api_ref));
                                crate::store::source::reference::request_focus();
                            })
                            .test_id("inner-open-api-ref"),
                        )
                        .child(
                            crate::controls::secondary_button("Open BottomRefs", move || {
                                if !bottom_refs.visible() {
                                    bottom_refs.toggle();
                                }
                                dock::set_active_tool(Some(bottom_refs));
                            })
                            .test_id("inner-open-refs"),
                        )
                        .child(
                            crate::controls::secondary_button("Open Search", move || {
                                if !search.visible() {
                                    search.toggle();
                                }
                                dock::set_active_tool(Some(search));
                                crate::panels::search::focus_panel();
                            })
                            .test_id("inner-open-search"),
                        )
                        .child(
                            crate::controls::secondary_button("Open Terminal", move || {
                                #[cfg(feature = "terminal")]
                                {
                                    if !term.visible() {
                                        term.toggle();
                                    }
                                    dock::set_active_tool(Some(term));
                                    crate::store::terminal::request_focus();
                                }
                            })
                            .test_id("inner-open-term"),
                        )
                        .child(
                            crate::controls::secondary_button("Preset VsCode", || {
                                crate::workbench::apply_keymap(
                                    open_deveco_core::KeymapSettings {
                                        preset: open_deveco_core::KeymapPreset::VsCode,
                                        ..Default::default()
                                    },
                                );
                            })
                            .test_id("inner-preset-vscode"),
                        )
                        .child(
                            crate::controls::secondary_button("Preset DevEco", || {
                                crate::workbench::apply_keymap(Default::default());
                            })
                            .test_id("inner-preset-deveco"),
                        ),
                )
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<JumpInnerFocusHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1400.), px(860.));
        let mut app = Headless::start(config).expect("jump inner focus harness");

        app.wait_for("id:stripe.more")?;

        // 1. RightPanelTab::ApiReference receives input focus on F12 both when already visible
        // and when reopened after Shift+Escape.
        app.press("id:inner-open-api-ref")?;
        app.wait_for("id:source.query")?;
        app.wait_for("text:/active=source\\.api last=source\\.api/")?;
        app.press("id:inner-focus-editor")?;
        app.press_key("j")?;
        app.wait_for("text:/active=none last=source\\.api.*content=jabc/")?;

        app.press_key("f12")?;
        app.wait_for("text:/active=source\\.api/")?;
        app.press_key("r")?;
        app.press_key("u")?;
        app.wait_for("text:/api_q=ru.*content=jabc/")?;

        app.press_key("escape")?;
        app.wait_for("text:/active=none last=source\\.api.*api=true/")?;
        app.press_key("k")?;
        app.wait_for("text:/content=jkabc/")?;
        app.press_key("f12")?;
        app.wait_for("text:/active=source\\.api/")?;
        app.press_key("shift+escape")?;
        app.wait_for("text:/active=none.*api=false/")?;
        app.press_key("m")?;
        app.wait_for("text:/content=jkmabc/")?;

        app.press_key("f12")?;
        app.wait_for("id:source.query")?;
        app.wait_for("text:/active=source\\.api.*api=true/")?;
        app.press_key("z")?;
        app.wait_for("text:/api_q=.*z.*content=jkmabc/")?;

        // 2. BottomTab::References receives outer slot focus on F12 and keeps typing out of Editor.
        app.press("id:inner-open-refs")?;
        app.wait_for("text:/active=tabs\\.references last=tabs\\.references.*refs=true/")?;
        app.press("id:inner-focus-editor")?;
        app.wait_for("text:/active=none last=tabs\\.references/")?;
        app.press_key("f12")?;
        app.wait_for("text:/active=tabs\\.references.*refs=true/")?;
        app.press_key("q")?;
        app.press_key("shift+escape")?;
        app.wait_for("text:/active=none.*refs=false/")?;
        app.press_key("p")?;
        app.wait_for("text:/content=jkmpabc/")?;

        app.press_key("f12")?;
        app.wait_for("text:/active=tabs\\.references.*refs=true/")?;
        app.press_key("v")?;
        app.press_key("shift+escape")?;
        app.wait_for("text:/active=none.*refs=false/")?;
        app.press_key("w")?;
        app.wait_for("text:/content=jkmpwabc/")?;

        // 3. LeftToolTab::Search focuses id:search.query on F12 when visible and when reopened.
        app.press("id:inner-open-search")?;
        app.wait_for("id:search.query")?;
        app.wait_for("text:/active=tabs\\.search last=tabs\\.search.*search=true/")?;
        app.press("id:inner-focus-editor")?;
        app.wait_for("text:/active=none last=tabs\\.search/")?;
        app.press_key("f12")?;
        app.wait_for("text:/active=tabs\\.search.*search=true/")?;
        app.press_key("h")?;
        app.press_key("i")?;
        app.wait_until("search query typed", Duration::from_secs(5), |screen| {
            screen.input_text("id:search.query").ok().flatten() == Some("hi")
        })?;
        app.press_key("shift+escape")?;
        app.wait_for("text:/active=none.*search=false/")?;
        app.press_key("d")?;
        app.wait_for("text:/content=jkmpwdabc/")?;

        app.press_key("f12")?;
        app.wait_for("id:search.query")?;
        app.wait_for("text:/active=tabs\\.search.*search=true/")?;
        app.press_key("g")?;
        app.wait_until(
            "reopened search query typed",
            Duration::from_secs(5),
            |screen| {
                screen
                    .input_text("id:search.query")
                    .ok()
                    .flatten()
                    .is_some_and(|v| v.contains('g'))
            },
        )?;
        app.press_key("shift+escape")?;
        app.wait_for("text:/active=none.*search=false/")?;

        // 4. Terminal PTY receives typing on F12 when already visible and when reopened,
        // while VS Code preset leaves F12 free for editor GoToDefinition instead of jumping.
        #[cfg(feature = "terminal")]
        {
            app.press("id:inner-open-term")?;
            app.wait_for("id:terminal-surface-1")?;
            app.wait_for("text:/active=tabs\\.terminal last=tabs\\.terminal.*term=true/")?;
            app.press("id:inner-focus-editor")?;
            app.wait_for("text:/active=none last=tabs\\.terminal.*term=true/")?;

            PTY_INPUT.lock().expect("pty lock").clear();
            app.press_key("f12")?;
            app.wait_for("text:/active=tabs\\.terminal.*term=true/")?;
            app.press_key("x")?;
            app.wait_until("already-visible PTY input", Duration::from_secs(5), |_| {
                String::from_utf8_lossy(&PTY_INPUT.lock().expect("pty lock")).contains('x')
            })?;
            app.press_key("shift+escape")?;
            app.wait_for("text:/active=none.*term=false/")?;
            app.press_key("e")?;
            app.wait_for("text:/content=jkmpwdeabc/")?;

            PTY_INPUT.lock().expect("pty lock").clear();
            app.press_key("f12")?;
            app.wait_for("id:terminal-surface-1")?;
            app.wait_for("text:/active=tabs\\.terminal.*term=true/")?;
            app.press_key("y")?;
            app.wait_until("reopened PTY input", Duration::from_secs(5), |_| {
                String::from_utf8_lossy(&PTY_INPUT.lock().expect("pty lock")).contains('y')
            })?;
            app.press_key("shift+escape")?;
            app.wait_for("text:/active=none.*term=false/")?;
            app.press_key("f")?;
            app.wait_for("text:/content=jkmpwdefabc/")?;

            app.press("id:inner-preset-vscode")?;
            app.press("id:inner-focus-editor")?;
            app.press_key("f12")?;
            app.press_key("g")?;
            app.wait_for(
                "text:/active=none last=tabs\\.terminal.*term=false.*content=jkmpwdefgabc/",
            )?;

            app.press("id:inner-preset-deveco")?;
            app.press("id:inner-focus-editor")?;
            app.press_key("f12")?;
            app.wait_for("id:terminal-surface-1")?;
            app.wait_for("text:/active=tabs\\.terminal.*term=true/")?;
        }
        Ok(())
    }

    #[test]
    fn maximize_active_tool_shortcut_menus_search_and_inner_focus_preserve_layout()
    -> Result<(), String> {
        #[cfg(feature = "terminal")]
        static MAX_PTY_INPUT: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());
        #[cfg(feature = "terminal")]
        struct MaxPtyTerminalService;

        #[cfg(feature = "terminal")]
        impl open_deveco_core::TerminalService for MaxPtyTerminalService {
            fn name(&self) -> &'static str {
                "max-pty"
            }

            fn open_session(
                &self,
                _: &std::path::Path,
                _: Option<&std::path::Path>,
                _: u16,
                _: u16,
            ) -> open_deveco_core::CoreResult<u64> {
                Ok(1)
            }

            fn write_input(&self, _: u64, data: &[u8]) -> open_deveco_core::CoreResult<()> {
                MAX_PTY_INPUT
                    .lock()
                    .expect("pty lock")
                    .extend_from_slice(data);
                Ok(())
            }

            fn resize_session(&self, _: u64, _: u16, _: u16) -> open_deveco_core::CoreResult<()> {
                Ok(())
            }

            fn drain_output(&self, _: u64) -> open_deveco_core::CoreResult<Option<Vec<u8>>> {
                Ok(Some(Vec::new()))
            }

            fn close_session(&self, _: u64) -> open_deveco_core::CoreResult<()> {
                Ok(())
            }
        }

        let original = crate::services::app_services();
        let _restore = RestoreAppServices(original.clone());
        #[cfg(feature = "terminal")]
        {
            MAX_PTY_INPUT.lock().expect("pty lock").clear();
            crate::services::set_app_services(open_deveco_core::AppServices {
                terminal: std::sync::Arc::new(MaxPtyTerminalService),
                ..original
            });
        }

        #[component]
        fn WorkspaceMaximizeHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::projects::test_focus_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            crate::workbench::apply_keymap(Default::default());
            crate::workbench::bind(false);
            store::seed_sample_workspace_tree();
            crate::store::seed_plugin_editor();
            #[cfg(feature = "terminal")]
            crate::store::terminal::reset();
            store::set_ui_language(LanguageOption::En);

            let project = dock::Tool::Left(LeftToolTab::Project);
            let search = dock::Tool::Left(LeftToolTab::Search);
            let previewer = dock::Tool::Right(RightPanelTab::Previewer);
            let api_ref = dock::Tool::Right(RightPanelTab::ApiReference);
            let build = dock::Tool::Bottom(BottomTab::BuildOutput);
            #[cfg(feature = "terminal")]
            let term = dock::Tool::Bottom(BottomTab::Terminal);

            view()
                .size_full()
                .flex_col()
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(
                            text(move || {
                                #[cfg(feature = "terminal")]
                                let term_vis = term.visible();
                                #[cfg(not(feature = "terminal"))]
                                let term_vis = false;
                                format!(
                                    "edge={:?} active={} can={} max={} lw={:.0} rw={:.0} bh={:.0} ls={:.2} bs={:.2} proj={} prev={} bld={} term={} srch_unpin={} content={}",
                                    dock::maximized_edge(),
                                    dock::active_tool().map_or("none", |t| t.key()),
                                    dock::can_maximize_active_tool(),
                                    dock::is_active_tool_maximized(),
                                    dock::size(Slot::LeftTop).unwrap_or(0.),
                                    dock::size(Slot::RightTop).unwrap_or(0.),
                                    dock::size(Slot::BottomLeft).unwrap_or(0.),
                                    dock::split(Slot::LeftTop),
                                    dock::split(Slot::BottomLeft),
                                    project.visible(),
                                    previewer.visible(),
                                    build.visible(),
                                    term_vis,
                                    matches!(search.mode(), Mode::DockUnpinned),
                                    store::active_content().replace('\n', "|"),
                                )
                            })
                            .test_id("max-tool-state"),
                        )
                        .child(
                            crate::controls::secondary_button("Setup Layout", move || {
                                project.move_to(Slot::LeftTop);
                                search.move_to(Slot::LeftBottom);
                                previewer.move_to(Slot::RightTop);
                                api_ref.move_to(Slot::RightBottom);
                                build.move_to(Slot::BottomRight);
                                #[cfg(feature = "terminal")]
                                term.move_to(Slot::BottomLeft);
                                dock::resize(Slot::LeftTop, 296.);
                                dock::resize(Slot::RightTop, 328.);
                                dock::resize(Slot::BottomLeft, 204.);
                                dock::set_split(Slot::LeftTop, 0.41);
                                dock::set_split(Slot::BottomLeft, 0.44);
                                dock::set_active_tool(None);
                                crate::plugins::EditorTarget::active().focus_source();
                            })
                            .test_id("max-setup-layout"),
                        )
                        .child(
                            crate::controls::secondary_button("Focus Project", move || {
                                if !project.visible() {
                                    project.toggle();
                                }
                                dock::set_active_tool(Some(project));
                            })
                            .test_id("max-focus-project"),
                        )
                        .child(
                            crate::controls::secondary_button("Focus Search", move || {
                                if !search.visible() {
                                    search.toggle();
                                }
                                dock::set_active_tool(Some(search));
                                crate::panels::search::focus_panel();
                            })
                            .test_id("max-focus-search"),
                        )
                        .child(
                            crate::controls::secondary_button("Focus ApiRef", move || {
                                if !api_ref.visible() {
                                    api_ref.toggle();
                                }
                                dock::set_active_tool(Some(api_ref));
                                crate::store::source::reference::request_focus();
                            })
                            .test_id("max-focus-api"),
                        )
                        .child(
                            crate::controls::secondary_button("Focus Terminal", move || {
                                #[cfg(feature = "terminal")]
                                {
                                    if !term.visible() {
                                        term.toggle();
                                    }
                                    dock::set_active_tool(Some(term));
                                    crate::store::terminal::request_focus();
                                }
                            })
                            .test_id("max-focus-term"),
                        )
                        .child(
                            crate::controls::secondary_button("Focus Editor", || {
                                crate::plugins::EditorTarget::active().focus_source();
                            })
                            .test_id("max-focus-editor"),
                        )
                        .child(
                            crate::controls::secondary_button("Unpin Search", move || {
                                search.set_mode(Mode::DockUnpinned);
                                dock::set_active_tool(Some(search));
                                crate::panels::search::focus_panel();
                            })
                            .test_id("max-unpin-search"),
                        )
                        .child(
                            crate::controls::secondary_button("Undock Search", move || {
                                search.set_mode(Mode::Undock);
                            })
                            .test_id("max-undock-search"),
                        )
                        .child(
                            crate::controls::secondary_button("Override Key", || {
                                let mut keymap = open_deveco_core::KeymapSettings::default();
                                keymap
                                    .overrides
                                    .entry(open_deveco_core::KeymapPreset::DevEco)
                                    .or_default()
                                    .insert("window.maximize_tool".into(), "alt+m".into());
                                crate::workbench::apply_keymap(keymap);
                            })
                            .test_id("max-override-key"),
                        )
                        .child(
                            crate::controls::secondary_button("Dark Theme", || {
                                nsh_core::element::set_color_scheme(crate::Appearance::Dark);
                            })
                            .test_id("max-dark-theme"),
                        )
                        .child(
                            crate::controls::secondary_button("Light Theme", || {
                                nsh_core::element::set_color_scheme(crate::Appearance::Light);
                            })
                            .test_id("max-light-theme"),
                        )
                        .child(
                            crate::controls::secondary_button("Lang ZhCn", || {
                                store::set_ui_language(LanguageOption::ZhCn);
                            })
                            .test_id("max-lang-zhcn"),
                        )
                        .child(
                            crate::controls::secondary_button("Lang ZhTw", || {
                                store::set_ui_language(LanguageOption::ZhTw);
                            })
                            .test_id("max-lang-zhtw"),
                        )
                        .child(
                            crate::controls::secondary_button("Lang Ru", || {
                                store::set_ui_language(LanguageOption::Ru);
                            })
                            .test_id("max-lang-ru"),
                        )
                        .child(
                            crate::controls::secondary_button("Lang En", || {
                                store::set_ui_language(LanguageOption::En);
                            })
                            .test_id("max-lang-en"),
                        ),
                )
                .child(view().flex_1().w_full().min_h(px(0.)).child(workspace_shell()))
                .child(crate::plugins::plugin_window())
        }

        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<WorkspaceMaximizeHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1400.), px(900.));
        let mut app = Headless::start(config).expect("workspace maximize harness");

        app.wait_for("id:stripe.more")?;
        app.wait_for("id:max-setup-layout")?;
        app.press("id:max-setup-layout")?;
        app.wait_for("id:search.query")?;
        app.press("id:max-focus-editor")?;
        app.wait_for("id:workspace-editor")?;
        app.wait_for(
            "text:/edge=None active=none can=false max=false lw=296 rw=328 bh=204 ls=0\\.41 bs=0\\.44 proj=true prev=true bld=true/",
        )?;

        // 1. Editor focused -> mod+shift+' is a no-op and does not mutate editor text;
        // Main Menu -> Window -> Active Tool Window disables Maximize Tool Window and
        // Escape progressively dismisses submenus cleanly.
        app.press_key("mod+shift+'")?;
        app.press_key("k")?;
        app.wait_for("text:/edge=None active=none can=false.*content=kabc/")?;

        app.press("Main Menu")?;
        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Maximize Tool Window")?;
        app.wait_for("Requires an active tool window")?;
        app.press_key("escape")?;
        app.wait_for_gone("Maximize Tool Window", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Active Tool Window", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Window", Duration::from_secs(1))?;
        app.wait_for("text:/edge=None/")?;

        // 2. Focus Project -> Main Menu maximizes and restores Left edge preserving sizes & siblings.
        app.press("id:max-focus-project")?;
        app.wait_for("text:/active=tabs\\.project can=true max=false/")?;
        app.press("Main Menu")?;
        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Maximize Tool Window")?;
        app.wait_for("Ctrl+Shift+'")?;
        app.press("Maximize Tool Window")?;
        app.wait_for("text:/edge=Some\\(Left\\) active=tabs\\.project can=true max=true/")?;
        app.wait_for_gone("id:workspace-editor", Duration::from_secs(1))?;

        app.press("Main Menu")?;
        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Restore Tool Window")?;
        app.press("Restore Tool Window")?;
        app.wait_for("id:workspace-editor")?;
        app.wait_for(
            "text:/edge=None active=tabs\\.project can=true max=false lw=296 rw=328 bh=204 ls=0\\.41 bs=0\\.44 proj=true prev=true bld=true/",
        )?;

        // 3. Inside focused Search text field -> mod+shift+' maximizes and restores cleanly
        // without typing into id:search.query and without losing layout.
        app.press("id:max-focus-search")?;
        app.wait_for("id:search.query")?;
        app.wait_for("text:/active=tabs\\.search can=true max=false/")?;
        app.press_key("q")?;
        app.wait_until("search query typed", Duration::from_secs(5), |screen| {
            screen.input_text("id:search.query").ok().flatten() == Some("q")
        })?;
        app.press_key("mod+shift+'")?;
        app.wait_for("text:/edge=Some\\(Left\\) active=tabs\\.search can=true max=true/")?;
        assert_eq!(app.screen().input_text("id:search.query")?, Some("q"));
        app.press_key("mod+shift+'")?;
        app.wait_for("id:workspace-editor")?;
        app.wait_for(
            "text:/edge=None active=tabs\\.search.*lw=296 rw=328 bh=204 ls=0\\.41 bs=0\\.44/",
        )?;
        assert_eq!(app.screen().input_text("id:search.query")?, Some("q"));

        // 4. Inside focused Terminal PTY -> mod+shift+' maximizes and restores cleanly
        // without leaking keystrokes into PTY bytes.
        #[cfg(feature = "terminal")]
        {
            app.press("id:max-focus-term")?;
            app.wait_for("id:terminal-surface-1")?;
            app.wait_for("text:/active=tabs\\.terminal can=true max=false/")?;
            MAX_PTY_INPUT.lock().expect("pty lock").clear();
            app.press_key("mod+shift+'")?;
            app.wait_for("text:/edge=Some\\(Bottom\\) active=tabs\\.terminal can=true max=true/")?;
            app.wait_for_gone("id:workspace-editor", Duration::from_secs(1))?;
            app.press_key("mod+shift+'")?;
            app.wait_for("id:workspace-editor")?;
            app.wait_for(
                "text:/edge=None active=tabs\\.terminal.*lw=296 rw=328 bh=204 ls=0\\.41 bs=0\\.44/",
            )?;
            assert!(
                MAX_PTY_INPUT.lock().expect("pty lock").is_empty(),
                "maximize shortcut must not send raw quote bytes into PTY"
            );
            app.press_key("z")?;
            app.wait_until(
                "PTY input works after restore",
                Duration::from_secs(5),
                |_| String::from_utf8_lossy(&MAX_PTY_INPUT.lock().expect("pty lock")).contains('z'),
            )?;
        }

        // 5. Panel options menu shows shortcut and Build Options Escape cancels cleanly.
        app.wait_for("id:dock.BottomRight >> label:Build Options")?;
        app.press("id:dock.BottomRight >> label:Build Options")?;
        app.wait_for("Maximize Tool Window")?;
        app.wait_for("Ctrl+Shift+'")?;
        app.press_key("escape")?;
        app.wait_for_gone("Maximize Tool Window", Duration::from_secs(1))?;
        app.wait_for("text:/edge=None/")?;

        // 6. Find Action while Right panel (ApiReference) is active -> Escape cancels;
        // Enter maximizes and restores cleanly, including under Dark theme.
        app.press("id:max-dark-theme")?;
        app.press("id:max-focus-api")?;
        app.wait_for("id:source.query")?;
        app.wait_for("text:/active=source\\.api can=true max=false/")?;

        app.press("Main Menu")?;
        app.press("Help")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Maximize Tool Window")?;
        app.wait_for("id:workbench.result-0 >> Maximize Tool Window")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        app.wait_for("text:/edge=None/")?;

        app.press("Main Menu")?;
        app.press("Help")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Maximize Tool Window")?;
        app.wait_for("id:workbench.result-0 >> Maximize Tool Window")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        app.wait_for("text:/edge=Some\\(Right\\) active=source\\.api can=true max=true/")?;

        // Re-opening Find Action shows Restore Tool Window (and matches canonical query too).
        app.press("Main Menu")?;
        app.press("Help")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Maximize Tool Window")?;
        app.wait_for("id:workbench.result-0 >> Restore Tool Window")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        app.wait_for(
            "text:/edge=None active=source\\.api.*lw=296 rw=328 bh=204 ls=0\\.41 bs=0\\.44/",
        )?;
        app.press("id:max-light-theme")?;

        // 7. DockUnpinned maximizes & restores preserving DockUnpinned;
        // focused detached Undock tool window disables maximize and ignores mod+shift+'.
        app.press("id:max-unpin-search")?;
        app.wait_for("text:/active=tabs\\.search can=true max=false.*srch_unpin=true/")?;
        app.press_key("mod+shift+'")?;
        app.wait_for("text:/edge=Some\\(Left\\) active=tabs\\.search can=true max=true/")?;
        app.press_key("mod+shift+'")?;
        app.wait_for("text:/edge=None active=tabs\\.search.*srch_unpin=true/")?;

        app.press("id:max-undock-search")?;
        app.wait_for("id:detached-dock-tabs.search")?;
        app.wait_for("id:search.filters")?;
        app.press("id:search.filters")?;
        app.wait_for("text:/edge=None active=tabs\\.search can=false max=false/")?;
        app.press_key("mod+shift+'")?;
        app.wait_for("text:/edge=None active=tabs\\.search can=false max=false/")?;
        assert_eq!(app.screen().input_text("id:search.query")?, Some("q"));
        app.press("id:detached-dock-tabs.search")?;
        app.wait_for_gone("id:detached-dock-tabs.search", Duration::from_secs(1))?;

        // 8. Custom keymap override + all 4 locales work in live workspace menu & keyboard dispatch.
        app.press("id:max-focus-project")?;
        app.press("id:max-override-key")?;
        app.wait_for("text:/edge=None active=tabs\\.project can=true max=false/")?;
        app.press_key("alt+m")?;
        app.wait_for("text:/edge=Some\\(Left\\) active=tabs\\.project can=true max=true/")?;
        app.press_key("alt+m")?;
        app.wait_for("text:/edge=None active=tabs\\.project can=true max=false/")?;

        for (button, menu_title, window_title, active_title, label, shortcut_label) in [
            (
                "id:max-lang-zhcn",
                "主菜单",
                "窗口",
                "活动工具窗口",
                "最大化工具窗口",
                "Alt+M",
            ),
            (
                "id:max-lang-zhtw",
                "主選單",
                "視窗",
                "使用中工具視窗",
                "最大化工具視窗",
                "Alt+M",
            ),
            (
                "id:max-lang-ru",
                "Главное меню",
                "Окно",
                "Активное окно инструментов",
                "Развернуть окно инструмента",
                "Alt+M",
            ),
            (
                "id:max-lang-en",
                "Main Menu",
                "Window",
                "Active Tool Window",
                "Maximize Tool Window",
                "Alt+M",
            ),
        ] {
            app.press(button)?;
            app.press(menu_title)?;
            app.press(window_title)?;
            app.press(active_title)?;
            app.wait_for(label)?;
            app.wait_for(shortcut_label)?;
            app.press_key("escape")?;
            app.press_key("escape")?;
            app.press_key("escape")?;
            app.wait_for_gone(label, Duration::from_secs(1))?;
        }
        Ok(())
    }

    #[test]
    fn maximize_active_tool_isolates_multiple_project_windows() -> Result<(), String> {
        let holder = tempfile::tempdir().expect("tempdir");
        let root_a = holder.path().join("max-win-a");
        let root_b = holder.path().join("max-win-b");
        std::fs::create_dir_all(&root_a).expect("root_a");
        std::fs::create_dir_all(&root_b).expect("root_b");
        static MULTI_MAX_FIXTURE: std::sync::Mutex<
            Option<(std::path::PathBuf, std::path::PathBuf)>,
        > = std::sync::Mutex::new(None);
        *MULTI_MAX_FIXTURE.lock().expect("fixture lock") = Some((root_a, root_b));

        #[component]
        fn MultiWindowMaximizeHarness() -> impl IntoElement {
            let (root_a, root_b) = MULTI_MAX_FIXTURE
                .lock()
                .expect("fixture lock")
                .clone()
                .expect("fixture dirs");
            let services = crate::services::app_services();
            let svc_b = services.clone();
            view()
                .child(
                    crate::desktop_window()
                        .id("max-win-a".to_owned())
                        .title(|| "Max Win A".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                108,
                                "max-win-a",
                                root_a.clone(),
                                services.clone(),
                                crate::Appearance::Light,
                                || {
                                    let project = dock::Tool::Left(LeftToolTab::Project);
                                    dock::set_active_tool(Some(project));
                                    view()
                                        .flex_col()
                                        .child(text(move || {
                                            format!(
                                                "winA edge={:?} max={} active={}",
                                                dock::maximized_edge(),
                                                dock::is_active_tool_maximized(),
                                                dock::active_tool().map_or("none", |t| t.key()),
                                            )
                                        }))
                                        .child(
                                            crate::controls::secondary_button(
                                                "Toggle Max A",
                                                dock::toggle_maximize_active_tool,
                                            )
                                            .test_id("win-a-toggle-max"),
                                        )
                                },
                            )
                        }),
                )
                .child(
                    crate::desktop_window()
                        .id("max-win-b".to_owned())
                        .title(|| "Max Win B".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                109,
                                "max-win-b",
                                root_b.clone(),
                                svc_b.clone(),
                                crate::Appearance::Dark,
                                || {
                                    let previewer = dock::Tool::Right(RightPanelTab::Previewer);
                                    previewer.set_mode(Mode::Dock);
                                    dock::set_active_tool(Some(previewer));
                                    view()
                                        .flex_col()
                                        .child(text(move || {
                                            format!(
                                                "winB edge={:?} max={} active={}",
                                                dock::maximized_edge(),
                                                dock::is_active_tool_maximized(),
                                                dock::active_tool().map_or("none", |t| t.key()),
                                            )
                                        }))
                                        .child(
                                            crate::controls::secondary_button(
                                                "Toggle Max B",
                                                dock::toggle_maximize_active_tool,
                                            )
                                            .test_id("win-b-toggle-max"),
                                        )
                                },
                            )
                        }),
                )
        }

        let mut config = EngineConfig::new(nsh_engine::Root::of::<MultiWindowMaximizeHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).expect("multi window maximize harness");

        app.wait_for("id:max-win-a >> text:winA edge=None max=false active=tabs.project")?;
        app.wait_for("id:max-win-b >> text:winB edge=None max=false active=tabs.previewer")?;

        app.press("id:max-win-a >> id:win-a-toggle-max")?;
        app.wait_for("id:max-win-a >> text:winA edge=Some(Left) max=true active=tabs.project")?;
        app.wait_for("id:max-win-b >> text:winB edge=None max=false active=tabs.previewer")?;

        app.press("id:max-win-b >> id:win-b-toggle-max")?;
        app.wait_for("id:max-win-a >> text:winA edge=Some(Left) max=true active=tabs.project")?;
        app.wait_for("id:max-win-b >> text:winB edge=Some(Right) max=true active=tabs.previewer")?;

        app.press("id:max-win-a >> id:win-a-toggle-max")?;
        app.wait_for("id:max-win-a >> text:winA edge=None max=false active=tabs.project")?;
        app.wait_for("id:max-win-b >> text:winB edge=Some(Right) max=true active=tabs.previewer")?;
        Ok(())
    }

    #[test]
    fn move_to_menu_and_shortcuts_traverse_all_six_slots_focus_and_locales() -> Result<(), String> {
        #[component]
        fn MoveToHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::projects::test_focus_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            crate::workbench::apply_keymap(Default::default());
            crate::workbench::bind(false);
            store::seed_sample_workspace_tree();
            crate::store::seed_plugin_editor();
            store::set_ui_language(LanguageOption::En);

            let bookmarks = dock::Tool::Left(LeftToolTab::Bookmarks);
            let plugin = dock::Tool::Plugin(dock::PluginToolId::intern("demo.move"));
            let probe = signal(0u32);

            view()
                .size_full()
                .flex_col()
                .child(
                    text(move || {
                        let _ = probe.get();
                        format!(
                            "active={} bm_slot={:?} bm_vis={} bm_mode={:?} plugin_slot={:?} plugin_vis={} df={} content={}",
                            dock::active_tool().map_or("none", |t| t.key()),
                            bookmarks.slot(),
                            bookmarks.visible(),
                            bookmarks.mode(),
                            plugin.slot(),
                            plugin.visible(),
                            store::distraction_free_layout(),
                            store::active_content().replace('\n', "|"),
                        )
                    })
                    .test_id("move-to-state"),
                )
                .child(view().flex_1().w_full().min_h(px(0.)).child(workspace_shell()))
                .child(
                    view()
                        .absolute()
                        .right(px(4.))
                        .bottom(px(4.))
                        .flex_row()
                        .gap_1()
                        .child(
                            crate::controls::secondary_button("Focus Editor", || {
                                crate::plugins::EditorTarget::active().focus_source();
                            })
                            .test_id("move-focus-editor"),
                        )
                        .child(
                            crate::controls::secondary_button("Focus Bookmarks", move || {
                                if !bookmarks.visible() {
                                    bookmarks.toggle();
                                }
                                dock::set_active_tool(Some(bookmarks));
                                crate::panels::bookmarks::request_focus();
                            })
                            .test_id("move-focus-bookmarks"),
                        )
                        .child(
                            crate::controls::secondary_button("Float Bookmarks", move || {
                                bookmarks.set_mode(Mode::Float);
                                dock::set_active_tool(Some(bookmarks));
                            })
                            .test_id("move-float-bookmarks"),
                        )
                        .child(
                            crate::controls::secondary_button("Unpin Bookmarks", move || {
                                bookmarks.set_mode(Mode::DockUnpinned);
                                dock::set_active_tool(Some(bookmarks));
                                crate::panels::bookmarks::request_focus();
                            })
                            .test_id("move-unpin-bookmarks"),
                        )
                        .child(
                            crate::controls::secondary_button("Mount Plugin", move || {
                                let catalog = open_deveco_core::plugin::Catalog {
                                    extensions: vec![open_deveco_core::plugin::Extension {
                                        id: "demo.move".into(),
                                        plugin_id: "demo".into(),
                                        point: "ui.toolWindow".into(),
                                        version: 1,
                                        executable: false,
                                        config: serde_json::json!({
                                            "title": "Demo Move",
                                            "anchor": "left",
                                            "dockable": true,
                                            "text": "Demo Move Body"
                                        }),
                                    }],
                                    ..Default::default()
                                };
                                crate::plugins::dock_tools::sync_catalog(&catalog);
                                plugin.set_mode(Mode::Dock);
                                probe.update(|v| *v += 1);
                            })
                            .test_id("move-mount-plugin"),
                        )
                        .child(
                            crate::controls::secondary_button("Override Shortcut", || {
                                let mut keymap = open_deveco_core::KeymapSettings::default();
                                keymap
                                    .overrides
                                    .entry(open_deveco_core::KeymapPreset::DevEco)
                                    .or_default()
                                    .insert("window.move_to_left_bottom".into(), "alt+shift+l".into());
                                crate::workbench::apply_keymap(keymap);
                            })
                            .test_id("move-override-shortcut"),
                        )
                        .child(
                            crate::controls::secondary_button("Toggle DF", || {
                                crate::store::toggle_distraction_free();
                            })
                            .test_id("move-toggle-df"),
                        )
                        .child(
                            crate::controls::secondary_button("Theme Dark", || {
                                nsh_core::element::set_color_scheme(crate::Appearance::Dark);
                            })
                            .test_id("move-theme-dark"),
                        )
                        .child(
                            crate::controls::secondary_button("Theme Light", || {
                                nsh_core::element::set_color_scheme(crate::Appearance::Light);
                            })
                            .test_id("move-theme-light"),
                        )
                        .child(
                            crate::controls::secondary_button("Lang ZhCn", || {
                                store::set_ui_language(LanguageOption::ZhCn);
                            })
                            .test_id("move-lang-zhcn"),
                        )
                        .child(
                            crate::controls::secondary_button("Lang ZhTw", || {
                                store::set_ui_language(LanguageOption::ZhTw);
                            })
                            .test_id("move-lang-zhtw"),
                        )
                        .child(
                            crate::controls::secondary_button("Lang Ru", || {
                                store::set_ui_language(LanguageOption::Ru);
                            })
                            .test_id("move-lang-ru"),
                        )
                        .child(
                            crate::controls::secondary_button("Lang En", || {
                                store::set_ui_language(LanguageOption::En);
                            })
                            .test_id("move-lang-en"),
                        ),
                )
                .child(crate::plugins::plugin_window())
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<MoveToHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1400.), px(900.));
        let mut app = Headless::start(config).expect("move to harness");

        app.wait_for("id:stripe.more")?;

        // 1. Editor focused -> Main Menu -> Window -> Active Tool Window disables Move to,
        // and Escape progressively dismisses the menus cleanly.
        app.press("id:move-focus-editor")?;
        app.press_key("j")?;
        app.wait_for("text:/active=none.*content=jabc/")?;
        app.press("Main Menu")?;
        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Move to")?;
        assert!(!app.screen().enabled("Move to")?);
        app.press_key("escape")?;
        app.wait_for_gone("Move to", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Active Tool Window", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Window", Duration::from_secs(1))?;

        // 2. Focus Bookmarks (LeftBottom) and traverse all 6 slots via Window -> Active Tool Window -> Move to,
        // verifying the current slot item is disabled and focus stays in the moved tool (not Editor).
        app.press("id:move-focus-bookmarks")?;
        app.wait_for("id:dock.LeftBottom >> id:bookmarks.panel")?;
        app.press("id:bookmarks.list-0")?;
        app.wait_for("text:/active=tabs\\.bookmarks bm_slot=LeftBottom bm_vis=true/")?;

        for (label, current_label, expected_slot, expected_dock) in [
            (
                "Left Top",
                "Left Bottom",
                "LeftTop",
                "id:dock.LeftTop >> id:bookmarks.panel",
            ),
            (
                "Bottom Left",
                "Left Top",
                "BottomLeft",
                "id:dock.BottomLeft >> id:bookmarks.panel",
            ),
            (
                "Bottom Right",
                "Bottom Left",
                "BottomRight",
                "id:dock.BottomRight >> id:bookmarks.panel",
            ),
            (
                "Right Bottom",
                "Bottom Right",
                "RightBottom",
                "id:dock.RightBottom >> id:bookmarks.panel",
            ),
            (
                "Right Top",
                "Right Bottom",
                "RightTop",
                "id:dock.RightTop >> id:bookmarks.panel",
            ),
            (
                "Left Bottom",
                "Right Top",
                "LeftBottom",
                "id:dock.LeftBottom >> id:bookmarks.panel",
            ),
        ] {
            app.press("Main Menu")?;
            app.wait_for("Window")?;
            app.press("Window")?;
            app.wait_for("Active Tool Window")?;
            app.press("Active Tool Window")?;
            app.wait_for("Move to")?;
            app.press("Move to")?;
            app.wait_for("Left Top")?;
            assert!(
                !app.screen().enabled(current_label)?,
                "expected current location `{current_label}` to be disabled"
            );
            assert!(
                app.screen().enabled(label)?,
                "expected target location `{label}` to be enabled"
            );
            app.press(label)?;
            app.wait_for(expected_dock)?;
            app.wait_for(&format!(
                "text:/active=tabs\\.bookmarks bm_slot={expected_slot} bm_vis=true bm_mode=Dock/"
            ))?;
        }
        // Keystrokes stay in focused Bookmarks rather than leaking into Editor.
        app.press_key("z")?;
        app.press_key("escape")?;
        app.wait_for("text:/active=none/")?;
        app.press_key("k")?;
        app.wait_for("text:/content=jkabc/")?;

        // 3. Keyboard navigation + Escape cancel inside Move to leaves Bookmarks at LeftBottom.
        app.press("id:move-focus-bookmarks")?;
        app.press("id:bookmarks.list-0")?;
        app.wait_for("text:/active=tabs\\.bookmarks bm_slot=LeftBottom/")?;
        app.press("Main Menu")?;
        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.press("Move to")?;
        app.wait_for("Left Top")?;
        app.press_key("down")?;
        app.press_key("escape")?;
        app.wait_for_gone("Left Top", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Move to", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Active Tool Window", Duration::from_secs(1))?;
        app.wait_for("text:/bm_slot=LeftBottom/")?;

        // 4. Find Action supports Move to commands + Escape cancel + executing move under Dark theme.
        app.press("id:move-theme-dark")?;
        app.press("Main Menu")?;
        app.press("Help")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Move to Right Bottom")?;
        app.wait_for("id:workbench.result-0 >> Move to Right Bottom")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        app.wait_for("text:/bm_slot=LeftBottom/")?;

        app.press("Main Menu")?;
        app.press("Help")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Move to Right Bottom")?;
        app.wait_for("id:workbench.result-0 >> Move to Right Bottom")?;
        app.press_key("enter")?;
        app.wait_for("id:dock.RightBottom >> id:bookmarks.panel")?;
        app.wait_for("text:/active=tabs\\.bookmarks bm_slot=RightBottom/")?;

        // 5. Detached Float tool responds to customized Move to shortcut and docks back to LeftBottom,
        // DockUnpinned moves cleanly to Mode::Dock, and Distraction Free disables Move to shortcut.
        app.press("id:move-override-shortcut")?;
        app.press("id:move-float-bookmarks")?;
        app.wait_for("id:bookmarks.list-0")?;
        app.press("id:bookmarks.list-0")?;
        app.wait_for("text:/active=tabs\\.bookmarks bm_slot=RightBottom.*bm_mode=Float/")?;
        assert!(
            app.window_ids()?
                .iter()
                .any(|id| id.starts_with("tabs.bookmarks")),
            "expected detached Float Bookmarks in {:?}",
            app.window_ids()?
        );
        app.press_key("alt+shift+l")?;
        app.wait_for("id:dock.LeftBottom >> id:bookmarks.panel")?;
        app.wait_for("text:/active=tabs\\.bookmarks bm_slot=LeftBottom.*bm_mode=Dock/")?;
        assert_eq!(app.window_ids()?, ["main"]);

        app.press("id:move-unpin-bookmarks")?;
        app.wait_for("text:/bm_mode=DockUnpinned/")?;
        app.press("Main Menu")?;
        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.press("Move to")?;
        app.press("Bottom Right")?;
        app.wait_for("id:dock.BottomRight >> id:bookmarks.panel")?;
        app.wait_for("text:/active=tabs\\.bookmarks bm_slot=BottomRight.*bm_mode=Dock/")?;

        app.press("id:move-toggle-df")?;
        app.wait_for("text:/df=true/")?;
        app.press_key("alt+shift+l")?;
        app.wait_for("text:/bm_slot=BottomRight.*df=true/")?;
        app.press("id:move-toggle-df")?;
        app.wait_for("text:/df=false/")?;

        // 6. Plugin dock tool moves across slots via Main Menu -> Active Tool Window -> Move to.
        app.press("id:move-mount-plugin")?;
        app.wait_for("id:dock.LeftTop >> id:plugin-docked-tool-demo.move")?;
        app.wait_for("text:/active=plugin:demo\\.move.*plugin_slot=LeftTop plugin_vis=true/")?;
        app.press("Main Menu")?;
        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.press("Move to")?;
        app.press("Right Bottom")?;
        app.wait_for("id:dock.RightBottom >> id:plugin-docked-tool-demo.move")?;
        app.wait_for("text:/active=plugin:demo\\.move.*plugin_slot=RightBottom plugin_vis=true/")?;

        // 7. Localized Move to submenu renders all 6 localized slots across Dark/Light & all 4 locales.
        app.press("id:move-theme-light")?;
        for (lang_btn, menu_label, window_label, active_label, move_label, sample_slot) in [
            (
                "id:move-lang-zhcn",
                "主菜单",
                "窗口",
                "活动工具窗口",
                "移动至",
                "底部左侧",
            ),
            (
                "id:move-lang-zhtw",
                "主選單",
                "視窗",
                "使用中工具視窗",
                "移至",
                "底部左側",
            ),
            (
                "id:move-lang-ru",
                "Главное меню",
                "Окно",
                "Активное окно инструментов",
                "Переместить в",
                "Снизу слева",
            ),
            (
                "id:move-lang-en",
                "Main Menu",
                "Window",
                "Active Tool Window",
                "Move to",
                "Bottom Left",
            ),
        ] {
            app.press(lang_btn)?;
            app.press(menu_label)?;
            app.wait_for(window_label)?;
            app.press(window_label)?;
            app.wait_for(active_label)?;
            app.press(active_label)?;
            app.wait_for(move_label)?;
            app.press(move_label)?;
            app.wait_for(sample_slot)?;
            app.press_key("escape")?;
            app.wait_for_gone(sample_slot, Duration::from_secs(1))?;
            app.press_key("escape")?;
            app.wait_for_gone(move_label, Duration::from_secs(1))?;
            app.press_key("escape")?;
            app.wait_for_gone(active_label, Duration::from_secs(1))?;
            app.press_key("escape")?;
            app.wait_for_gone(window_label, Duration::from_secs(1))?;
        }
        Ok(())
    }

    #[test]
    fn move_to_isolates_projects_across_windows() -> Result<(), String> {
        let holder = tempfile::tempdir().expect("tempdir");
        let root_a = holder.path().join("move-win-a");
        let root_b = holder.path().join("move-win-b");
        std::fs::create_dir_all(&root_a).expect("root_a");
        std::fs::create_dir_all(&root_b).expect("root_b");
        static MULTI_MOVE_FIXTURE: std::sync::Mutex<
            Option<(std::path::PathBuf, std::path::PathBuf)>,
        > = std::sync::Mutex::new(None);
        *MULTI_MOVE_FIXTURE.lock().expect("fixture lock") = Some((root_a, root_b));

        #[component]
        fn MultiWindowMoveToHarness() -> impl IntoElement {
            let (root_a, root_b) = MULTI_MOVE_FIXTURE
                .lock()
                .expect("fixture lock")
                .clone()
                .expect("fixture dirs");
            let services = crate::services::app_services();
            let svc_b = services.clone();
            view()
                .child(
                    crate::desktop_window()
                        .id("move-win-a".to_owned())
                        .title(|| "Move Win A".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                110,
                                "move-win-a",
                                root_a.clone(),
                                services.clone(),
                                crate::Appearance::Light,
                                || {
                                    let run = dock::Tool::Bottom(BottomTab::Run);
                                    run.move_to(Slot::BottomLeft);
                                    dock::set_active_tool(Some(run));
                                    text(move || {
                                        format!(
                                            "winA run_slot={:?} active={} vis={}",
                                            run.slot(),
                                            dock::active_tool().map_or("none", |t| t.key()),
                                            run.visible(),
                                        )
                                    })
                                    .test_id("move-win-a-state")
                                },
                            )
                        }),
                )
                .child(
                    crate::desktop_window()
                        .id("move-win-b".to_owned())
                        .title(|| "Move Win B".to_owned())
                        .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                        .content(move || {
                            crate::projects::mount_test_panel(
                                111,
                                "move-win-b",
                                root_b.clone(),
                                svc_b.clone(),
                                crate::Appearance::Dark,
                                || {
                                    let bookmarks = dock::Tool::Left(LeftToolTab::Bookmarks);
                                    bookmarks.move_to(Slot::LeftBottom);
                                    dock::set_active_tool(Some(bookmarks));
                                    view()
                                        .flex_col()
                                        .child(text(move || {
                                            format!(
                                                "winB bm_slot={:?} active={} vis={}",
                                                bookmarks.slot(),
                                                dock::active_tool().map_or("none", |t| t.key()),
                                                bookmarks.visible(),
                                            )
                                        }))
                                        .child(
                                            crate::controls::secondary_button(
                                                "Move B BottomLeft",
                                                || dock::move_active_to(Slot::BottomLeft),
                                            )
                                            .test_id("win-b-move-bl"),
                                        )
                                        .child(
                                            crate::controls::secondary_button(
                                                "Move B RightTop",
                                                || dock::move_active_to(Slot::RightTop),
                                            )
                                            .test_id("win-b-move-rt"),
                                        )
                                },
                            )
                        }),
                )
        }

        let mut config = EngineConfig::new(nsh_engine::Root::of::<MultiWindowMoveToHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).expect("multi window move to harness");

        app.wait_for("id:move-win-a >> text:winA run_slot=BottomLeft active=tabs.run vis=true")?;
        app.wait_for(
            "id:move-win-b >> text:winB bm_slot=LeftBottom active=tabs.bookmarks vis=true",
        )?;

        app.press("id:move-win-b >> id:win-b-move-bl")?;
        app.wait_for(
            "id:move-win-b >> text:winB bm_slot=BottomLeft active=tabs.bookmarks vis=true",
        )?;
        app.wait_for("id:move-win-a >> text:winA run_slot=BottomLeft active=tabs.run vis=true")?;

        app.press("id:move-win-b >> id:win-b-move-rt")?;
        app.wait_for("id:move-win-b >> text:winB bm_slot=RightTop active=tabs.bookmarks vis=true")?;
        app.wait_for("id:move-win-a >> text:winA run_slot=BottomLeft active=tabs.run vis=true")?;
        Ok(())
    }
}
