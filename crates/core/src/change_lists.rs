//! Local Git changelists. Metadata and hunk identities never cross the plugin boundary.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct List {
    pub id: u64,
    /// Empty only for the localized, initial Changes list.
    pub name: String,
    pub comment: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub list: u64,
    /// Overrides keyed by the identity of each independently movable edit.
    pub blocks: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub id: String,
    pub header: String,
    pub preview: String,
    pub list: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub path: String,
    /// None moves an entire file, including any overrides.
    pub block: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedSources {
    pub revision: String,
    pub files: Vec<crate::plugin::vcs::CommitSource>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Commit {
        message: String,
    },
    CommitWithOptions {
        message: String,
        options: crate::plugin::vcs::CommitOptions,
        prepared: Option<PreparedSources>,
    },
    Shelve,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub list: u64,
    pub action: Action,
    pub revision: String,
    pub patch: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub lists: Vec<List>,
    pub active: u64,
    pub files: BTreeMap<String, Assignment>,
    pub blocks: Vec<Block>,
    pub review: Option<Review>,
    pub sources: Option<PreparedSources>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Refresh,
    Create {
        name: String,
        comment: String,
        activate: bool,
        item: Option<Item>,
    },
    Edit {
        list: u64,
        name: String,
        comment: String,
        activate: bool,
    },
    Activate(u64),
    Delete(u64),
    Blocks(String),
    Move {
        item: Item,
        list: u64,
        activate: bool,
    },
    Check {
        list: u64,
        action: Action,
    },
    Preview {
        list: u64,
        action: Action,
    },
    Apply(Review),
}
