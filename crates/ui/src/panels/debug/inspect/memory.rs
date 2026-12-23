//! An editable range is always a successful read from a specific live pause.
use super::*;
use crate::controls::{option_checkbox, primary_button, viewport};
use nsh_core::desktop::WindowKind;
use open_deveco_core::DebugSessionSnapshot;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Page {
    session: String,
    revision: u64,
    address: String,
    bytes: Vec<u8>,
}

fn writable(s: &DebugSessionSnapshot) -> bool {
    s.backend == DebugBackendKind::LldbDap
        && !s.offline
        && s.capabilities.supports_write_memory
        && matches!(s.status, Status::Paused { .. })
        && s.active_thread_id.is_some()
        && s.selected_frame_id.is_some()
}

fn current() -> Option<Page> {
    // An edited address has no corresponding result until a new read succeeds.
    let target = store::inspect_target();
    let (address, offset) = target.loaded?;
    if address != target.address || offset != target.offset {
        return None;
    }
    let (session, revision) =
        store::read_debug(|s| writable(s).then(|| (s.session_id.clone(), s.revision))).flatten()?;
    let inspection = store::inspection();
    if inspection.pending || !inspection.error.is_empty() {
        return None;
    }
    let DebugResponse::Memory { address, bytes, .. } = inspection.response? else {
        return None;
    };
    if bytes.is_empty() || address.trim().is_empty() {
        return None;
    }
    Some(Page {
        session,
        revision,
        address,
        bytes,
    })
}

pub(super) type Edit = Signal<Option<(Page, usize)>>;

pub(super) fn open_at(editor: Edit, offset: usize) {
    if let Some(page) = current() {
        editor.set(Some((page, offset)));
    }
}

pub(super) fn button(editor: Edit) -> impl IntoElement {
    icon_button(
        Lucide::Pencil,
        tr("memory_editor.edit"),
        || false,
        move || open_at(editor, 0),
    )
    .disabled(move || current().is_none())
    .test_id("debug.memory.edit")
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Change {
    offset: usize,
    bytes: Vec<u8>,
    original: Vec<u8>,
}

impl Change {
    fn parse(page: &Page, offset: &str, raw: &str) -> Result<Self, &'static str> {
        let offset = offset.trim();
        let offset = offset
            .parse::<usize>()
            .ok()
            .filter(|&v| offset.bytes().all(|b| b.is_ascii_digit()) && v < page.bytes.len())
            .ok_or("memory_editor.range")?;
        let mut bytes = Vec::new();
        for token in raw.split_ascii_whitespace() {
            if token.len() != 2 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("memory_editor.hex");
            }
            if bytes.len() >= page.bytes.len() - offset || bytes.len() >= 256 {
                return Err("memory_editor.range");
            }
            bytes.push(u8::from_str_radix(token, 16).map_err(|_| "memory_editor.hex")?);
        }
        if bytes.is_empty() {
            return Err("memory_editor.hex");
        }
        let original = &page.bytes[offset..offset + bytes.len()];
        if original == bytes.as_slice() {
            return Err("memory_editor.same");
        }
        Ok(Self {
            offset,
            bytes,
            original: original.to_vec(),
        })
    }

    fn command(self, page: &Page, current: Option<Page>, confirmed: bool) -> Option<DebugCommand> {
        if !confirmed || current.as_ref() != Some(page) {
            return None;
        }
        Some(DebugCommand::WriteMemory {
            address: page.address.clone(),
            offset: self.offset.try_into().ok()?,
            bytes: self.bytes,
        })
    }

    fn preview(&self, page: &Page) -> String {
        let format = |bytes: &[u8]| {
            bytes
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        format!(
            "{} + {} ({} B)\n− {}\n+ {}",
            page.address,
            self.offset,
            self.bytes.len(),
            format(&self.original),
            format(&self.bytes)
        )
    }
}

