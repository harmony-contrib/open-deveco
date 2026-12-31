//! One PTY per mounted Ghostty grid. Hidden grids keep their modes and history.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use nsh_base::theme;
use nsh_core::prelude::*;
use nsh_ghostty::{
    GhosttyCursorStyle, GhosttyTerminalEvent, TerminalRendererMode, ghostty_terminal,
};
use open_deveco_core::{CoreError, TerminalLaunch, TerminalService, TerminalTarget};

use super::{Dock, Surface, menu_action, menu_divider};
use crate::{
    i18n::tr,
    store,
    store::terminal::{self, Direction, Pane},
};

struct Session {
    pane_id: u64,
    generation: u64,
    service: Arc<dyn TerminalService>,
    id: Cell<Option<u64>>,
    replay: RefCell<Option<Vec<u8>>>,
    message: Signal<Option<SharedString>>,
}

impl Session {
    fn close(&self, notice: Option<SharedString>) {
        if let Some(id) = self.id.take() {
            if let Some(msg) = notice {
                terminal::mark_exited(self.pane_id, self.generation, msg);
            } else if let Err(err) = self.service.close_session(id) {
                log::warn!("Failed to close PTY #{id}: {err}");
            }
        }
    }

    fn failed(&self, err: CoreError) {
        log::error!("Terminal: {err}");
        let msg: SharedString = format!("{}: {err}", nsh_core::t!("status.pty_unavailable")).into();
        self.close(Some(msg.clone()));
        self.message.set(Some(msg));
    }

    fn resize(&self, tab: &Pane, cols: u16, rows: u16) {
        if let Some(id) = self.id.get() {
            if let Err(err) = self.service.resize_session(id, cols, rows) {
                self.failed(err);
            }
        } else if self.message.with_untracked(Option::is_none) {
            // Start with the measured grid, including on restart. A hidden
            // tab must never spawn a new shell merely because it was resized.
            let prefs = crate::store::preferences();
            let default = (!prefs.terminal_shell.is_empty())
                .then(|| std::path::Path::new(&prefs.terminal_shell));
            let tools = crate::store::current_toolchain();
            let target = match tab.device.as_deref() {
                Some(id) => TerminalTarget::Hdc(id),
                None => TerminalTarget::Local(tab.shell.as_deref().or(default)),
            };
            match self.service.open_terminal(TerminalLaunch {
                cwd: &tab.cwd,
                target,
                cols,
                rows,
                environment: &prefs.terminal_env,
                toolchain: &tools,
            }) {
                Ok(id) => {
                    self.id.set(Some(id));
                    terminal::attach_session(
                        self.pane_id,
                        self.generation,
                        id,
                        self.service.clone(),
                    );
                }
                Err(err) => self.failed(err),
            }
        }
    }

    fn send(&self, data: &SharedString) {
        if let Some(id) = self.id.get()
            && let Err(err) = self.service.write_input(id, data.as_bytes())
        {
            self.failed(err);
        }
    }

