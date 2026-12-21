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
pub(crate) fn is_text(path: &std::path::Path) -> bool {
    !super::analysis::is_package(path) && open_deveco_core::MediaKind::from_path(path).is_none()
}
pub(crate) fn active_is_text() -> bool {
    state().with(|s| file(s, false).is_some_and(|f| is_text(&f.full_path)))
}
fn options(s: &IdeState, f: &FileEntry) -> Options {
    s.formats.get(&f.full_path).copied().unwrap_or_default()
}
fn edit(apply: impl FnOnce(&mut Options)) {
    state().update(|s| {
        if let Some(path) = file(s, false)
            .filter(|f| is_text(&f.full_path) && !super::tree_view::readonly(s, &f.full_path))
            .map(|f| f.full_path.clone())
        {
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
fn editorconfig_for(s: &IdeState, f: &FileEntry) -> open_deveco_core::EditorConfigOptions {
    let root = s.project.root.clone();
    if root.as_os_str().is_empty() || !is_text(&f.full_path) {
        return open_deveco_core::EditorConfigOptions::default();
    }
    crate::services::app_services()
        .project
        .editorconfig_for_file(&root, &f.full_path)
}

pub(crate) fn ending() -> Ending {
    state().with(|s| {
        file(s, false)
            .map(|f| {
                options(s, f)
                    .ending
                    .or_else(|| {
                        editorconfig_for(s, f).end_of_line.map(|eol| match eol {
                            open_deveco_core::EndOfLine::Lf => Ending::Lf,
                            open_deveco_core::EndOfLine::Crlf => Ending::Crlf,
                            open_deveco_core::EndOfLine::Cr => Ending::Cr,
                        })
                    })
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
        let Some(f) = file(s, split) else {
            return (s.preferences.tab_width.into(), s.preferences.spaces);
        };
        if let Some(explicit) = options(s, f).indent {
            return explicit;
        }
        let (width, spaces) = s
            .preferences
            .editor_options
            .code_style
            .get(f.language)
            .map(|style| (u32::from(style.tab_width), style.spaces))
            .unwrap_or((s.preferences.tab_width.into(), s.preferences.spaces));
        editorconfig_for(s, f).indentation(width, spaces)
    })
}
pub(super) fn discard_encoding(formats: &mut Formats, path: &std::path::Path) {
    if let Some(options) = formats.get_mut(path) {
        options.bom = None;
        options.ending = None;
    }
}

pub(crate) fn set_indent(value: Option<(u32, bool)>) {
    if !locked(false) {
        edit(|o| o.indent = value)
    }
}

pub(super) fn read_only(s: &IdeState, file: &FileEntry) -> bool {
    super::tree_view::readonly(s, &file.full_path) || options(s, file).locked
}

pub(crate) fn tab_read_only(index: usize) -> bool {
    state().with(|s| s.files.get(index).is_none_or(|file| read_only(s, file)))
}

pub(crate) fn locked(split: bool) -> bool {
    state().with(|s| file(s, split).is_some_and(|f| !is_text(&f.full_path) || read_only(s, f)))
}
pub(crate) fn immutable() -> bool {
    state().with(|s| {
        file(s, false).is_some_and(|file| {
            !is_text(&file.full_path) || super::tree_view::readonly(s, &file.full_path)
        })
    })
}
pub(crate) fn toggle_lock() {
    edit(|o| o.locked = !o.locked);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[component]
    fn PreviewControls() -> impl IntoElement {
        use crate::store;
        use open_deveco_core::LanguageId;
        store::seed_plugin_editor();
        assert!(store::active_file_path().as_deref().is_some_and(is_text));
        for name in ["image.png", "icon.svg", "entry.hap"] {
            state().update(|s| {
                let f = &mut s.files[0];
                f.full_path = name.into();
                f.content = Some(SharedString::default());
                f.language = LanguageId::PlainText;
            });
            assert!(!store::active_file_path().as_deref().is_some_and(is_text));
            toggle_bom();
            set_ending(Ending::Crlf);
            toggle_lock();
            store::set_language(Some(LanguageId::ArkTs));
            assert!(locked(false));
            state().with_untracked(|s| {
                let f = &s.files[0];
                assert_eq!(f.language, LanguageId::PlainText);
                assert!(!f.dirty);
                assert_eq!(f.content.as_deref(), Some(""));
                assert!(s.formats.is_empty());
            });
        }
        text("Read-only preview")
    }

    #[test]
    fn preview_tabs_never_apply_text_options_to_placeholders() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PreviewControls>());
        nsh_testing::Headless::start(config)
            .unwrap()
            .wait_for("Read-only preview")
    }

    #[test]
    fn normalize_only_the_editor_view() {
        assert_eq!(display("\u{feff}a\r\nb\r\n".into()).as_str(), "a\nb\n");
        assert_eq!(Ending::detect("a\r\nb"), Ending::Crlf);
        assert_eq!(Ending::detect("a\rb"), Ending::Cr);
    }
}
