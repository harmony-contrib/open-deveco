//! Portable refactoring protocol. A guest proposes edits to host-selected
//! documents. Only the editor owns revisions, approval and the undo stack.
use super::psi::PsiEdit;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ops::Range};

pub const POINT: &str = "refactor.provider";
pub const CURRENT: &str = "open-deveco:current";
pub const DOCUMENT_LIMIT: usize = 512 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub language: String,
    pub title: String,
    #[serde(default)]
    pub titles: BTreeMap<String, String>,
    /// An open identifier, e.g. extract.function, inline or changeSignature.
    pub kind: String,
    #[serde(default)]
    pub parameter: bool,
    #[serde(default)]
    pub default: String,
    #[serde(default)]
    pub selection: bool,
}

impl Provider {
    pub fn localized_title(&self, locale: &str) -> &str {
        self.titles.get(locale).unwrap_or(&self.title)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub uri: String,
    pub syntax: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub syntax: String,
    pub parameter: String,
    /// UTF-8 bytes in Request.text. A collapsed range denotes the caret.
    pub selection: Range<usize>,
    #[serde(default)]
    pub documents: Vec<Document>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub range: Range<usize>,
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub uri: String,
    #[serde(default)]
    pub psi: Vec<PsiEdit>,
    #[serde(default)]
    pub replacements: Vec<Replacement>,
}

impl Change {
    pub fn nodes(uri: impl Into<String>, psi: Vec<PsiEdit>) -> Self {
        Self {
            uri: uri.into(),
            psi,
            replacements: Vec::new(),
        }
    }
    pub fn text(uri: impl Into<String>, replacements: Vec<Replacement>) -> Self {
        Self {
            uri: uri.into(),
            replacements,
            psi: Vec::new(),
        }
    }
}

#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plan {
    pub changes: Vec<Change>,
    /// Any conflict prevents the entire plan from being applied.
    pub conflicts: Vec<String>,
}

impl Plan {
    pub fn current(psi: Vec<PsiEdit>) -> Self {
        Self {
            changes: vec![Change::nodes(CURRENT, psi)],
            ..Default::default()
        }
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self {
            conflicts: vec![message.into()],
            ..Default::default()
        }
    }
}
