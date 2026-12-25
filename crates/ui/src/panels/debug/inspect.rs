//! Supplemental views for the selected debugger frame.
mod memory;
use super::*;
use crate::controls::{FloatingMenuItem, show_floating_context_menu};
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

type Tab = store::InspectTab;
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
#[derive(Clone, Debug, PartialEq, Eq)]
struct MemoryRow {
    index: usize,
    address: String,
    bytes: Vec<u8>,
    hex: String,
    ascii: String,
    text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AssemblyRow {
    address: String,
    instruction: String,
    text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DisplayRow {
    Assembly(usize, AssemblyRow),
    SourceHeader(String),
    Source {
        line: u32,
        text: String,
        current: bool,
    },
}

fn memory_rows(address: &str, bytes: &[u8]) -> Vec<MemoryRow> {
    let number = address
        .strip_prefix("0x")
        .and_then(|s| u64::from_str_radix(s, 16).ok())
        .or_else(|| address.parse::<u64>().ok());
    bytes
        .chunks(16)
        .enumerate()
        .map(|(index, row)| {
            let offset = (index * 16) as u64;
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
            let text = format!("{start}   {hex:<47}    {ascii}");
            MemoryRow {
                index,
                address: start,
                bytes: row.to_vec(),
                hex,
                ascii,
                text,
            }
        })
        .collect()
}

#[cfg(test)]
fn memory_lines(address: &str, bytes: &[u8]) -> Vec<String> {
    memory_rows(address, bytes)
        .into_iter()
        .map(|row| row.text)
        .collect()
}

fn address_number(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    u64::from_str_radix(digits, 16).ok()
}

fn same_address(left: &str, right: &str) -> bool {
    address_number(left)
        .zip(address_number(right))
        .is_some_and(|(left, right)| left == right)
}

fn pointer_from_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() >= 8 {
        let mut raw = [0u8; 8];
        raw.copy_from_slice(&bytes[..8]);
        let value = u64::from_le_bytes(raw);
        if value != 0 && (value >> 48 == 0 || value >> 48 == 0xFFFF) {
            return Some(format!("0x{value:x}"));
        }
    }
    if bytes.len() >= 4 {
        let mut raw = [0u8; 4];
        raw.copy_from_slice(&bytes[..4]);
        let value = u32::from_le_bytes(raw);
        if value != 0 {
            return Some(format!("0x{value:x}"));
        }
    }
    None
}

fn copy_debug(value: String) {
    crate::store::copy_text_to_clipboard("Debugger", value);
}

fn visible_text(rows: &[String], note: &str) -> String {
    if note.is_empty() {
        rows.join("\n")
    } else {
        format!("{}\n{note}", rows.join("\n"))
    }
}

fn visible_for(
    tab: Tab,
    memory: Signal<Vec<MemoryRow>>,
    note: Signal<String>,
    assembly: Signal<Vec<AssemblyRow>>,
) -> String {
    match tab {
        Tab::Memory => visible_text(
            &memory.with(|rows| rows.iter().map(|row| row.text.clone()).collect::<Vec<_>>()),
            &note.get_untracked(),
        ),
        Tab::Assembly => visible_text(
            &assembly.with(|rows| rows.iter().map(|row| row.text.clone()).collect::<Vec<_>>()),
            "",
        ),
        _ => String::new(),
    }
}

fn copy_visible_item(visible: String) -> FloatingMenuItem {
    let disabled = visible.is_empty();
    FloatingMenuItem::action(
        Some(Lucide::Copy),
        nsh_core::t!("build_view.copy"),
        None,
        disabled,
        move || copy_debug(visible.clone()),
    )
}

fn memory_menu_items(
    row: MemoryRow,
    editor: memory::Edit,
    visible: String,
) -> Vec<FloatingMenuItem> {
    let address = row.address.clone();
    let hex = row.hex.clone();
    let ascii = row.ascii.clone();
    let bytes = row.hex.clone();
    let follow = pointer_from_bytes(&row.bytes);
    let can_follow = follow.is_some();
    let offset = row.index.saturating_mul(16);
    let visible_disabled = visible.is_empty();
    vec![
        FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("debugger.copy_address"),
            None,
            false,
            move || copy_debug(address.clone()),
        ),
        FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("debugger.copy_hex"),
            None,
            false,
            move || copy_debug(hex.clone()),
        ),
        FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("debugger.copy_ascii"),
            None,
            false,
            move || copy_debug(ascii.clone()),
        ),
        FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("debugger.copy_bytes"),
            None,
            false,
            move || copy_debug(bytes.clone()),
        ),
        FloatingMenuItem::divider(),
        FloatingMenuItem::action(
            Some(Lucide::Crosshair),
            nsh_core::t!("debugger.follow_pointer_address"),
            None,
            !can_follow,
            move || {
                if let Some(address) = follow.clone() {
                    store::open_inspect_memory(address);
                }
            },
        ),
        FloatingMenuItem::action(
            Some(Lucide::Pencil),
            nsh_core::t!("memory_editor.edit"),
            None,
            false,
            move || memory::open_at(editor, offset),
        ),
        FloatingMenuItem::divider(),
        FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("build_view.copy"),
            None,
            visible_disabled,
            move || copy_debug(visible.clone()),
        ),
    ]
}

