//! One-way project mirror. Send only changed files and only delete paths
//! previously mirrored by this session. Build products stay on the node.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
};

const CHUNK: usize = 512 * 1024;
pub(super) const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_TOTAL: u64 = 1024 * 1024 * 1024;
type IndexMap = BTreeMap<String, [u8; 32]>;
pub(super) type Index = IndexMap;

#[derive(Serialize, Deserialize)]
enum Request {
    Put {
        path: String,
        offset: u64,
        data: String,
        complete: bool,
        executable: bool,
    },
    Remove(String),
    Finish,
    Read {
        path: String,
        offset: u64,
    },
}

pub(super) fn excluded(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | ".idea"
            | ".hvigor"
            | "node_modules"
            | "oh_modules"
            | "build"
            | "target"
            | ".cxx"
            | ".ssh"
            | ".npmrc"
            | ".ohpmrc"
            | "local.properties"
            | "signingconfigs"
            | "keystore"
    ) || name.starts_with(".env")
        || name.starts_with(".companion-")
        || matches!(
            name.rsplit_once('.').map(|(_, s)| s),
            Some("p12" | "pfx" | "jks" | "keystore" | "pem" | "key" | "p7b")
        )
}

fn scan(root: &Path) -> CoreResult<Index> {
    let mut index = Index::new();
    let mut total = 0;
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let kind = entry.file_type().map_err(failed)?;
            let path = entry.path();
            if kind.is_symlink()
                || excluded(&entry.file_name().to_string_lossy().to_ascii_lowercase())
            {
                continue;
            }
            if kind.is_dir() {
                dirs.push(path);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let key = relative(root, &path)?;
            let mut hash = Sha256::new();
            let n = std::io::copy(
                &mut fs::File::open(path).map_err(failed)?.take(MAX_FILE + 1),
                &mut hash,
            )
            .map_err(failed)?;
            total += n;
            if n > MAX_FILE || total > MAX_TOTAL || index.len() >= 50_000 {
                return Err(invalid(
                    "The project exceeds the development node synchronization limits",
                ));
            }
            index.insert(key, hash.finalize().into());
        }
    }
    Ok(index)
}

impl Connection {
    pub(super) fn synchronize(&self) -> CoreResult<()> {
        let mut previous = self.sync.lock().unwrap_or_else(|e| e.into_inner());
        let index = scan(&self.root)?;
        let removed: Vec<_> = previous
            .keys()
            .filter(|key| !index.contains_key(*key))
            .cloned()
            .collect();
        for path in removed {
            self.call::<()>("sync", &Request::Remove(path.clone()))?;
            previous.remove(&path);
        }
        for (name, hash) in index {
            if previous.get(&name) == Some(&hash) {
                continue;
            }
            let path = join(&self.root, &name)?;
            previous.remove(&name);
            if self.send_file(&path, &name)? != hash {
                return Err(failed("The project changed during synchronization"));
            }
            previous.insert(name, hash);
        }
        self.call("sync", &Request::Finish)
    }

    fn send_file(&self, path: &Path, name: &str) -> CoreResult<[u8; 32]> {
        let mut input = fs::File::open(path).map_err(failed)?;
        let metadata = input.metadata().map_err(failed)?;
        if !metadata.is_file() || metadata.len() > MAX_FILE {
            return Err(invalid("Expected a regular project file up to 512 MiB"));
        }
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            metadata.permissions().mode() & 0o111 != 0
        };
        #[cfg(not(unix))]
        let executable = name == "hvigorw";
        let mut hash = Sha256::new();
        let mut offset = 0;
        let mut bytes = vec![0; CHUNK];
        loop {
            let count = input.read(&mut bytes).map_err(failed)?;
            let total = offset + count as u64;
            if total > metadata.len() || count == 0 && total != metadata.len() {
                return Err(failed("File size changed during upload"));
            }
            hash.update(&bytes[..count]);
            let complete = total == metadata.len();
            self.call::<()>(
                "sync",
                &Request::Put {
                    path: name.to_owned(),
                    offset,
                    data: STANDARD.encode(&bytes[..count]),
                    complete,
                    executable,
                },
            )?;
            if complete {
                return Ok(hash.finalize().into());
            }
            offset = total;
        }
    }

    pub(crate) fn upload(&self, path: &Path) -> CoreResult<String> {
        let name = self.relative(path)?;
        let _guard = self.sync.lock().unwrap_or_else(|e| e.into_inner());
        self.send_file(path, &name)?;
        Ok(name)
    }

    pub(super) fn download(&self, name: &str) -> CoreResult<PathBuf> {
        let path = join(&self.root, name)?;
        // A remote build may only replace a generated product inside build/.
        if !name.split('/').any(|p| p == "build")
            || !matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("hap" | "app" | "har" | "hsp" | "hqf" | "apk" | "ipa")
            )
        {
            return Err(invalid("Unexpected build artifact path"));
        }
        let dir = path
            .parent()
            .ok_or_else(|| invalid("Missing artifact directory"))?;
        fs::create_dir_all(dir).map_err(failed)?;
        let mut output = tempfile::NamedTempFile::new_in(dir).map_err(failed)?;
        let mut offset = 0;
        loop {
            let chunk: String = self.call(
                "sync",
                &Request::Read {
                    path: name.to_owned(),
                    offset,
                },
            )?;
            let bytes = STANDARD.decode(chunk).map_err(invalid)?;
            offset += bytes.len() as u64;
            if bytes.len() > CHUNK || offset > MAX_FILE {
                return Err(invalid("Artifact exceeds size limit"));
            }
            output.write_all(&bytes).map_err(failed)?;
            if bytes.len() < CHUNK {
                break;
            }
        }
        output.persist(&path).map_err(failed)?;
        Ok(path)
    }
}

