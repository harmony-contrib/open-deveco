//! One PTY per mounted Ghostty grid. Hidden grids keep their modes and history.
use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use nsh_base::theme;
use nsh_core::prelude::*;
use nsh_ghostty::{
    GhosttyCursorStyle, GhosttyTerminalEvent, TerminalRendererMode, ghostty_terminal,
};
use open_deveco_core::{CoreError, TerminalLaunch, TerminalService, TerminalTarget};

use super::{Dock, Surface, menu_action, menu_divider};
use crate::{
    i18n::tr,
    store::terminal::{self, Direction, Pane},
};

struct Session {
    service: Arc<dyn TerminalService>,
    id: Cell<Option<u64>>,
    message: Signal<Option<SharedString>>,
}

impl Session {
    fn close(&self) {
        if let Some(id) = self.id.take()
            && let Err(err) = self.service.close_session(id)
        {
            log::warn!("Failed to close PTY #{id}: {err}");
        }
    }

    fn failed(&self, err: CoreError) {
        log::error!("Terminal: {err}");
        self.close();
        self.message.set(Some(
            format!("{}: {err}", nsh_core::t!("status.pty_unavailable")).into(),
        ));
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
                Ok(id) => self.id.set(Some(id)),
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
        let Some(id) = self.id.get() else { return };
        let Some(api) = surface.api::<nsh_ghostty::GhosttyTerminalApi>() else {
            return;
        };
        match self.service.drain_output(id) {
            Ok(Some(bytes)) if !bytes.is_empty() => api.write_bytes(&bytes),
            Ok(Some(_)) => {}
            Ok(None) => {
                self.close();
                self.message
                    .set(Some(nsh_core::t!("terminal.exited").into()));
            }
            Err(err) => self.failed(err),
        }
    }
}

fn palette() -> SharedString {
    let colors = theme();
    let background = color(colors.background);
    // Keep all ANSI slots legible on the active editor surface. TrueColor
    // output and the 240 extended xterm colors retain their original values.
    let ansi = if background.luminance() < 0.35 {
        [
            "#202124", "#f07178", "#83c785", "#e5c07b", "#70a5f9", "#c792ea", "#55b9bc", "#c2c6cf",
            "#878d99", "#ff9197", "#a0dc9d", "#f7d995", "#97c1ff", "#dfb0fa", "#85d9dc", "#ffffff",
        ]
    } else {
        [
            "#1e1f22", "#b72836", "#237338", "#875400", "#205ec4", "#8b399d", "#00696e", "#666a70",
            "#565c66", "#d12d41", "#268340", "#9c6507", "#286bd6", "#a342b8", "#06787b", "#474b54",
        ]
    };
    serde_json::json!({
        "palette": ansi,
        "background": background.to_hex(),
        "foreground": color(colors.foreground).to_hex(),
        "cursor": color(colors.ring).to_hex(),
        "selectionBackground": color(colors.sidebar_primary).to_hex(),
        "selectionForeground": color(colors.sidebar_primary_foreground).to_hex(),
    })
    .to_string()
    .into()
}

pub(super) fn pane(tab: Pane, dock: Dock, service: Arc<dyn TerminalService>) -> impl IntoElement {
    let surface = component_ref::<nsh_ghostty::GhosttyTerminal>();
    let content = element_ref();
    let focused = signal(false);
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
        // Ghostty binds Ctrl+W to the PTY when its input gains focus. NSH
        // resolves the most recent binding first. Install the pane action
        // after that focus update, still owned by this focus effect.
        let owner = nsh_core::element::Owner::current();
        nsh_core::element::after_render(move || {
            if owner.is_live() && focused.get_untracked() {
                owner.run(|| on_key_with("ctrl+w", options, move |_| terminal::close_pane()));
            }
        });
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
    let context = signal(None);
    let message = signal(None);
    let session = Rc::new(Session {
        service,
        id: Cell::new(None),
        message,
    });
    let input = session.clone();
    let resize = session.clone();
    let poll = session.clone();
    cleanup(move || session.close());

    let visible = computed(move || terminal::visible() && terminal::active() == Some(group));
    let active = computed(move || visible.get() && terminal::focused() == Some(id));
    effect(move || {
        let shown = active.get();
        let poll = poll.clone();
        if shown {
            dock.target.set(Some(surface));
        } else {
            context.set(None);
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

    view()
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
                .custom_theme(palette)
                .font_size(px(13.0))
                .line_height(px(18.0))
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
                .on_context_menu(move |event: &GhosttyTerminalEvent| {
                    // Ghostty keeps mouse events requested by a TUI. A forwarded
                    // click carries coordinates relative to this grid.
                    if let GhosttyTerminalEvent::ContextMenu(x, y, selection) = event {
                        terminal::focus(id);
                        context.set(Some((*x, *y, selection.is_empty())));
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
        .child(when(
            move || context.with(Option::is_some),
            move || {
                let (x, y, empty) = context.get_untracked().unwrap();
                view().absolute().left(px(x)).top(px(y)).child(
                    crate::controls::popup_menu()
                        .default_open(true)
                        .on_close(move || context.set(None))
                        .trigger(view().w(px(1.)).h(px(1.)))
                        .child(
                            menu_action(tr("terminal.copy"), move || dock.copy()).disabled(empty),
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
        ))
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
