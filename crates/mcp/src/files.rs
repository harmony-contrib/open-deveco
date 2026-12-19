//! All MCP file operations descend from one directory capability. No
//! absolute, hidden, linked or special paths, including during search.
use crate::workspace::Workspace;
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use open_deveco_core::path::canonicalize_clean;
use open_deveco_core::{FileEdit, TextEdit, TextPosition, TextRange, WorkspaceEdit};
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;
use std::{
    io::{Read, Write},
    path::Path,
};

const LIMIT: u64 = 256 * 1024;
fn component(s: &str) -> bool {
    if s.is_empty()
        || s.len() > 255
        || s.starts_with('.')
        || s.ends_with([' ', '.'])
        || s.contains(['\\', ':', '<', '>', '|', '?', '*', '"', '~'])
        || s.chars().any(char::is_control)
    {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or("").trim_end();
    !matches!(
        stem,
        "con"
            | "conin$"
            | "conout$"
            | "prn"
            | "aux"
            | "nul"
            | "credentials"
            | "secrets"
            | "id_rsa"
            | "id_dsa"
            | "id_ed25519"
            | "id_ecdsa"
    ) && !["com", "lpt"].iter().any(|p| {
        stem.strip_prefix(p)
            .is_some_and(|s| s.chars().count() == 1 && s.chars().all(char::is_numeric))
    }) && !matches!(
        lower.as_str(),
        "target"
            | "build"
            | "node_modules"
            | "oh_modules"
            | "local.properties"
            | "key.properties"
            | "build-profile.json5"
            | "signing-configs.json5"
    ) && !matches!(
        lower.rsplit('.').next(),
        Some(
            "pem"
                | "p12"
                | "pfx"
                | "key"
                | "jks"
                | "keystore"
                | "cer"
                | "crt"
                | "p7b"
                | "p8"
                | "db"
                | "sqlite"
        )
    )
}
pub(crate) fn allowed(path: &str) -> bool {
    path.len() <= 1024 && path.split('/').count() <= 32 && path.split('/').all(component)
}
fn io(e: std::io::Error) -> String {
    format!("Workspace path: {}", e.kind())
}
pub(crate) fn open(root: &Path) -> Result<Dir, String> {
    let home = dirs::home_dir().ok_or("Cannot verify the home directory")?;
    open_workspace(root, &home)
}

fn open_workspace(root: &Path, home: &Path) -> Result<Dir, String> {
    let parent = root.parent().ok_or("Cannot share a volume")?;
    let name = root.file_name().ok_or("Missing workspace directory")?;
    // Compare identities, but open the original entry without following a link.
    if canonicalize_clean(root).map_err(io)? == canonicalize_clean(home).map_err(io)? {
        return Err("Cannot share an entire home directory".into());
    }
    Dir::open_ambient_dir(parent, cap_std::ambient_authority())
        .and_then(|d| d.open_dir_nofollow(name))
        .map_err(io)
}
fn directory(root: &Dir, path: &str) -> Result<Dir, String> {
    let mut dir = root.try_clone().map_err(io)?;
    if !path.is_empty() {
        if !allowed(path) {
            return Err("Invalid or protected workspace folder".into());
        }
        for part in path.split('/') {
            dir = dir.open_dir_nofollow(part).map_err(io)?;
        }
    }
    Ok(dir)
}
fn split<'a>(dir: &Dir, path: &'a str) -> Result<(Dir, &'a str), String> {
    if !allowed(path) {
        return Err("Invalid or protected relative file path".into());
    }
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    Ok((directory(dir, folder)?, name))
}
fn content(dir: &Dir, name: &str) -> Result<String, String> {
    if !dir.symlink_metadata(name).map_err(io)?.is_file() {
        return Err("Expected a regular file".into());
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = dir.open_with(name, &options).map_err(io)?;
    let info = file.metadata().map_err(io)?;
    if !info.is_file() || info.nlink() != 1 || info.len() > LIMIT {
        return Err("Expected an unlinked regular file up to 256 KiB".into());
    }
    let mut text = String::new();
    file.take(LIMIT + 1).read_to_string(&mut text).map_err(io)?;
    if text.len() > LIMIT as usize || text.contains('\0') {
        return Err("Not a supported text document".into());
    }
    Ok(text)
}
pub(crate) fn read(root: &Dir, path: &str) -> Result<String, String> {
    let (dir, name) = split(root, path)?;
    content(&dir, name)
}

fn edit(path: &Path, original: &str, old: &str, new: &str) -> Result<WorkspaceEdit, String> {
    let start = original.find(old).ok_or("No exact match")?;
    if old.is_empty() || original.rfind(old) != Some(start) {
        return Err("Expected a unique match".into());
    }
    let position = |offset: usize| {
        let prefix = &original[..offset];
        TextPosition {
            line: prefix.matches('\n').count() as u32,
            column: prefix
                .rsplit('\n')
                .next()
                .unwrap_or("")
                .encode_utf16()
                .count() as u32,
        }
    };
    let range = TextRange {
        start: position(start),
        end: position(start + old.len()),
    };
    Ok(WorkspaceEdit {
        file_edits: vec![FileEdit {
            file: path.to_owned(),
            edits: vec![TextEdit {
                range,
                new_text: new.into(),
            }],
        }],
        ..Default::default()
    })
}

impl Workspace {
    pub(super) fn publish(
        &self,
        path: &str,
        args: &Value,
        create: bool,
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        let (dir, name) = split(&self.dir, path)?;
        let full = self.project.root.join(path);
        let view = self.bridge.snapshot()?;
        if view.editors.iter().any(|file| {
            file == &full
                || file
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&full.to_string_lossy())
        }) {
            return Err("Close the editor before modifying this file".into());
        }
        if !matches!(
            name.rsplit('.').next(),
            Some(
                "ets"
                    | "ts"
                    | "js"
                    | "cpp"
                    | "h"
                    | "c"
                    | "rs"
                    | "cj"
                    | "txt"
                    | "md"
                    | "json"
                    | "json5"
                    | "xml"
                    | "css"
                    | "hml"
                    | "toml"
                    | "yaml"
                    | "yml"
            )
        ) {
            return Err("Only text source formats may be written".into());
        }
        let before = if create {
            None
        } else {
            Some(content(&dir, name)?)
        };
        let next = if let Some(before) = &before {
            let edit = edit(
                &full,
                before,
                args["oldText"].as_str().unwrap(),
                args["newText"].as_str().unwrap(),
            )?;
            self.services
                .lsp
                .validate_workspace_edit(&edit)
                .map_err(|e| e.to_string())?;
            TextEdit::apply_all(before, &edit.file_edits[0].edits).map_err(|e| e.to_string())?
        } else {
            args["text"].as_str().unwrap().to_owned()
        };
        if next.len() > LIMIT as usize {
            return Err("Result exceeds 256 KiB".into());
        }
        self.active(cancel)?;
        let temp = format!(".mcp-{}", crate::token()?);
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create_new(true)
            .follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut staged = dir.open_with(&temp, &options).map_err(io)?;
        let result = (|| {
            staged.write_all(next.as_bytes()).map_err(io)?;
            if let Some(before) = before {
                let permissions = dir.symlink_metadata(name).map_err(io)?.permissions();
                if permissions.readonly() {
                    return Err("Read-only document".into());
                }
                staged.set_permissions(permissions).map_err(io)?;
                staged.sync_all().map_err(io)?;
                drop(staged);
                self.active(cancel)?;
                self.services
                    .project
                    .save_local_history(&self.project.root, path, &before, Some("MCP"))
                    .map_err(|e| e.to_string())?;
                if content(&dir, name)? != before {
                    return Err("The document changed during this edit".into());
                }
                self.active(cancel)?;
                dir.rename(&temp, &dir, name).map_err(io)?;
            } else {
                staged.sync_all().map_err(io)?;
                drop(staged);
                self.active(cancel)?;
                dir.hard_link(&temp, &dir, name).map_err(io)?;
            }
            Ok(json!({"path":path}))
        })();
        if create || result.is_err() {
            dir.remove_file(&temp).map_err(io)?;
        }
        result
    }

    pub(super) fn search(
        &self,
        tool: &str,
        args: &Value,
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        let folder = args["path"].as_str().unwrap_or("");
        let glob = args["glob"]
            .as_str()
            .map(|g| {
                globset::GlobBuilder::new(g)
                    .literal_separator(true)
                    .build()
                    .map(|g| g.compile_matcher())
            })
            .transpose()
            .map_err(|e| e.to_string())?;
        let keyword = args["keyword"].as_str().map(str::to_lowercase);
        let query = args["query"]
            .as_str()
            .map(|s| {
                let pattern = if tool == "search_regex" {
                    s.to_owned()
                } else {
                    regex::escape(s)
                };
                regex::RegexBuilder::new(&pattern)
                    .size_limit(256 * 1024)
                    .build()
            })
            .transpose()
            .map_err(|e| e.to_string())?;
        let mut dirs = vec![folder.to_owned()];
        let mut found = Vec::new();
        let mut scanned = 0;
        let mut bytes = 0;
        let mut truncated = false;
        'scan: while let Some(folder) = dirs.pop() {
            let dir = directory(&self.dir, &folder)?;
            for entry in dir.entries().map_err(io)? {
                self.active(cancel)?;
                scanned += 1;
                if scanned > 10000 || found.len() >= 250 || bytes > 16 * 1024 * 1024 {
                    truncated = true;
                    break 'scan;
                }
                let item = entry.map_err(io)?;
                let Ok(name) = item.file_name().into_string() else {
                    continue;
                };
                let path = if folder.is_empty() {
                    name.clone()
                } else {
                    format!("{folder}/{name}")
                };
                if !allowed(&path) {
                    continue;
                }
                let Ok(kind) = item.file_type() else { continue };
                if kind.is_dir() {
                    dirs.push(path.clone());
                } else if !kind.is_file() {
                    continue;
                }
                if tool == "list_directory_tree" {
                    found.push(json!({"path":path,"directory":kind.is_dir()}));
                } else if !kind.is_file() {
                    continue;
                } else if let Some(query) = &query {
                    let Ok(text) = content(&dir, &name) else {
                        continue;
                    };
                    bytes += text.len();
                    for (idx, line) in text.lines().enumerate() {
                        if query.is_match(line) {
                            found.push(json!({"path":path,"line":idx+1,"text":line.chars().take(240).collect::<String>()}));
                            if found.len() >= 250 {
                                truncated = true;
                                break 'scan;
                            }
                        }
                    }
                } else if glob.as_ref().is_some_and(|g| g.is_match(&path))
                    || keyword
                        .as_ref()
                        .is_some_and(|k| name.to_lowercase().contains(k))
                {
                    found.push(json!(path));
                }
            }
        }
        let key = if tool == "list_directory_tree" {
            "entries"
        } else if query.is_some() {
            "matches"
        } else {
            "files"
        };
        Ok(json!({(key):found,"truncated":truncated}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workspace_rejects_canonical_home_and_allows_its_projects() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let project = home.join("sample");
        std::fs::create_dir_all(&project).unwrap();
        let canonical = home.canonicalize().unwrap();
        assert!(open_workspace(&canonical, &home).is_err());
        assert!(open_workspace(&project, &home).is_ok());
        assert!(open_workspace(&project, &temp.path().join("missing")).is_err());
        #[cfg(unix)]
        {
            let alias = temp.path().join("alias");
            std::os::unix::fs::symlink(&home, &alias).unwrap();
            assert!(open_workspace(&canonical, &alias).is_err());
            let linked = temp.path().join("linked");
            std::os::unix::fs::symlink(&project, &linked).unwrap();
            assert!(open_workspace(&linked, &home).is_err());
        }
    }

    #[test]
    fn workspace_edit_converts_unicode_crlf_and_rejects_ambiguous_matches() {
        let path = Path::new("test.ets");
        let before = "标题🙂文\r\nend";
        let change = edit(path, before, "文\r\ne", "x").unwrap();
        assert_eq!(
            TextEdit::apply_all(before, &change.file_edits[0].edits).unwrap(),
            "标题🙂xnd"
        );
        assert!(edit(path, "aa", "a", "b").is_err());
        assert!(edit(path, "aaa", "aa", "b").is_err());
    }
}
