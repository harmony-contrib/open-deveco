//! Per-document controls. NSH edits LF text without a BOM. Keep the disk
//! representation in FileEntry so save, diffs and local history agree.
use super::{FileEntry, IdeState, state};
use nsh_core::prelude::*;
use std::{collections::HashMap, path::PathBuf};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum Ending {
    #[default]
    Lf,
    Crlf,
    Cr,
}
impl Ending {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::Crlf => "CRLF",
            Self::Cr => "CR",
        }
    }
    fn detect(text: &str) -> Self {
        match text.find(['\r', '\n']).map(|i| &text[i..]) {
            Some(s) if s.starts_with("\r\n") => Self::Crlf,
            Some(s) if s.starts_with('\r') => Self::Cr,
            _ => Self::Lf,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Options {
    ending: Option<Ending>,
    bom: Option<bool>,
    indent: Option<(u32, bool)>,
    locked: bool,
    pub(super) language: Option<open_deveco_core::LanguageId>,
}
pub(super) type Formats = HashMap<PathBuf, Options>;

fn file(s: &IdeState, split: bool) -> Option<&FileEntry> {
    s.files.get(if split {
        s.split_file_index
    } else {
        s.active_file_index
    }?)
}
fn options(s: &IdeState, f: &FileEntry) -> Options {
    s.formats.get(&f.full_path).copied().unwrap_or_default()
}
fn edit(apply: impl FnOnce(&mut Options)) {
    state().update(|s| {
        if let Some(path) = file(s, false).map(|f| f.full_path.clone()) {
            apply(s.formats.entry(path).or_default());
        }
    });
}

pub(crate) fn display(text: SharedString) -> SharedString {
    let body = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if body.contains('\r') {
        body.replace("\r\n", "\n").replace('\r', "\n").into()
    } else if body.len() != text.len() {
        body.to_owned().into()
    } else {
        text
    }
}

pub(super) fn encode(formats: &Formats, f: &FileEntry, next: SharedString) -> SharedString {
    let old = f.content.as_deref().unwrap_or("");
    let opts = formats.get(&f.full_path).copied().unwrap_or_default();
    let ending = opts.ending.unwrap_or_else(|| Ending::detect(old));
    let bom = opts.bom.unwrap_or_else(|| old.starts_with('\u{feff}'));
    let normalized = display(next);
    let text = match ending {
        Ending::Lf => normalized,
        Ending::Crlf => normalized.replace('\n', "\r\n").into(),
        Ending::Cr => normalized.replace('\n', "\r").into(),
    };
    if bom {
        format!("\u{feff}{text}").into()
    } else {
        text
    }
}
pub(crate) fn ending() -> Ending {
    state().with(|s| {
        file(s, false)
            .map(|f| {
                options(s, f)
                    .ending
                    .unwrap_or_else(|| Ending::detect(f.content.as_deref().unwrap_or("")))
            })
            .unwrap_or_default()
    })
}
pub(crate) fn bom() -> bool {
    state().with(|s| {
        file(s, false).is_some_and(|f| {
            options(s, f).bom.unwrap_or_else(|| {
                f.content
                    .as_deref()
                    .is_some_and(|text| text.starts_with('\u{feff}'))
            })
        })
    })
}
pub(crate) fn set_ending(value: Ending) {
    if locked(false) {
        return;
    }
    edit(|o| o.ending = Some(value));
    super::update_active_content(super::active_content());
}
pub(crate) fn toggle_bom() {
    if locked(false) {
        return;
    }
    let value = !bom();
    edit(|o| o.bom = Some(value));
    super::update_active_content(super::active_content());
}
pub(crate) fn indent(split: bool) -> (u32, bool) {
    state().with(|s| {
        file(s, split)
            .and_then(|f| options(s, f).indent)
            .unwrap_or((s.preferences.tab_width.into(), s.preferences.spaces))
    })
}
pub(crate) fn set_indent(value: Option<(u32, bool)>) {
    edit(|o| o.indent = value)
}
pub(crate) fn locked(split: bool) -> bool {
    state().with(|s| file(s, split).is_some_and(|f| options(s, f).locked))
}
pub(crate) fn toggle_lock() {
    edit(|o| o.locked = !o.locked);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalize_only_the_editor_view() {
        assert_eq!(display("\u{feff}a\r\nb\r\n".into()).as_str(), "a\nb\n");
        assert_eq!(Ending::detect("a\r\nb"), Ending::Crlf);
        assert_eq!(Ending::detect("a\rb"), Ending::Cr);
    }
}
