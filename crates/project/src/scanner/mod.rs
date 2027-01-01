//! 真实磁盘工程解析、目录树扫描与文件读写。

mod changes;
mod detect;
pub(crate) mod entries;
pub(crate) mod files;
pub(crate) mod history;
pub(crate) mod image_convert;
pub(crate) mod obfuscation;
mod outline;
pub(crate) mod resource_edit;
pub(crate) mod resources;
pub(crate) mod search;
pub(crate) mod source;
pub(crate) mod structure;
mod templates;
pub(crate) mod unused;

use std::fs;
use std::path::Path;

use serde::Deserialize;

pub use detect::detect_project;
pub(crate) use detect::project_template_hint;
pub(crate) use detect::validate_build_profile;
pub use entries::{create_project_entry, rename_project_file};
pub use files::{
    create_scratch_file, delete_scratch_file, list_project_files, list_project_files_excluding,
    list_scratch_files, read_file_bytes, read_project_file, rename_scratch_file,
    write_project_file_bytes,
};
pub use outline::extract_outline;
pub use resources::{index_resources, resolve_resource};

pub(crate) use templates::{
    api as parse_sdk_api, cangjie_sources, create_scaffold_files, native_page, native_sources,
    rust_sources, sanitize_crate_name, validate as validate_project, with_entry,
    with_entry_files_progress, with_entry_progress,
};
pub use templates::{create_project, create_project_with_progress};

fn parse_json5<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let raw = fs::read_to_string(path).ok()?;
    json5::from_str(&raw).ok()
}

#[cfg(test)]
mod search_tests;
