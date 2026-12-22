//! File prompts carry their selected paths and versions,
//! rather than re-reading a tree selection when a background operation ends.
use super::*;

#[derive(Clone)]
pub(super) enum Prompt {
    Rename(Entry),
    Chmod(Entry),
    Recursive(Vec<Entry>),
    Replace(String, Vec<scoped::Upload>),
    Download(std::sync::Arc<dyn DeviceDownload>),
}

fn octal(permissions: &str) -> Option<String> {
    let bits = permissions.as_bytes().get(1..10)?;
    let mut mode = 0u16;
    for (i, bit) in bits.iter().enumerate() {
        mode <<= 1;
        if *bit == b"rwx"[i % 3] {
            mode |= 1;
        } else if *bit != b'-' {
            return None;
        }
    }
    Some(format!("{mode:03o}"))
}

fn mode(value: &str) -> Option<u16> {
    if value.len() != 3 || !value.bytes().all(|v| matches!(v, b'0'..=b'7')) {
        return None;
    }
    u16::from_str_radix(value, 8).ok()
}

impl Prompt {
    fn valid(&self, input: &str) -> bool {
        match self {
            Self::Rename(e) => valid_name(input) && input != e.name,
            Self::Chmod(e) => {
                mode(input).is_some() && octal(&e.permissions).as_deref() != Some(input)
            }
            Self::Recursive(items) => !items.is_empty(),
            Self::Download(plan) => plan.can_replace(),
            Self::Replace(_, items) => items.iter().any(|e| e.replacement().is_some()),
        }
    }
    fn labels(&self) -> (&'static str, &'static str, String) {
        match self {
            Self::Rename(e) => ("file_tools.rename", "modals.ok", e.path.clone()),
            Self::Chmod(e) => ("file_tools.chmod", "modals.ok", e.path.clone()),
            Self::Recursive(items) => (
                "file_tools.recursive",
                "modals.delete",
                items
                    .iter()
                    .map(|e| e.path.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Self::Download(plan) => (
                "file_tools.local_conflict",
                "file_tools.replace",
                plan.conflicts()
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Self::Replace(_, items) => (
                "file_tools.overwrite",
                "file_tools.replace",
                items
                    .iter()
                    .filter_map(scoped::Upload::replacement)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        }
    }
}

pub(super) fn ask(prompt: Prompt, initial: String) {
    if Files::unavailable()
        || (!matches!(prompt, Prompt::Download(_)) && !scoped::active())
        || preview_open()
        || Files::confirming()
    {
        return;
    }
    Files::state().update(|s| {
        s.page.prompt = Some(prompt);
        s.name = initial;
        s.message.clear();
    });
}

pub(super) fn rename() {
    if let Some(e) = selected() {
        let name = e.name.clone();
        ask(Prompt::Rename(e), name);
    }
}

pub(super) fn chmod() {
    if let Some(e) = selected() {
        let mode = octal(&e.permissions).unwrap_or_default();
        ask(Prompt::Chmod(e), mode);
    }
}

pub(super) fn toolbar() -> impl IntoElement {
    let disabled = || {
        Files::unavailable()
            || selected_entries().len() != 1
            || selected().is_none_or(|e| !e.is_dir && !e.permissions.starts_with('-'))
    };
    row()
        .gap_1()
        .w_full()
        .child(text(scoped::label).flex_1().truncate().text_size(px(12.)))
        .child(
            icon_button(Lucide::Pencil, tr("file_tools.rename"), || false, rename)
                .test_id("files.rename")
                .tooltip(hint_tooltip(tr("file_tools.rename")))
                .disabled(disabled),
        )
        .child(
            icon_button(Lucide::Lock, tr("file_tools.chmod"), || false, chmod)
                .test_id("files.chmod")
                .tooltip(hint_tooltip(tr("file_tools.chmod")))
                .disabled(disabled),
        )
}

fn dismiss() {
    Files::state().update(|s| {
        s.page.prompt = None;
        s.name.clear();
    });
}

fn disabled() -> bool {
    Files::unavailable()
        || Files::state().with(|s| s.page.prompt.as_ref().is_none_or(|p| !p.valid(&s.name)))
}

fn confirm() {
    // Dismissing the prompt disposes its owner. Keep the selected device,
    // service and task bound to the project that opened the file browser.
    crate::projects::on_project(apply_prompt);
}

fn apply_prompt() {
    if disabled() {
        return;
    }
    let (prompt, value) =
        Files::state().with_untracked(|s| (s.page.prompt.clone(), s.name.clone()));
    dismiss();
    match prompt {
        Some(Prompt::Rename(item)) => {
            let dir = parent(&item.path);
            let new_path = child(&dir, &value);
            scoped::run_debug(
                move |files| {
                    files.rename(&item.path, &value)?;
                    files.list(&dir).map(|rows| (dir, rows))
                },
                move |(dir, rows)| {
                    let renamed = rows.iter().find(|row| row.path == new_path).cloned();
                    Files::state().update(|s| s.page.refresh(dir, rows));
                    if let Some(row) = renamed {
                        set(row);
                    }
                },
            );
        }
        Some(Prompt::Chmod(item)) => {
            let Some(mode) = mode(&value) else { return };
            let dir = parent(&item.path);
            scoped::run_debug(
                move |files| files.chmod(&item.path, mode),
                move |_| load(dir),
            );
        }
        Some(Prompt::Recursive(items)) => {
            let directories = items
                .iter()
                .filter(|e| e.is_dir)
                .map(|e| e.path.clone())
                .collect();
            delete_selected(items.into_iter().map(|e| e.path).collect(), directories);
        }
        Some(Prompt::Download(plan)) => scoped::save_download(plan, DownloadChoice::Replace),
        Some(Prompt::Replace(dir, items)) => scoped::send(dir, items),
        None => {}
    }
}

fn resolve_download(choice: DownloadChoice) {
    if Files::unavailable() {
        return;
    }
    if let Some(Prompt::Download(plan)) = Files::state().with_untracked(|s| s.page.prompt.clone()) {
        crate::projects::on_project(move || {
            dismiss();
            scoped::save_download(plan, choice);
        });
    }
}

fn prompt() -> impl IntoElement {
    crate::modals::dismiss_on_escape(dismiss);
    let pending = Files::state()
        .with_untracked(|s| s.page.prompt.clone())
        .expect("visible prompt");
    let (title, action, paths) = pending.labels();
    let mut form = modal_shell(460.)
        .child(
            text(tr(title))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(15.)),
        )
        .child(
            text(if scoped::active() {
                format!("{} · {}", id(), scoped::label())
            } else {
                id()
            })
            .text_size(px(13.))
            .truncate(),
        )
        .child(
            scroll()
                .w_full()
                .max_h(px(160.))
                .child(text(paths).w_full().text_size(px(13.))),
        );
    if matches!(pending, Prompt::Rename(_) | Prompt::Chmod(_)) {
        let permissions = matches!(pending, Prompt::Chmod(_));
        if permissions {
            form = form.child(text(tr("file_tools.octal")).text_size(px(12.)));
        }
        form = form.child(
            text_field()
                .test_id("files.input")
                .auto_focus(true)
                .w_full()
                .value(|| Files::state().with(|s| s.name.clone()))
                .on_change(|v: &str| Files::state().update(|s| s.name = v.into()))
                .on_submit(|_: &str| confirm()),
        );
    }
    let mut actions = row()
        .w_full()
        .flex_wrap()
        .justify_end()
        .child(secondary_button(tr("modals.cancel"), dismiss).test_id("files.cancel"));
    if let Prompt::Download(plan) = pending {
        if !plan.can_replace() {
            form = form.child(text(tr("file_tools.protected")).text_size(px(12.)));
        }
        actions = actions
            .child(
                secondary_button(tr("file_tools.skip"), || {
                    resolve_download(DownloadChoice::Skip)
                })
                .disabled(Files::unavailable)
                .test_id("files.skip"),
            )
            .child(
                secondary_button(tr("file_tools.keep_both"), || {
                    resolve_download(DownloadChoice::KeepBoth)
                })
                .disabled(Files::unavailable)
                .test_id("files.keep-both"),
            );
    }
    modal_backdrop(
        tr(title),
        form.child(
            actions.child(
                primary_button(tr(action), confirm)
                    .disabled(disabled)
                    .test_id("files.apply"),
            ),
        ),
    )
}

#[derive(Clone)]
pub(super) struct Editor {
    path: String,
    original: String,
    initial: String,
    draft: String,
    discarding: bool,
}

impl Editor {
    pub(super) fn new(path: String, original: String) -> Self {
        let initial = original
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n");
        Self {
            path,
            original,
            draft: initial.clone(),
            initial,
            discarding: false,
        }
    }
    fn dirty(&self) -> bool {
        self.draft != self.initial
    }
    fn saved_text(&self) -> String {
        let mut content = self.draft.clone();
        if self.original.contains("\r\n") {
            content = content.replace("\r\n", "\n").replace('\n', "\r\n");
        }
        if self.original.starts_with('\u{feff}') {
            content.insert(0, '\u{feff}');
        }
        content
    }
}

fn discard() {
    Files::state().update(|s| s.page.editor = None);
}
fn close() {
    if Files::busy() {
        return;
    }
    Files::state().update(|s| {
        if let Some(e) = s.page.editor.as_mut() {
            if e.dirty() {
                e.discarding = !e.discarding;
            } else {
                s.page.editor = None;
            }
        }
    });
}

fn save_disabled() -> bool {
    Files::unavailable()
        || Files::state().with(|s| {
            s.page
                .editor
                .as_ref()
                .is_none_or(|e| !e.dirty() || e.discarding)
        })
}
fn save() {
    if save_disabled() {
        return;
    }
    let Some((path, original, text)) = Files::state().with_untracked(|s| {
        s.page
            .editor
            .as_ref()
            .map(|e| (e.path.clone(), e.original.clone(), e.saved_text()))
    }) else {
        return;
    };
    let dir = parent(&path);
    scoped::run_debug(
        move |files| files.save(&path, &original, &text),
        move |_| {
            discard();
            load(dir);
        },
    );
}

fn editor() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let path = Files::state()
        .with_untracked(|s| s.page.editor.as_ref().expect("visible editor").path.clone());
    let discarding =
        || Files::state().with(|s| s.page.editor.as_ref().is_some_and(|e| e.discarding));
    modal_backdrop(
        path.clone(),
        modal_shell(720.)
            .h(px(460.))
            .child(text(path).truncate().font_weight(FontWeight::MEDIUM))
            .child(text(scoped::label).truncate().text_size(px(12.)))
            .child(
                text_field()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .auto_focus(true)
                    .test_id("files.editor")
                    .multiline(true)
                    .max_length(8 * 1024 * 1024)
                    .readonly(move || Files::busy() || discarding())
                    .value(|| {
                        Files::state().with(|s| {
                            s.page
                                .editor
                                .as_ref()
                                .map(|e| e.draft.clone())
                                .unwrap_or_default()
                        })
                    })
                    .on_change(|v: &str| {
                        Files::state().update(|s| {
                            if let Some(e) = &mut s.page.editor {
                                e.draft = v.to_owned();
                            }
                        })
                    }),
            )
            .child(Files::status())
            .child(when(discarding, || {
                row()
                    .w_full()
                    .child(text(tr("file_tools.unsaved")).flex_1().text_size(px(13.)))
                    .child(secondary_button(tr("modals.cancel"), close).test_id("files.keep"))
                    .child(
                        primary_button(tr("file_tools.discard"), discard).test_id("files.discard"),
                    )
            }))
            .child(when(
                move || !discarding(),
                || {
                    row()
                        .w_full()
                        .justify_end()
                        .child(
                            secondary_button(tr("modals.cancel"), close)
                                .disabled(Files::busy)
                                .test_id("files.close"),
                        )
                        .child(
                            primary_button(tr("sandbox.save"), save)
                                .disabled(save_disabled)
                                .test_id("files.write"),
                        )
                },
            )),
    )
}

pub(super) fn content() -> impl IntoElement {
    view()
        .absolute()
        .child(when(
            || Files::state().with(|s| s.page.prompt.is_some()),
            prompt,
        ))
        .child(when(
            || Files::state().with(|s| s.page.editor.is_some()),
            editor,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_require_octal_and_only_the_regular_mode_bits() {
        assert_eq!(octal("-rw-r-----").as_deref(), Some("640"));
        assert_eq!(octal("drwx-----x").as_deref(), Some("701"));
        assert!(octal("-rwsr-----").is_none());
        assert_eq!(mode("006"), Some(6));
        for s in ["+77", "4755", "90", "888", "7x7", "0;1"] {
            assert_eq!(mode(s), None);
        }
    }

    #[test]
    fn editing_hides_bom_and_saves_the_original_line_endings() {
        let mut editor = Editor::new("file".into(), "\u{feff}first\r\nsecond\r\n".into());
        assert_eq!(editor.draft, "first\nsecond\n");
        assert!(!editor.dirty());
        editor.draft.push_str("third\n");
        assert!(editor.dirty());
        assert_eq!(editor.saved_text(), "\u{feff}first\r\nsecond\r\nthird\r\n");
    }
}
