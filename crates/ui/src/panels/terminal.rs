//! 底部面板：PTY 交互式终端。

use std::time::Duration;

use nsh_base::{Terminal, TerminalApi, TerminalEvent, terminal, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::icon_button;
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store;

pub fn terminal_panel() -> impl IntoElement {
    let term_ref = component_ref::<Terminal>();
    let _ = store::ensure_terminal_session(80, 24);
    let _pump = set_interval(Duration::from_millis(24), move || {
        let bytes = store::drain_terminal_output();
        if !bytes.is_empty() {
            if let Some(api) = term_ref.api::<TerminalApi>() {
                api.write_bytes(&bytes);
            }
        }
    });

    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .child(
            view()
                .h(px(26.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(store::terminal_status)
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                )
                .child(icon_button(
                    Lucide::RefreshCw,
                    tr("explorer.restart_terminal"),
                    || false,
                    move || {
                        if let Some(api) = term_ref.api::<TerminalApi>() {
                            api.reset();
                        }
                        store::restart_terminal_session();
                    },
                )),
        )
        .child(
            terminal()
                .component_ref(&term_ref)
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .px_2()
                .py_1()
                .font_size(px(12.5))
                .line_height(px(17.5))
                .cursor_style(|s| s.w(px(2.0)).bg(move || theme().primary))
                .accessibility_label(tr("tabs.terminal"))
                .on_data(move |data: &SharedString| {
                    store::write_terminal_input(data.as_bytes());
                })
                .on_resize(move |ev: &TerminalEvent| {
                    if let TerminalEvent::Resize(cols, rows) = *ev {
                        store::resize_terminal(cols as u16, rows as u16);
                    }
                }),
        )
}
