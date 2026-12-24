//! Team-owned plugin overrides stored inside the active workspace.
//! Only the host chooses the workspace root; values are validated against the
//! installed plugin schemas before they are written or passed to guests.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const DIRECTORY: &str = ".open-deveco";
pub const FILE: &str = "plugin-settings.json";
const LIMIT: u64 = 1 << 20;

pub fn path(root: &Path) -> PathBuf {
    root.join(DIRECTORY).join(FILE)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    #[serde(default = "schema")]
    schema_version: u32,
    #[serde(default)]
    plugins: BTreeMap<String, BTreeMap<String, Value>>,
}

fn schema() -> u32 {
    1
}

pub(super) fn load(root: &Path) -> Result<BTreeMap<String, BTreeMap<String, Value>>, String> {
    let file = path(root);
    let metadata = match fs::symlink_metadata(&file) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(format!("{}: {error}", file.display())),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err("Workspace plugin settings must be a regular file".into());
    }
    if metadata.len() > LIMIT {
        return Err("Workspace plugin settings exceed 1 MiB".into());
    }
    let bytes = fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    if bytes.len() as u64 > LIMIT {
        return Err("Workspace plugin settings exceed 1 MiB".into());
    }
    let document: Document =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display()))?;
    if document.schema_version != 1 {
        return Err(format!(
            "Unsupported workspace plugin settings schema {}",
            document.schema_version
        ));
    }
    if document.plugins.len() > 1024 {
        return Err("Too many plugins in workspace settings".into());
    }
    Ok(document.plugins)
}

pub(super) fn save(
    root: &Path,
    plugins: &BTreeMap<String, BTreeMap<String, Value>>,
) -> Result<(), String> {
    let directory = root.join(DIRECTORY);
    let dir_metadata = match fs::symlink_metadata(&directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(&directory).map_err(|e| format!("{}: {e}", directory.display()))?;
            fs::symlink_metadata(&directory).map_err(|e| e.to_string())?
        }
        Err(error) => return Err(format!("{}: {error}", directory.display())),
    };
    if dir_metadata.file_type().is_symlink() || !dir_metadata.is_dir() {
        return Err("Workspace .open-deveco must be a real directory".into());
    }
    let file = path(root);
    if let Ok(metadata) = fs::symlink_metadata(&file)
        && metadata.file_type().is_symlink()
    {
        return Err("Workspace plugin settings must not be a symlink".into());
    }
    if plugins.len() > 1024 {
        return Err("Too many plugins in workspace settings".into());
    }
    let document = Document {
        schema_version: 1,
        plugins: plugins.clone(),
    };
    let bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Workspace plugin settings exceed 1 MiB".into());
    }
    let mut temp = tempfile::NamedTempFile::new_in(&directory).map_err(|e| e.to_string())?;
    temp.write_all(&bytes).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(&file).map_err(|e| e.to_string())?;
    Ok(())
}