pub(super) fn window(editor: Edit) -> impl IntoElement {
    let owner = Owner::current();
    crate::windows::tool_window(
        "debug-memory-editor",
        WindowKind::Dialog,
        (490., 330.),
        tr_string("memory_editor.edit"),
        move || editor.with(Option::is_some),
        move |show| {
            if !show {
                editor.set(None)
            }
        },
        move || {
            let close = move || editor.set(None);
            crate::modals::dismiss_on_escape(close);
            let offset = signal(String::new());
            let raw = signal(String::new());
            let confirmed = signal(false);
            let seen = signal(None::<(String, u64)>);
            effect(move || {
                if let Some((page, initial_offset)) = editor.get() {
                    let key = (page.address.clone(), page.revision);
                    if seen.get_untracked() != Some(key.clone()) {
                        seen.set(Some(key));
                        offset.set(initial_offset.to_string());
                        raw.set(String::new());
                        confirmed.set(false);
                    }
                } else {
                    seen.set(None);
                }
            });
            let validate = move || {
                let (page, _) = editor.get().ok_or("memory_editor.stale")?;
                if current().as_ref() != Some(&page) {
                    return Err("memory_editor.stale");
                }
                Change::parse(&page, &offset.get(), &raw.get())
            };
            let change = computed(validate);
            let write = move || {
                // Only an explicit click on Write reaches dispatch. Recheck the
                // selected session and pause on the persistent inspector owner.
                owner.run(|| {
                    let Some((page, _)) = editor.get_untracked() else {
                        return;
                    };
                    let Ok(change) = validate() else { return };
                    if let Some(command) =
                        change.command(&page, current(), confirmed.get_untracked())
                    {
                        confirmed.set(false);
                        close();
                        store::inspect(command);
                    }
                });
            };
            let input = move |key: &'static str, value: Signal<String>, first: bool| {
                row()
                    .w_full()
                    .child(text(tr(key)).w(px(125.)).text_size(px(13.)))
                    .child(
                        text_field()
                            .test_id(key)
                            .label(tr(key))
                            .min_w(px(0.))
                            .flex_1()
                            .auto_focus(first)
                            .value(move || value.get())
                            .on_change(move |s: &str| {
                                confirmed.set(false);
                                value.set(s.into())
                            }),
                    )
            };
            view()
                .size_full()
                .flex_col()
                .bg(|| theme().sidebar)
                .text_color(|| theme().foreground)
                .child(
                    viewport::title_bar(32.).child(
                        viewport::centered_title().child(
                            text(tr("memory_editor.edit"))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(13.)),
                        ),
                    ),
                )
                .child(
                    scroll().flex_1().min_h(px(0.)).child(
                        view()
                            .w_full()
                            .flex_col()
                            .gap_2()
                            .p_3()
                            .child(
                                text(move || {
                                    editor.with(|p| {
                                        p.as_ref()
                                            .map(|(p, _)| {
                                                format!("{}  ·  {} B", p.address, p.bytes.len())
                                            })
                                            .unwrap_or_default()
                                    })
                                })
                                .font_family("monospace")
                                .text_size(px(12.)),
                            )
                            .child(input("memory_editor.offset", offset, false))
                            .child(input("memory_editor.bytes", raw, true))
                            .child(
                                text(move || match change.get() {
                                    Ok(c) => editor.with(|p| {
                                        p.as_ref().map(|(p, _)| c.preview(p)).unwrap_or_default()
                                    }),
                                    Err(key) => tr_string(key)(),
                                })
                                .test_id("debug.memory.preview")
                                .font_family("monospace")
                                .text_size(px(12.))
                                .text_color(move || {
                                    if change.get().is_err() {
                                        theme().destructive
                                    } else {
                                        theme().foreground
                                    }
                                }),
                            ),
                    ),
                )
                .child(view().px_3().child(option_checkbox(
                    "memory_editor.confirm",
                    move || confirmed.get(),
                    move |checked| confirmed.set(checked && change.get().is_ok()),
                )))
                .child(
                    row()
                        .justify_end()
                        .w_full()
                        .p_3()
                        .child(
                            secondary_button(tr("modals.cancel"), close)
                                .test_id("debug.memory.cancel"),
                        )
                        .child(
                            primary_button(tr("memory_editor.write"), write)
                                .test_id("debug.memory.write")
                                .disabled(move || !confirmed.get() || change.get().is_err()),
                        ),
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Page {
        Page {
            session: "session".into(),
            revision: 17,
            address: "0x1100".into(),
            bytes: vec![0x41, 0x42, 0x43, 0x44],
        }
    }

    #[test]
    fn writes_are_unavailable_without_a_writable_live_native_pause() {
        let mut snapshot = DebugSessionSnapshot {
            backend: DebugBackendKind::LldbDap,
            status: Status::Paused {
                thread_id: 7,
                reason: "step".into(),
            },
            active_thread_id: Some(7),
            selected_frame_id: Some(0),
            ..Default::default()
        };
        assert!(!writable(&snapshot));
        snapshot.capabilities.supports_write_memory = true;
        assert!(writable(&snapshot));
        snapshot.offline = true;
        assert!(!writable(&snapshot));
        snapshot.offline = false;
        snapshot.backend = DebugBackendKind::ArkCdp;
        assert!(!writable(&snapshot));
        snapshot.backend = DebugBackendKind::LldbDap;
        snapshot.selected_frame_id = None;
        assert!(!writable(&snapshot));
        snapshot.selected_frame_id = Some(0);
        snapshot.status = Status::Running;
        assert!(!writable(&snapshot));
    }

    #[test]
    fn write_memory_accepts_only_changes_inside_the_readable_range() {
        let mut page = fixture();
        for (offset, raw) in [
            ("-1", "00"),
            ("+1", "00"),
            ("0x1", "00"),
            ("1", ""),
            ("0", "0x01"),
            ("0", "123"),
            ("0", "ab12"),
            ("1", "ZZ"),
            ("3", "00 01"),
            ("4", "00"),
            ("1", "42 43"),
        ] {
            assert!(Change::parse(&page, offset, raw).is_err(), "{offset} {raw}");
        }
        let change = Change::parse(&page, "2", "fF 00").unwrap();
        assert_eq!(change.original, [0x43, 0x44]);
        assert_eq!(change.bytes, [255, 0]);
        assert!(change.preview(&page).contains("− 43 44\n+ FF 00"));
        page.bytes = vec![0; 257];
        assert!(Change::parse(&page, "0", &"01 ".repeat(256)).is_ok());
        assert!(Change::parse(&page, "0", &"01 ".repeat(257)).is_err());
    }

    #[test]
    fn command_requires_confirmation_and_the_same_pause_and_page() {
        let page = fixture();
        let change = Change::parse(&page, "1", "eF").unwrap();
        let command = |current, confirmed| change.clone().command(&page, current, confirmed);
        assert!(command(None, true).is_none());
        assert!(command(Some(page.clone()), false).is_none());
        for stale in [
            Page {
                session: "other".into(),
                ..page.clone()
            },
            Page {
                revision: 18,
                ..page.clone()
            },
            Page {
                address: "0x1200".into(),
                ..page.clone()
            },
            Page {
                bytes: vec![0; 4],
                ..page.clone()
            },
        ] {
            assert!(command(Some(stale), true).is_none());
        }
        assert!(
            matches!(command(Some(page.clone()),true),Some(DebugCommand::WriteMemory{address,offset:1,bytes}) if address=="0x1100" && bytes==[0xef])
        );
    }
}