#[cfg(feature = "server")]
#[derive(Default)]
pub(crate) struct Mirror {
    files: std::collections::HashSet<String>,
    partial: Option<(String, tempfile::NamedTempFile)>,
}

#[cfg(feature = "server")]
pub(crate) fn handle(node: &Node, args: serde_json::Value) -> CoreResult<serde_json::Value> {
    use std::io::{Seek, SeekFrom};
    let mut mirror = node.files.lock().unwrap_or_else(|e| e.into_inner());
    match serde_json::from_value(args).map_err(invalid)? {
        Request::Put {
            path,
            offset,
            data,
            complete,
            executable,
        } => {
            let file = node.resolve(&path)?;
            let bytes = STANDARD.decode(data).map_err(invalid)?;
            if path.is_empty() || bytes.len() > CHUNK || offset > MAX_FILE - bytes.len() as u64 {
                return Err(invalid("Invalid file block"));
            }
            let dir = file
                .parent()
                .ok_or_else(|| invalid("Missing file directory"))?;
            if offset == 0 {
                fs::create_dir_all(dir).map_err(failed)?;
                mirror.partial = Some((
                    path.clone(),
                    tempfile::NamedTempFile::new_in(dir).map_err(failed)?,
                ));
            }
            let (name, mut out) = mirror
                .partial
                .take()
                .ok_or_else(|| invalid("Missing first block"))?;
            if name != path || out.as_file().metadata().map_err(failed)?.len() != offset {
                return Err(invalid("Out of order file block"));
            }
            out.write_all(&bytes).map_err(failed)?;
            if complete {
                #[cfg(unix)]
                if executable {
                    use std::os::unix::fs::PermissionsExt;
                    out.as_file()
                        .set_permissions(fs::Permissions::from_mode(0o700))
                        .map_err(failed)?;
                }
                #[cfg(not(unix))]
                let _ = executable;
                out.persist(file).map_err(failed)?;
                mirror.files.insert(path);
            } else {
                mirror.partial = Some((name, out));
            }
        }
        Request::Read { path, offset } => {
            let mut f = fs::File::open(node.resolve(&path)?).map_err(failed)?;
            if !f.metadata().map_err(failed)?.is_file() || offset > MAX_FILE {
                return Err(invalid("Invalid artifact"));
            }
            f.seek(SeekFrom::Start(offset)).map_err(failed)?;
            let mut bytes = Vec::new();
            f.take(CHUNK as u64)
                .read_to_end(&mut bytes)
                .map_err(failed)?;
            return Ok(serde_json::Value::String(STANDARD.encode(bytes)));
        }
        Request::Remove(path) => {
            if mirror.files.contains(&path) {
                let file = node.resolve(&path)?;
                if file.try_exists().map_err(failed)? {
                    fs::remove_file(&file).map_err(failed)?;
                }
                mirror.files.remove(&path);
                let mut parent = file.parent();
                while let Some(dir) = parent {
                    if dir == node.root || fs::remove_dir(dir).is_err() {
                        break;
                    }
                    parent = dir.parent();
                }
            }
        }
        Request::Finish => node
            .services
            .lsp
            .configure_workspace(&node.root, &node.toolchain()),
    }
    Ok(serde_json::Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tracks_nested_source_changes_but_excludes_builds_and_private_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in [
            "entry/Index.ets",
            "build/output.hap",
            "local.properties",
            ".env.test",
            ".git/config",
            "keys/sign.p12",
            "oh_modules/dependency",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "sample").unwrap();
        }
        let initial = scan(root).unwrap();
        assert_eq!(initial.len(), 1);
        fs::write(root.join("entry/Index.ets"), "edited").unwrap();
        assert_ne!(scan(root).unwrap(), initial);
        fs::remove_file(root.join("entry/Index.ets")).unwrap();
        assert!(scan(root).unwrap().is_empty());
    }
}