fn assembly_menu_items(row: AssemblyRow, visible: String) -> Vec<FloatingMenuItem> {
    let address = row.address.clone();
    let instruction = row.instruction.clone();
    let toggle = row.address.clone();
    let execution = row.address.clone();
    let has_breakpoint = store::instruction_breakpoint_exists(&row.address);
    let interleaved = store::interleave_source();
    let visible_disabled = visible.is_empty();
    vec![
        FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("debugger.copy_address"),
            None,
            false,
            move || copy_debug(address.clone()),
        ),
        FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("debugger.copy_instruction"),
            None,
            false,
            move || copy_debug(instruction.clone()),
        ),
        FloatingMenuItem::divider(),
        FloatingMenuItem::toggle(
            has_breakpoint,
            Some(if has_breakpoint {
                Lucide::SquareCheck
            } else {
                Lucide::Crosshair
            }),
            nsh_core::t!("debugger.toggle_instruction_breakpoint"),
            None,
            false,
            move || store::toggle_instruction_breakpoint(&toggle),
        ),
        FloatingMenuItem::action(
            Some(Lucide::ArrowUpRight),
            nsh_core::t!("debugger.goto"),
            None,
            !paused(),
            move || store::set_execution_point_to_address(execution.clone()),
        ),
        FloatingMenuItem::toggle(
            interleaved,
            Some(if interleaved {
                Lucide::SquareCheck
            } else {
                Lucide::Square
            }),
            nsh_core::t!("debugger.interleave_source"),
            None,
            false,
            store::toggle_interleave_source,
        ),
        FloatingMenuItem::divider(),
        FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("build_view.copy"),
            None,
            visible_disabled,
            move || copy_debug(visible.clone()),
        ),
    ]
}

