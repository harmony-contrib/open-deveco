//! Supplemental views for the selected debugger frame.
mod memory;
use super::*;
use open_deveco_core::{DebugBackendKind, DebugCommand, DebugResponse, WatchAccess};

pub(super) fn session() -> Option<(String, bool)> {
    store::read_debug(|s| {
        let native = s.backend == DebugBackendKind::LldbDap;
        (matches!(
            s.status,
            Status::Starting | Status::Paused { .. } | Status::Running
        ) && (native || s.capabilities.supports_data_breakpoints))
            .then(|| (s.session_id.clone(), native))
    })
    .flatten()
}

// Core dumps can be inspected while paused even though Resume is disabled.
fn pause_revision() -> Option<u64> {
    store::read_debug(|s| {
        (s.backend == DebugBackendKind::LldbDap
            && matches!(s.status, Status::Paused { .. })
            && s.active_thread_id.is_some()
            && s.selected_frame_id.is_some())
        .then_some(s.revision)
    })
    .flatten()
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
    let revision = computed(pause_revision);
    let busy = computed(|| store::inspection().pending);
    let unavailable =
        move || revision.get().is_none() || busy.get() || address.with(|v| v.trim().is_empty());
    let loaded = signal(Some(address.get_untracked()));
    let editor = signal(None::<memory::Page>);
    let go = move |n: i64| {
        if unavailable() {
            return;
        }
        let location = address.get_untracked();
        loaded.set(Some(location.clone()));
        offset.set(n);
        load(tab, location, n);
    };
    // Read again after a step only if the field still describes the range
    // the user requested. Never submit an unfinished address while typing.
    effect(move || {
        if revision.get().is_some() {
            untracked(|| {
                if loaded.get().as_ref() == Some(&address.get_untracked()) {
                    go(offset.get_untracked());
                }
            });
        }
    });
    let lines = signal(String::new());
    let output = computed(store::inspection);
    effect(move || {
        let state = output.get();
        let text = match state.response {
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
                out.join("\n")
            }
            Some(DebugResponse::Instructions(items)) if tab == Tab::Assembly => items
                .into_iter()
                .map(|(addr, op)| format!("{addr}   {op}"))
                .collect::<Vec<_>>()
                .join("\n"),
            _ if !state.error.is_empty() => String::new(),
            // Keep the scroll extent while the old pause becomes invalid.
            _ => return,
        };
        lines.set(text);
    });
    let selection = console::selection::Selection::new();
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
                        .on_change(move |v: &str| {
                            loaded.set(None);
                            address.set(v.into());
                            offset.set(0);
                        })
                        .on_submit(move |_: &str| go(0)),
                )
                .child(
                    secondary_button(tr("debugger.load"), move || go(0))
                        .test_id("debug.read")
                        .disabled(unavailable),
                )
                .child(
                    icon_button(
                        Lucide::ChevronLeft,
                        tr("lookup.prev"),
                        || false,
                        move || go(offset.get_untracked().saturating_sub(page)),
                    )
                    .test_id("debug.previous")
                    .disabled(unavailable),
                )
                .child(
                    icon_button(
                        Lucide::ChevronRight,
                        tr("lookup.next"),
                        || false,
                        move || go(offset.get_untracked().saturating_add(page)),
                    )
                    .test_id("debug.next")
                    .disabled(unavailable),
                )
                .child(when(
                    move || tab == Tab::Memory,
                    move || memory::button(editor, loaded),
                )),
        )
        .child(memory::window(editor, loaded))
        .child(when(
            move || lines.with(String::is_empty),
            || heading("debugger.no_memory"),
        ))
        .child(
            scroll().horizontal().flex_1().min_h(px(0.)).w_full().child(
                scroll()
                    .test_id("debug.reader")
                    .h_full()
                    .min_h(px(0.))
                    .child(
                        selection
                            .area(view().px_2().flex_col())
                            .on_context_menu(
                                selection.menu("build_view.copy", move || lines.get_untracked()),
                            )
                            .style_when(
                                move || busy.get() || revision.get().is_none(),
                                |v| v.opacity(0.55),
                            )
                            .child(
                                text(move || lines.get())
                                    .test_id("debug.contents")
                                    .font_family("monospace")
                                    .text_size(px(12.))
                                    .line_height(LineHeight::Normal),
                            ),
                    ),
            ),
        )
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
    if pause_revision().is_none() {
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
            if store::inspection().pending || pause_revision() != Some(revision) {
                return;
            }
            store::dismiss_inspection();
            reader.address.set(address.clone());
            reader.offset.set(0);
            reader.current.set(Tab::Memory);
        })
        .into_element(),
    );
}
pub(super) fn tools(native: bool) -> impl IntoElement {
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
        if !native && !matches!(tab, Tab::Variables | Tab::Watchpoints) {
            continue;
        }
        tabs = tabs.child(
            button()
                .test_id(tab.label())
                .selected(move || current.get() == tab)
                .flex_shrink_0()
                .disabled(move || {
                    store::inspection().pending
                        || (tab == Tab::Watchpoints && !store::can_watch_data())
                })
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
                    if current.get_untracked() == tab || store::inspection().pending {
                        return;
                    }
                    current.set(tab);
                    store::dismiss_inspection();
                    if matches!(tab, Tab::Memory | Tab::Assembly) {
                        address.set(program_counter());
                        offset.set(0);
                    }
                })
                .child(text(tr(tab.label())).text_size(px(12.))),
        );
    }
    pane()
        .child(
            scroll()
                .horizontal()
                .test_id("debug.tabs")
                .w_full()
                .h(px(28.))
                .flex_shrink_0()
                .child(tabs),
        )
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .style_when(move || current.get() != Tab::Variables, |s| s.hidden())
                .child(
                    h_resizable()
                        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                        .child(resizable_panel().min_size(px(130.)).child(variables()))
                        .child(resizable_panel().min_size(px(110.)).child(watches())),
                ),
        )
        .child(dynamic(move || {
            let tab = current.get();
            untracked(|| match tab {
                Tab::Variables => None,
                Tab::Memory | Tab::Assembly => Some(reader(tab, address, offset).into_element()),
                Tab::Registers => Some(registers().into_element()),
                Tab::Watchpoints => Some(watchpoints().into_element()),
            })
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
