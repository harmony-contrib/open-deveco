//! Supplemental views for the selected debugger frame.
use super::*;
use open_deveco_core::{DebugBackendKind, DebugCommand, DebugResponse, WatchAccess};

pub(super) fn native() -> bool {
    store::read_debug(|s| {
        s.backend == DebugBackendKind::LldbDap && matches!(s.status, Status::Paused { .. })
    })
    .unwrap_or_default()
}
pub(super) fn has_tools() -> bool {
    native() || store::can_watch_data()
}
fn watch_label(access: WatchAccess) -> &'static str {
    match access {
        WatchAccess::Read => "debugger.watch_read",
        WatchAccess::Write => "debugger.watch_write",
        WatchAccess::ReadWrite => "debugger.watch_both",
    }
}
pub(super) fn watch_items(items: &mut Vec<AnyElement>, name: &str, parent: i64, revision: u64) {
    if !paused() {
        return;
    }
    if !store::can_watch_data() {
        items.push(
            menu_action(tr("debug_capabilities.no_data"), || {})
                .disabled(true)
                .into_element(),
        );
        return;
    }
    for access in [
        WatchAccess::Write,
        WatchAccess::Read,
        WatchAccess::ReadWrite,
    ] {
        let name = name.to_owned();
        items.push(
            menu_action(tr(watch_label(access)), move || {
                if store::read_debug(|s| s.revision) == Some(revision) {
                    store::inspect(DebugCommand::Watch {
                        parent,
                        name: name.clone(),
                        access,
                    });
                }
            })
            .into_element(),
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Variables,
    Memory,
    Assembly,
    Registers,
    Watchpoints,
}
impl Tab {
    fn label(self) -> &'static str {
        match self {
            Self::Variables => "debugger.variables",
            Self::Memory => "debugger.memory",
            Self::Assembly => "debugger.disassembly",
            Self::Registers => "debugger.registers",
            Self::Watchpoints => "debugger.watchpoints",
        }
    }
}
fn program_counter() -> String {
    store::read_debug(|s| {
        s.frames
            .iter()
            .find(|f| Some(f.id) == s.selected_frame_id)
            .and_then(|f| f.instruction_pointer.clone())
    })
    .flatten()
    .unwrap_or_default()
}
fn load(tab: Tab, address: String, offset: i64) {
    if address.trim().is_empty() {
        return;
    }
    let address = address.trim().to_owned();
    store::inspect(if tab == Tab::Memory {
        DebugCommand::ReadMemory {
            address,
            offset,
            count: 256,
        }
    } else {
        DebugCommand::Disassemble {
            address,
            offset,
            count: 32,
        }
    });
}
fn memory_lines(address: &str, bytes: &[u8]) -> Vec<String> {
    let number = address
        .strip_prefix("0x")
        .and_then(|s| u64::from_str_radix(s, 16).ok())
        .or_else(|| address.parse::<u64>().ok());
    bytes
        .chunks(16)
        .enumerate()
        .map(|(idx, row)| {
            let offset = (idx * 16) as u64;
            let start = number
                .and_then(|n| n.checked_add(offset))
                .map_or_else(|| format!("{address}+{offset}"), |n| format!("0x{n:08X}"));
            let hex = row
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ");
            let ascii = row
                .iter()
                .map(|b| {
                    if b.is_ascii_graphic() {
                        *b as char
                    } else {
                        '.'
                    }
                })
                .collect::<String>();
            format!("{start}   {hex:<47}    {ascii}")
        })
        .collect()
}
fn reader(tab: Tab, address: Signal<String>, offset: Signal<i64>) -> impl IntoElement {
    let page = if tab == Tab::Memory { 256 } else { 32 };
    let go = move |n: i64| {
        if store::inspection().pending {
            return;
        }
        offset.set(n);
        load(tab, address.get_untracked(), n);
    };
    pane()
        .child(
            row()
                .w_full()
                .h(px(30.))
                .px_2()
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(0.))
                        .test_id("debug.address")
                        .value(move || address.get())
                        .placeholder(tr_string("debugger.address"))
                        .on_change(move |v: &str| address.set(v.into()))
                        .on_submit(move |_: &str| go(0)),
                )
                .child(
                    secondary_button(tr("debugger.load"), move || go(0))
                        .disabled(move || address.get().is_empty() || store::inspection().pending),
                )
                .child(icon_button(
                    Lucide::ChevronLeft,
                    tr("lookup.prev"),
                    || false,
                    move || go(offset.get_untracked().saturating_sub(page)),
                ))
                .child(icon_button(
                    Lucide::ChevronRight,
                    tr("lookup.next"),
                    || false,
                    move || go(offset.get_untracked().saturating_add(page)),
                )),
        )
        .child(scroll().flex_1().min_h(px(0.)).child(dynamic(move || {
            let mut list = view().flex_col().px_2();
            let lines = match store::inspection().response {
                Some(DebugResponse::Memory {
                    address,
                    bytes,
                    unreadable,
                }) if tab == Tab::Memory => {
                    let mut out = memory_lines(&address, &bytes);
                    if unreadable > 0 {
                        out.push(format!(
                            "{}: {unreadable}",
                            nsh_core::t!("debugger.unreadable")
                        ));
                    }
                    out
                }
                Some(DebugResponse::Instructions(lines)) if tab == Tab::Assembly => lines
                    .into_iter()
                    .map(|(addr, text)| format!("{addr}   {text}"))
                    .collect(),
                _ => vec![],
            };
            for label in lines {
                list = list.child(
                    text(label)
                        .text_size(px(12.))
                        .line_height(LineHeight::Normal),
                );
            }
            list
        })))
}
fn registers() -> impl IntoElement {
    scroll().flex_1().min_h(px(0.)).child(dynamic(|| {
        let mut list = view().flex_col().px_2();
        let (revision, scopes) =
            store::read_debug(|s| (s.revision, s.scopes.clone())).unwrap_or_default();
        let mut found = false;
        for scope in scopes
            .into_iter()
            .filter(|s| s.name.to_ascii_lowercase().contains("register"))
        {
            found = true;
            list = list.child(children(scope.variables_reference, revision, 0));
        }
        if !found {
            list = list.child(heading("debugger.no_registers"));
        }
        list
    }))
}
fn watchpoints() -> impl IntoElement {
    scroll().flex_1().min_h(px(0.)).child(dynamic(|| {
        let mut list = view().flex_col().px_2();
        if !store::can_watch_data() {
            return list.child(heading("debug_capabilities.no_data"));
        }
        let watches = store::read_debug(|s| s.data_breakpoints.clone()).unwrap_or_default();
        if watches.is_empty() {
            list = list.child(heading("debugger.watch_hint"));
        }
        for point in watches {
            list = list.child(
                row()
                    .h(px(23.))
                    .child(text(point.name).text_size(px(12.)))
                    .child(heading(watch_label(point.access)))
                    .child(icon_button(
                        Lucide::Minus,
                        tr("debugger.remove"),
                        || false,
                        move || store::inspect(DebugCommand::RemoveWatch(point.data_id.clone())),
                    )),
            );
        }
        list
    }))
}
#[derive(Clone, Copy)]
struct Reader {
    current: Signal<Tab>,
    address: Signal<String>,
    offset: Signal<i64>,
}
pub(super) fn memory_item(items: &mut Vec<AnyElement>, var: &DebugVariable, revision: u64) {
    if !native() {
        return;
    }
    let Some(reader) = use_context::<Reader>() else {
        return;
    };
    let Some(address) = var.memory_reference.clone().or_else(|| {
        let raw = var.value.split_whitespace().next()?;
        u64::from_str_radix(raw.strip_prefix("0x")?, 16).ok()?;
        Some(raw.to_owned())
    }) else {
        return;
    };
    items.push(
        menu_action(tr("debugger.inspect_memory"), move || {
            if store::inspection().pending || store::read_debug(|s| s.revision) != Some(revision) {
                return;
            }
            store::dismiss_inspection();
            reader.current.set(Tab::Memory);
            reader.address.set(address.clone());
            reader.offset.set(0);
            load(Tab::Memory, address.clone(), 0);
        })
        .into_element(),
    );
}
pub(super) fn tools() -> impl IntoElement {
    let current = signal(Tab::Variables);
    let address = signal(String::new());
    let offset = signal(0i64);
    provide_context(Reader {
        current,
        address,
        offset,
    });
    let mut tabs = row().h(px(28.)).px_1();
    for tab in [
        Tab::Variables,
        Tab::Memory,
        Tab::Assembly,
        Tab::Registers,
        Tab::Watchpoints,
    ] {
        if !native() && !matches!(tab, Tab::Variables | Tab::Watchpoints) {
            continue;
        }
        tabs = tabs.child(
            button()
                .disabled(move || tab == Tab::Watchpoints && !store::can_watch_data())
                .tooltip(crate::controls::hint_tooltip_dynamic_key(move || {
                    if tab == Tab::Watchpoints && !store::can_watch_data() {
                        "debug_capabilities.no_data"
                    } else {
                        tab.label()
                    }
                }))
                .px_2()
                .h(px(23.))
                .justify_center()
                .rounded(px(4.))
                .hover(|v| v.bg(|| theme().sidebar_accent))
                .style_when(move || current.get() == tab, |v| v.bg(|| theme().accent))
                .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(move || {
                    if store::inspection().pending {
                        return;
                    }
                    current.set(tab);
                    store::dismiss_inspection();
                    if matches!(tab, Tab::Memory | Tab::Assembly) {
                        address.set(program_counter());
                        offset.set(0);
                        load(tab, address.get_untracked(), 0)
                    }
                })
                .child(text(tr(tab.label())).text_size(px(12.))),
        );
    }
    pane()
        .child(tabs)
        .child(dynamic(move || match current.get() {
            Tab::Variables => view()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(
                    h_resizable()
                        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                        .child(resizable_panel().min_size(px(162.)).child(variables()))
                        .child(resizable_panel().min_size(px(144.)).child(watches())),
                )
                .into_element(),
            Tab::Memory | Tab::Assembly => reader(current.get(), address, offset).into_element(),
            Tab::Registers => registers().into_element(),
            Tab::Watchpoints => watchpoints().into_element(),
        }))
}