fn reader(tab: Tab) -> impl IntoElement {
    let page = if tab == Tab::Memory { 256 } else { 32 };
    let revision = computed(pause_revision);
    let busy = computed(|| store::inspection().pending);
    let target = computed(store::inspect_target);
    let unavailable = move || {
        revision.get().is_none() || busy.get() || target.with(|t| t.address.trim().is_empty())
    };
    let editor = signal(None::<(memory::Page, usize)>);
    let go = move |n: i64| {
        if unavailable() {
            return;
        }
        store::request_inspect_load(n);
    };
    // Read again after a step only for the address/offset the user submitted.
    // Typing a new address clears `loaded`, so unfinished input is not sent.
    let loaded = signal(None::<(u64, u64)>);
    effect(move || {
        let Some(rev) = revision.get() else {
            return;
        };
        let target = target.get();
        let Some((address, offset)) = target.loaded.clone() else {
            return;
        };
        if address != target.address || offset != target.offset || address.trim().is_empty() {
            return;
        }
        let stamp = (target.request, rev);
        if loaded.get_untracked() == Some(stamp) {
            return;
        }
        loaded.set(Some(stamp));
        load(tab, address.trim().to_owned(), offset);
    });
    let memory_signal = signal(Vec::<MemoryRow>::new());
    let assembly_signal = signal(Vec::<AssemblyRow>::new());
    let note = signal(String::new());
    let selected_row = signal(None::<usize>);
    let output = computed(store::inspection);
    effect(move || {
        let state = output.get();
        match state.response {
            Some(DebugResponse::Memory {
                address,
                bytes,
                unreadable,
            }) if tab == Tab::Memory => {
                memory_signal.set(memory_rows(&address, &bytes));
                note.set(if unreadable > 0 {
                    format!("{}: {unreadable}", nsh_core::t!("debugger.unreadable"))
                } else {
                    String::new()
                });
            }
            Some(DebugResponse::Instructions(items)) if tab == Tab::Assembly => {
                assembly_signal.set(
                    items
                        .into_iter()
                        .map(|(address, instruction)| AssemblyRow {
                            text: format!("{address}   {instruction}"),
                            address,
                            instruction,
                        })
                        .collect(),
                );
                note.set(String::new());
            }
            _ if !state.error.is_empty() => {
                memory_signal.set(Vec::new());
                assembly_signal.set(Vec::new());
                note.set(String::new());
            }
            // Keep the scroll extent while the old pause becomes invalid.
            _ => {}
        }
    });
    let empty = computed(move || match tab {
        Tab::Memory => memory_signal.with(Vec::is_empty),
        Tab::Assembly => assembly_signal.with(Vec::is_empty),
        _ => true,
    });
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
                        .value(move || target.with(|t| t.address.clone()))
                        .placeholder(tr_string("debugger.address"))
                        .on_change(move |v: &str| store::set_inspect_address(v.into()))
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
                        move || go(store::inspect_target().offset.saturating_sub(page)),
                    )
                    .test_id("debug.previous")
                    .disabled(unavailable),
                )
                .child(
                    icon_button(
                        Lucide::ChevronRight,
                        tr("lookup.next"),
                        || false,
                        move || go(store::inspect_target().offset.saturating_add(page)),
                    )
                    .test_id("debug.next")
                    .disabled(unavailable),
                )
                .child(when(
                    move || tab == Tab::Memory,
                    move || memory::button(editor),
                ))
                .child(when(
                    move || tab == Tab::Assembly,
                    move || {
                        button()
                            .test_id("debug.interleave")
                            .selected(store::interleave_source)
                            .on_press(store::toggle_interleave_source)
                            .px_2()
                            .h(px(24.))
                            .rounded(px(4.))
                            .hover(|v| v.bg(|| theme().sidebar_accent))
                            .style_when(store::interleave_source, |v| v.bg(|| theme().accent))
                            .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
                            .tooltip(crate::controls::hint_tooltip(tr(
                                "debugger.interleave_source",
                            )))
                            .child(text(tr("debugger.source_preview")).text_size(px(11.)))
                    },
                )),
        )
        .child(memory::window(editor))
        .child(when(move || empty.get(), || heading("debugger.no_memory")))
        .child(
            scroll().horizontal().flex_1().min_h(px(0.)).w_full().child(
                scroll()
                    .test_id("debug.reader")
                    .h_full()
                    .min_h(px(0.))
                    .child(
                        view()
                            .test_id("debug.contents")
                            .w_full()
                            .min_w(px(0.))
                            .flex_col()
                            .style_when(
                                move || busy.get() || revision.get().is_none(),
                                |v| v.opacity(0.55),
                            )
                            .on_context_menu(move |ev: &ContextMenuEvent| {
                                let visible =
                                    visible_for(tab, memory_signal, note, assembly_signal);
                                let items = if tab == Tab::Memory {
                                    let rows = memory_signal.get_untracked();
                                    let index = selected_row
                                        .get_untracked()
                                        .or_else(|| (!rows.is_empty()).then_some(0));
                                    index
                                        .and_then(|index| rows.get(index).cloned())
                                        .map(|row| memory_menu_items(row, editor, visible.clone()))
                                        .unwrap_or_else(|| vec![copy_visible_item(visible)])
                                } else {
                                    let rows = assembly_signal.get_untracked();
                                    let index = selected_row
                                        .get_untracked()
                                        .or_else(|| (!rows.is_empty()).then_some(0));
                                    index
                                        .and_then(|index| rows.get(index).cloned())
                                        .map(|row| assembly_menu_items(row, visible.clone()))
                                        .unwrap_or_else(|| vec![copy_visible_item(visible)])
                                };
                                show_floating_context_menu(ev.page_position, items);
                            })
                            .child(dynamic(move || {
                                let selected = selected_row.get();
                                let mut list = view().w_full().flex_col().px_2().py_1();
                                if tab == Tab::Memory {
                                    for (index, row) in memory_signal.get().into_iter().enumerate()
                                    {
                                        let menu_row = row.clone();
                                        let row_text = row.text;
                                        let row_signal = memory_signal;
                                        let note_signal = note;
                                        list = list.child(
                                            view()
                                                .test_id(&format!("debug.memory.row-{index}"))
                                                .w_full()
                                                .h(px(21.))
                                                .flex_row()
                                                .items_center()
                                                .rounded(px(2.))
                                                .cursor_pointer()
                                                .focusable(true)
                                                .focus_visible(|v| {
                                                    v.outline(px(2.)).outline_color(|| theme().ring)
                                                })
                                                .hover(|v| v.bg(|| theme().accent))
                                                .style_when(
                                                    move || selected == Some(index),
                                                    |v| v.bg(|| theme().accent),
                                                )
                                                .on_press(move |_: &PressEvent| {
                                                    selected_row.set(Some(index));
                                                })
                                                .on_context_menu(move |ev: &ContextMenuEvent| {
                                                    selected_row.set(Some(index));
                                                    let visible = visible_text(
                                                        &row_signal
                                                            .get_untracked()
                                                            .iter()
                                                            .map(|row| row.text.clone())
                                                            .collect::<Vec<_>>(),
                                                        &note_signal.get_untracked(),
                                                    );
                                                    show_floating_context_menu(
                                                        ev.page_position,
                                                        memory_menu_items(
                                                            menu_row.clone(),
                                                            editor,
                                                            visible,
                                                        ),
                                                    );
                                                })
                                                .child(
                                                    text(row_text)
                                                        .font_family("monospace")
                                                        .text_size(px(12.))
                                                        .line_height(LineHeight::Normal),
                                                ),
                                        );
                                    }
                                    if !note.with(String::is_empty) {
                                        list = list.child(
                                            text(note.get())
                                                .test_id("debug.memory.unreadable")
                                                .font_family("monospace")
                                                .text_size(px(12.))
                                                .text_color(|| theme().muted_foreground),
                                        );
                                    }
                                } else {
                                    let rows = assembly_signal.get();
                                    let interleave = store::interleave_source();
                                    let source = if interleave {
                                        store::execution_source_context(3)
                                    } else {
                                        None
                                    };
                                    let pc = store::read_debug(|s| {
                                        s.frames
                                            .iter()
                                            .find(|frame| Some(frame.id) == s.selected_frame_id)
                                            .and_then(|frame| frame.instruction_pointer.clone())
                                    })
                                    .flatten();
                                    let display = if let Some((path, frame_line, source_rows)) =
                                        source
                                    {
                                        let at = pc
                                            .as_deref()
                                            .and_then(|pc| {
                                                rows.iter()
                                                    .position(|row| same_address(&row.address, pc))
                                            })
                                            .unwrap_or(0)
                                            .min(rows.len());
                                        let name = path
                                            .file_name()
                                            .map(|name| name.to_string_lossy().into_owned())
                                            .unwrap_or_else(|| path.display().to_string());
                                        let mut inserted = vec![DisplayRow::SourceHeader(format!(
                                            "{name}:{frame_line}"
                                        ))];
                                        inserted.extend(source_rows.into_iter().map(
                                            |(line, text)| DisplayRow::Source {
                                                line,
                                                text,
                                                current: line == frame_line,
                                            },
                                        ));
                                        let mut display = Vec::new();
                                        for (index, row) in rows.into_iter().enumerate() {
                                            if index == at {
                                                display.append(&mut inserted);
                                            }
                                            display.push(DisplayRow::Assembly(index, row));
                                        }
                                        if !inserted.is_empty() {
                                            display.append(&mut inserted);
                                        }
                                        display
                                    } else {
                                        rows.into_iter()
                                            .enumerate()
                                            .map(|(index, row)| DisplayRow::Assembly(index, row))
                                            .collect()
                                    };
                                    for item in display {
                                        match item {
                                            DisplayRow::SourceHeader(label) => {
                                                list = list.child(
                                                    text(format!(
                                                        "{}  {label}",
                                                        nsh_core::t!("debugger.source_preview")
                                                    ))
                                                    .test_id("debug.source.header")
                                                    .w_full()
                                                    .px_2()
                                                    .py_1()
                                                    .text_size(px(11.))
                                                    .text_color(|| theme().muted_foreground),
                                                );
                                            }
                                            DisplayRow::Source {
                                                line,
                                                text: line_text,
                                                current,
                                            } => {
                                                list = list.child(
                                                    view()
                                                        .test_id(&format!(
                                                            "debug.source.line-{line}"
                                                        ))
                                                        .w_full()
                                                        .h(px(20.))
                                                        .px_2()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .style_when(current, |v| {
                                                            v.bg(|| {
                                                                theme().destructive.opacity(0.12)
                                                            })
                                                        })
                                                        .child(
                                                            text(format!("{line:>5}"))
                                                                .w(px(36.))
                                                                .font_family("monospace")
                                                                .text_size(px(12.))
                                                                .text_color(|| {
                                                                    theme().muted_foreground
                                                                }),
                                                        )
                                                        .child(
                                                            text(line_text)
                                                                .font_family("monospace")
                                                                .text_size(px(12.))
                                                                .text_color(move || {
                                                                    if current {
                                                                        theme().foreground
                                                                    } else {
                                                                        theme().muted_foreground
                                                                    }
                                                                }),
                                                        ),
                                                );
                                            }
                                            DisplayRow::Assembly(index, row) => {
                                                let menu_row = row.clone();
                                                let row_text = row.text;
                                                let signal = assembly_signal;
                                                list = list.child(
                                                    view()
                                                        .test_id(&format!(
                                                            "debug.assembly.row-{index}"
                                                        ))
                                                        .w_full()
                                                        .h(px(21.))
                                                        .flex_row()
                                                        .items_center()
                                                        .rounded(px(2.))
                                                        .cursor_pointer()
                                                        .focusable(true)
                                                        .focus_visible(|v| {
                                                            v.outline(px(2.))
                                                                .outline_color(|| theme().ring)
                                                        })
                                                        .hover(|v| v.bg(|| theme().accent))
                                                        .style_when(
                                                            move || selected == Some(index),
                                                            |v| v.bg(|| theme().accent),
                                                        )
                                                        .on_press(move |_: &PressEvent| {
                                                            selected_row.set(Some(index));
                                                        })
                                                        .on_context_menu(
                                                            move |ev: &ContextMenuEvent| {
                                                                selected_row.set(Some(index));
                                                                let visible = visible_text(
                                                                    &signal
                                                                        .get_untracked()
                                                                        .iter()
                                                                        .map(|row| row.text.clone())
                                                                        .collect::<Vec<_>>(),
                                                                    "",
                                                                );
                                                                show_floating_context_menu(
                                                                    ev.page_position,
                                                                    assembly_menu_items(
                                                                        menu_row.clone(),
                                                                        visible,
                                                                    ),
                                                                );
                                                            },
                                                        )
                                                        .child(
                                                            text(row_text)
                                                                .font_family("monospace")
                                                                .text_size(px(12.))
                                                                .line_height(LineHeight::Normal),
                                                        ),
                                                );
                                            }
                                        }
                                    }
                                }
                                list
                            })),
                    ),
            ),
        )
}