    fn pump(&self, surface: Surface) {
        let Some(api) = surface.api::<nsh_ghostty::GhosttyTerminalApi>() else {
            return;
        };
        if let Some(bytes) = self.replay.borrow_mut().take() {
            api.write_bytes(&bytes);
        }
        let Some(id) = self.id.get() else { return };
        match self.service.drain_output(id) {
            Ok(Some(bytes)) if !bytes.is_empty() => {
                terminal::record_output(self.pane_id, self.generation, &bytes);
                api.write_bytes(&bytes);
            }
            Ok(Some(_)) => {}
            Ok(None) => {
                let msg: SharedString = nsh_core::t!("terminal.exited").into();
                self.close(Some(msg.clone()));
                self.message.set(Some(msg));
            }
            Err(err) => self.failed(err),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Context {
    serial: u64,
    at: Option<(f32, f32, bool)>,
}

impl Context {
    fn show(&mut self, x: f32, y: f32, empty: bool) {
        self.serial = self.serial.wrapping_add(1);
        self.at = Some((x, y, empty));
    }

    fn close(&mut self, serial: u64) {
        // The previous popup can finish closing after a second right-click.
        if self.serial == serial {
            self.at = None;
        }
    }
}

pub(super) fn pane(tab: Pane, dock: Dock, service: Arc<dyn TerminalService>) -> impl IntoElement {
    let surface = component_ref::<nsh_ghostty::GhosttyTerminal>();
    let content = element_ref();
    let focused = signal(false);
    crate::controls::viewport::reveal_field(content);
    let id = tab.id;
    let group = tab.group;
    let cwd = tab.cwd.clone();
    let local = tab.device.is_none();
    content.on_focus_in(move || {
        if untracked(terminal::active) == Some(group) && untracked(terminal::focused) != Some(id) {
            terminal::focus(id);
        }
        focused.set(true);
    });
    content.on_focus_out(move || focused.set(false));
    effect(move || {
        if !focused.get() {
            return;
        }
        let options = KeyOptions {
            when: nsh_core::keymap::When::Always,
            for_focus: true,
            ..Default::default()
        };
        // Ghostty binds Ctrl+W on focus too. Give just the pane shortcut
        // precedence regardless of the order in which the focus effects run.
        on_key_with(
            "ctrl+w",
            KeyOptions {
                over_focused: nsh_core::keymap::OverFocused::Always,
                ..options
            },
            move |_| terminal::close_pane(),
        );
        let apple = apple_keys();
        on_key_with(
            if apple { "cmd+c" } else { "ctrl+shift+c" },
            options,
            move |_| dock.copy(),
        );
        on_key_with(
            if apple { "cmd+a" } else { "ctrl+shift+a" },
            options,
            move |_| dock.select_all(),
        );
        on_key_with(
            if apple { "cmd+f" } else { "ctrl+shift+f" },
            options,
            move |_| dock.searching.set(true),
        );
        if !apple {
            on_key_with("ctrl+shift+v", options, move |_| dock.paste());
        }
    });
    let context = signal(Context::default());
    let existing = untracked(|| terminal::session(id, tab.generation));
    let message = signal(existing.as_ref().and_then(|s| s.exited.clone()));
    let session = Rc::new(Session {
        pane_id: id,
        generation: tab.generation,
        service,
        id: Cell::new(existing.as_ref().and_then(|s| s.pty_id)),
        replay: RefCell::new(
            existing
                .map(|s| s.history)
                .filter(|bytes| !bytes.is_empty()),
        ),
        message,
    });
    let input = session.clone();
    let resize = session.clone();
    let poll = session.clone();

    let visible = computed(move || terminal::visible() && terminal::active() == Some(group));
    let active = computed(move || visible.get() && terminal::focused() == Some(id));
    effect(move || {
        let shown = active.get();
        let poll = poll.clone();
        if shown {
            dock.target.set(Some(surface));
            dock.refresh_selection();
        } else {
            context.update(|m| m.at = None);
        }
        if let Some(api) = surface.api::<nsh_ghostty::GhosttyTerminalApi>() {
            if shown {
                api.focus();
            } else {
                api.clear_search();
                api.blur();
            }
        }
        if message.with(Option::is_some) {
            return;
        }
        let period = if visible.get() { 20 } else { 160 };
        set_interval(Duration::from_millis(period), move || poll.pump(surface));
    });
    let terminal_focus = terminal::focus_request();
    effect(move || {
        if terminal_focus.get().0 && active.get() {
            terminal::clear_focus_request();
            crate::projects::after_render(move || {
                if let Some(api) = surface.api::<nsh_ghostty::GhosttyTerminalApi>() {
                    api.focus();
                }
            });
        }
    });

    view()
        .test_id("terminal-surface")
        .element_ref(&content)
        .relative()
        .flex_1()
        .w_full()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .style_when(move || !visible.get(), |s| s.hidden())
        .style_when(move || visible.get() && !active.get(), |s| s.opacity(0.82))
        .child(
            ghostty_terminal()
                .component_ref(&surface)
                .test_id(&format!("terminal-surface-{id}"))
                .renderer(TerminalRendererMode::Canvas)
                .custom_theme(crate::theme::terminal)
                .font_family(|| {
                    store::editor_pref(|p| {
                        crate::editor::typography::editor_font_family(
                            &p.editor_font,
                            &p.fallback_font,
                        )
                    })
                })
                .font_size(|| store::editor_pref(|p| px(f32::from(p.font_size))))
                .line_height(|| {
                    store::editor_pref(|p| {
                        px(f32::from(p.font_size) * f32::from(p.line_height_percent) / 100.)
                    })
                })
                .padding(px(9.0))
                .cursor_style(GhosttyCursorStyle::Bar)
                .cursor_blink(true)
                .clipboard_write(false)
                .auto_detect_links(local)
                .on_hyperlink_click(move |target: &SharedString| {
                    if local {
                        let pwd = surface
                            .api::<nsh_ghostty::GhosttyTerminalApi>()
                            .map(|a| a.pwd())
                            .unwrap_or_default();
                        super::links::open(target, &cwd, &pwd);
                    }
                })
                .accessibility_label(tr("tabs.terminal"))
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .on_data(move |data: &SharedString| input.send(data))
                .on_selection_change(move |_: &SharedString| {
                    if active.get_untracked() {
                        dock.refresh_selection();
                    }
                })
                .on_context_menu(move |event: &GhosttyTerminalEvent| {
                    // Ghostty keeps mouse events requested by a TUI. A forwarded
                    // click carries coordinates relative to this grid.
                    if let GhosttyTerminalEvent::ContextMenu(x, y, selection) = event {
                        terminal::focus(id);
                        context.update(|m| m.show(*x, *y, selection.is_empty()));
                    }
                })
                .on_resize(move |event: &GhosttyTerminalEvent| {
                    if let GhosttyTerminalEvent::Resize(cols, rows) = *event {
                        let initial = resize.id.get().is_none();
                        if !visible.get_untracked() || cols == 0 || rows == 0 {
                            return;
                        }
                        resize.resize(&tab, cols as u16, rows as u16);
                        if initial
                            && active.get_untracked()
                            && let Some(api) = surface.api::<nsh_ghostty::GhosttyTerminalApi>()
                        {
                            api.focus();
                        }
                    }
                }),
        )
        .child(context_menu(context, dock))
        .child(when(
            move || message.with(Option::is_some),
            move || {
                view().w_full().px_2p5().py_1().bg(|| theme().muted).child(
                    text(move || message.get().unwrap_or_default())
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                )
            },
        ))
}

fn context_menu(context: Signal<Context>, dock: Dock) -> impl IntoElement {
    each(
        move || {
            context.with(|m| {
                m.at.map(|at| (m.serial, at))
                    .into_iter()
                    .collect::<Vec<_>>()
            })
        },
        |(serial, _)| *serial,
        move |item, _| {
            let (serial, (x, y, empty)) = item.get_untracked();
            view().absolute().left(px(x)).top(px(y)).child(
                crate::controls::popup_menu()
                    .default_open(true)
                    // NSH's default consumes an outside secondary press before
                    // it can reach Ghostty. Let it through while still closing
                    // the old menu for Escape and every outside press.
                    .close_on_press_outside(false)
                    .on_cancel(move || context.update(|m| m.close(serial)))
                    .on_close(move || context.update(|m| m.close(serial)))
                    .trigger(view().w(px(1.)).h(px(1.)))
                    .child(
                        menu_action(tr("terminal.copy"), move || dock.copy())
                            .test_id("terminal-copy")
                            .disabled(empty),
                    )
                    .child(menu_action(tr("terminal.paste"), move || dock.paste()))
                    .child(menu_action(tr("terminal.select_all"), move || {
                        dock.select_all()
                    }))
                    .child(menu_divider())
                    .child(menu_action(tr("terminal.find"), move || {
                        dock.searching.set(true)
                    }))
                    .child(menu_divider())
                    .child(menu_action(tr("terminal.split_right"), || {
                        terminal::split(Direction::Right)
                    }))
                    .child(menu_action(tr("terminal.split_down"), || {
                        terminal::split(Direction::Down)
                    }))
                    .child(menu_action(tr("terminal.close_pane"), terminal::close_pane)),
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_close_does_not_clear_a_replacement_menu() {
        let mut context = Context::default();
        context.show(40., 20., true);
        let previous = context.serial;
        context.show(260., 130., false);
        context.close(previous);
        assert_eq!(context.at, Some((260., 130., false)));
    }

    #[component]
    fn ContextPanel() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let dock = Dock {
            target: signal(None),
            searching: signal(false),
            focus: signal(false),
            selection_rev: signal(0),
        };
        let context = signal(Context::default());
        let point = move |id: &'static str, x: f32, y: f32, empty: bool| {
            view()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(60.))
                .h(px(36.))
                .test_id(id)
                .on_press(|| {})
                .on_context_menu(move |event: &ContextMenuEvent| {
                    let at = event.page_position;
                    context.update(|m| m.show(at.x.0, at.y.0, empty));
                })
        };
        view()
            .size_full()
            .relative()
            .child(point("first", 10., 10., true))
            .child(point("second", 450., 130., false))
            .child(context_menu(context, dock))
    }

    #[test]
    fn a_second_context_event_moves_the_menu_and_updates_copy() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ContextPanel>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(920.), px(680.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let copy = "id:terminal-copy";
        ui.wait_for("id:first")?;
        ui.right_click("id:first")?;
        ui.wait_for(copy)?;
        assert!(!ui.screen().enabled(copy)?);
        let first = ui.screen().layout(copy)?.unwrap().bounds.origin;
        ui.right_click("id:second")?;
        ui.wait_for(copy)?;
        assert!(ui.screen().enabled(copy)?);
        let second = ui.screen().layout(copy)?.unwrap().bounds.origin;
        assert!(second.x > first.x && second.y > first.y);
        ui.press("id:first")?;
        ui.wait_for_gone(copy, Duration::from_secs(1))?;
        ui.right_click("id:second")?;
        ui.wait_for(copy)?;
        ui.press_key("escape")?;
        ui.wait_for_gone(copy, Duration::from_secs(1))
    }
}