pub(super) fn choices() -> impl IntoElement {
    dynamic(|| {
        let state = store::inspection();
        let mut line = row().px_2();
        if !state.error.is_empty() {
            line = line.child(
                text(state.error)
                    .text_size(px(12.))
                    .text_color(|| theme().destructive),
            );
        } else if let Some(DebugResponse::StepTargets(items)) = state.response {
            line = line.child(heading(if items.is_empty() {
                "debug_capabilities.empty_line"
            } else {
                "debugger.smart"
            }));
            for item in items {
                line = line.child(
                    button()
                        .px_2()
                        .h(px(24.))
                        .hover(|v| v.bg(|| theme().accent))
                        .on_press(move || store::inspect(DebugCommand::StepInto(item.id)))
                        .child(text(item.label).truncate().text_size(px(12.))),
                );
            }
        } else {
            return view();
        }
        line.child(secondary_button(
            tr("modals.cancel"),
            store::dismiss_inspection,
        ))
    })
}
#[cfg(test)]
mod tests {
    #[test]
    fn memory_rows_preserve_addresses_hex_and_non_printable_bytes() {
        let lines = super::memory_lines("0x1000", &[vec![65, 0], vec![255; 15]].concat());
        assert!(lines[0].starts_with("0x00001000   41 00 FF"));
        assert!(lines[1].starts_with("0x00001010   FF"));
    }
}