fn register_row(
    parent: i64,
    revision: u64,
    var: DebugVariable,
    index: usize,
    selected: Signal<Option<usize>>,
    base: store::RegisterBase,
) -> AnyElement {
    let name = var.name.clone();
    let raw_value = var.value.clone();
    let display = store::format_register_value(&raw_value, base);
    let editing = signal(false);
    let input = signal(raw_value.clone());
    let field = element_ref();
    let make_edit = move |value: String| {
        move || {
            input.set(value.clone());
            editing.set(true);
        }
    };
    let start_from_menu = make_edit(raw_value.clone());
    let start_from_double = make_edit(raw_value.clone());
    let copy_name = name.clone();
    let copy_value = display.clone();
    let mut items = vec![
        menu_action(tr("debugger.set_value"), start_from_menu).into_element(),
        menu_action(tr("debugger.copy_value"), move || {
            copy_debug(copy_value.clone());
        })
        .into_element(),
        menu_action(tr("debugger.copy_name"), move || {
            copy_debug(copy_name.clone());
        })
        .into_element(),
        menu_divider().into_element(),
    ];
    for mode in [
        store::RegisterBase::Hex,
        store::RegisterBase::Decimal,
        store::RegisterBase::Binary,
    ] {
        items.push(
            icon_menu_radio_action(
                move || store::register_base() == mode,
                tr(mode.label()),
                move || store::set_register_base(mode),
            )
            .into_element(),
        );
    }
    let row_view = row()
        .test_id(&format!("debug.register.{parent}-{name}"))
        .w_full()
        .h(px(23.))
        .px_1()
        .rounded(px(3.))
        .cursor_pointer()
        .focusable(true)
        .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
        .hover(|v| v.bg(|| theme().accent))
        .style_when(
            move || selected.get() == Some(index),
            |v| v.bg(|| theme().accent),
        )
        .on_press(move |event: &PressEvent| {
            if event.clicks >= 2 {
                start_from_double();
            } else {
                selected.set(Some(index));
            }
        })
        .child(
            text(name.clone())
                .w(px(84.))
                .truncate()
                .font_family("monospace")
                .text_size(px(12.)),
        )
        .child(when(
            move || editing.get(),
            move || {
                nsh_core::element::after_render(move || field.focus());
                let commit = move |name: String| {
                    move || {
                        let value = input.get_untracked();
                        if !value.trim().is_empty() {
                            store::set_variable(parent, revision, name.clone(), value);
                        }
                        editing.set(false);
                    }
                };
                let submit = commit(name.clone());
                let write = commit(name.clone());
                row()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        text_field()
                            .test_id("debugger.register_edit_input")
                            .element_ref(&field)
                            .flex_1()
                            .min_w(px(0.))
                            .value(move || input.get())
                            .on_change(move |value: &str| input.set(value.to_owned()))
                            .on_submit(move |_: &str| submit()),
                    )
                    .child(
                        icon_button(Lucide::Check, tr("debugger.done"), || false, write)
                            .test_id("debugger.register_edit_commit"),
                    )
                    .child(
                        icon_button(
                            Lucide::X,
                            tr("debugger.cancel"),
                            || false,
                            move || editing.set(false),
                        )
                        .test_id("debugger.register_edit_cancel"),
                    )
            },
        ))
        .child(when(
            move || !editing.get(),
            move || {
                text(display.clone())
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_family("monospace")
                    .text_size(px(12.))
                    .text_color(crate::theme::link)
            },
        ));
    with_context_menu(row_view, items).into_element()
}

