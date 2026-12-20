use crate::{
    plugins::{EditorTarget, byte_at, source_open},
    store,
};
use nsh_base::editor::{EditorEdit, EditorPosition, EditorRange, EditorSelection};
use nsh_core::prelude::*;
use std::path::PathBuf;

#[derive(Clone)]
pub(crate) struct Snapshot {
    pub name: String,
    pub original: SharedString,
    pub selection: String,
    target: EditorTarget,
    path: PathBuf,
    revision: u64,
    caret: EditorSelection,
}

impl Snapshot {
    pub(super) fn capture(primary: bool) -> Option<Self> {
        let focused = crate::projects::local::<EditorTarget>().get_untracked();
        let target = if !primary && focused == EditorTarget::Split && store::split_mode().is_some()
        {
            focused
        } else {
            EditorTarget::Primary
        };
        if target == EditorTarget::Primary && !source_open() {
            return None;
        }
        let (revision, api) = target.api()?;
        let file = store::plugin_file(target.index()?)?;
        let original = file.content?;
        let caret = *api.selections().last()?;
        if api.value() != original.as_str() {
            return None;
        }
        let a = byte_at(&original, caret.anchor)?;
        let b = byte_at(&original, caret.head)?;
        Some(Self {
            name: file.display_name.to_string(),
            selection: original[a.min(b)..a.max(b)].to_owned(),
            target,
            path: file.full_path,
            original,
            revision,
            caret,
        })
    }

    pub(crate) fn apply(&self, code: &str, replace_file: bool) -> bool {
        let Some((revision, api)) = self.target.api() else {
            return false;
        };
        let Some(file) = self.target.index().and_then(store::plugin_file) else {
            return false;
        };
        if (self.target == EditorTarget::Primary && !source_open())
            || revision != self.revision
            || file.full_path != self.path
            || file.content.as_ref() != Some(&self.original)
            || api.selections().last() != Some(&self.caret)
            || api.value() != self.original.as_str()
        {
            return false;
        }
        let range = if replace_file {
            let line = self.original.bytes().filter(|&b| b == b'\n').count() as u32;
            let column = self
                .original
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .encode_utf16()
                .count() as u32;
            EditorRange::new(EditorPosition::default(), EditorPosition::new(line, column))
        } else {
            EditorRange::new(
                self.caret.anchor.min(self.caret.head),
                self.caret.anchor.max(self.caret.head),
            )
        };
        api.edit(vec![EditorEdit::new(range, code.to_owned())]);
        api.focus();
        true
    }
}

#[derive(PartialEq, Debug)]
pub(crate) enum Part<'a> {
    Text(&'a str),
    Code { language: &'a str, value: &'a str },
}

// An unterminated fence is explanatory text, never an actionable edit.
pub(crate) fn parts(mut reply: &str) -> Vec<Part<'_>> {
    let fence = "\u{60}\u{60}\u{60}";
    let mut result = Vec::new();
    while let Some((text, rest)) = reply.split_once(fence) {
        let Some((lang, content)) = rest.split_once('\n') else {
            break;
        };
        if lang.contains(fence) {
            break;
        }
        let Some((code, tail)) = content.split_once(fence) else {
            break;
        };
        if !text.trim().is_empty() {
            result.push(Part::Text(text.trim()));
        }
        if !code.trim().is_empty() {
            result.push(Part::Code {
                language: lang.split_whitespace().next().unwrap_or_default(),
                value: code.trim_end_matches(['\n', '\r']),
            });
        }
        reply = tail;
    }
    if !reply.trim().is_empty() {
        result.push(Part::Text(reply.trim()));
    }
    result
}

#[test]
fn only_complete_blocks_offer_edits_in_order() {
    let fence = "\u{60}\u{60}\u{60}";
    assert_eq!(
        parts(&format!(
            "Intro\n{fence}ets title=Index.ets\n  a\n{fence}\nNext\n{fence}ts\nb\n{fence}\n{fence}ets\nc"
        )),
        [
            Part::Text("Intro"),
            Part::Code {
                language: "ets",
                value: "  a"
            },
            Part::Text("Next"),
            Part::Code {
                language: "ts",
                value: "b"
            },
            Part::Text(&format!("{fence}ets\nc"))
        ]
    );
}