fn registers() -> impl IntoElement {
    let selected = signal(None::<usize>);
    scroll().flex_1().min_h(px(0.)).child(dynamic(move || {
        let (revision, scopes, children) =
            store::read_debug(|s| (s.revision, s.scopes.clone(), s.children.clone()))
                .unwrap_or_default();
        let base = store::register_base();
        let register_scopes: Vec<_> = scopes
            .into_iter()
            .filter(|scope| scope.name.to_ascii_lowercase().contains("register"))
            .collect();
        if register_scopes.is_empty() {
            return view()
                .w_full()
                .flex_col()
                .px_2()
                .child(heading("debugger.no_registers"));
        }
        let mut toolbar = row().h(px(28.)).px_2().gap_1();
        for (mode, id, label) in [
            (
                store::RegisterBase::Hex,
                "debug.register.hex",
                "debugger.register_hex",
            ),
            (
                store::RegisterBase::Decimal,
                "debug.register.decimal",
                "debugger.register_decimal",
            ),
            (
                store::RegisterBase::Binary,
                "debug.register.binary",
                "debugger.register_binary",
            ),
        ] {
            toolbar = toolbar.child(
                button()
                    .test_id(id)
                    .selected(base == mode)
                    .on_press(move || store::set_register_base(mode))
                    .px_2()
                    .h(px(22.))
                    .rounded(px(4.))
                    .hover(|v| v.bg(|| theme().sidebar_accent))
                    .style_when(
                        move || store::register_base() == mode,
                        |v| v.bg(|| theme().accent),
                    )
                    .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
                    .child(text(tr(label)).text_size(px(11.5))),
            );
        }
        let mut list = view().w_full().flex_col().px_2().pb_2().child(toolbar);
        let mut index = 0usize;
        for scope in register_scopes {
            if let Some(variables) = children.get(&scope.variables_reference) {
                for variable in variables.iter().cloned() {
                    list = list.child(register_row(
                        scope.variables_reference,
                        revision,
                        variable,
                        index,
                        selected,
                        base,
                    ));
                    index += 1;
                }
            }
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
fn memory_address(var: &DebugVariable) -> Option<String> {
    var.memory_reference.clone().or_else(|| {
        let raw = var.value.split_whitespace().next()?;
        u64::from_str_radix(raw.strip_prefix("0x")?, 16).ok()?;
        Some(raw.to_owned())
    })
}
pub(super) fn memory_item(items: &mut Vec<AnyElement>, var: &DebugVariable, revision: u64) {
    if !store::inspect_memory_allowed(Some(revision)) {
        return;
    }
    let Some(address) = memory_address(var) else {
        return;
    };
    items.push(
        menu_action(tr("debugger.inspect_memory"), move || {
            if store::inspection().pending || !store::inspect_memory_allowed(Some(revision)) {
                return;
            }
            store::open_inspect_memory(address.clone());
        })
        .into_element(),
    );
}
pub(super) fn tools(native: bool) -> impl IntoElement {
    let current = computed(store::inspect_tab);
    effect(store::sync_inspect_session);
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
                    store::select_inspect_tab(tab);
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
                Tab::Memory | Tab::Assembly => Some(reader(tab).into_element()),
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

    #[test]
    fn memory_rows_keep_structured_columns_and_pointer_values() {
        let rows = super::memory_rows(
            "0x2000",
            &[0x00, 0x30, 0, 0, 0, 0, 0, 0, 0x41, 0x42, 0, 0, 0, 0, 0, 0],
        );
        assert_eq!(rows[0].index, 0);
        assert_eq!(rows[0].address, "0x00002000");
        assert_eq!(
            rows[0].hex,
            "00 30 00 00 00 00 00 00 41 42 00 00 00 00 00 00"
        );
        assert_eq!(rows[0].ascii, ".0......AB......");
        assert_eq!(
            super::pointer_from_bytes(&rows[0].bytes).as_deref(),
            Some("0x3000")
        );
        assert_eq!(super::pointer_from_bytes(&[0; 8]), None);
        assert!(super::same_address("0x4000", "0X4000"));
    }

    #[test]
    fn register_values_switch_hex_decimal_and_binary() {
        use crate::store::RegisterBase;
        assert_eq!(
            crate::store::format_register_value("0x2a", RegisterBase::Hex),
            "0x2a"
        );
        assert_eq!(
            crate::store::format_register_value("0x2a", RegisterBase::Decimal),
            "42"
        );
        assert_eq!(
            crate::store::format_register_value("0x2a", RegisterBase::Binary),
            "0b101010"
        );
        assert_eq!(
            crate::store::format_register_value("symbol", RegisterBase::Hex),
            "symbol"
        );
    }
}
