//! Synchronize both sides against their last common content. Remote deletion
//! never removes a source file on the user's machine.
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
    Index,
    Directory(String),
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
            | ".gradle"
            | "key.properties"
            | "keystore.properties"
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

fn verify_source(name: &str) -> CoreResult<()> {
    if name
        .split('/')
        .any(|part| matches!(part, "" | "." | "..") || excluded(&part.to_ascii_lowercase()))
    {
        return Err(invalid("Unexpected private or generated source path"));
    }
    Ok(())
}

// Explicit uploads bypass normal mirroring for generated outputs. Never
// use that exception to upload a key file or a private project directory.
pub(super) fn package_input(path: &str, signing: bool) -> CoreResult<()> {
    let extension = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if path.split('/').any(|part| {
        let name = part.to_ascii_lowercase();
        matches!(name.as_str(), "" | "." | "..") || (name != "build" && excluded(&name))
    }) || !matches!(extension.as_str(), "hap" | "hsp" | "app" | "har" | "hqf")
        || (signing && (extension != "hap" || !path.split('/').any(|p| p == "build")))
    {
        return Err(invalid(
            "Select a project package or an unsigned HAP in the build directory",
        ));
    }
    Ok(())
}

fn verify_upload(name: &str) -> CoreResult<()> {
    verify_source(name).or_else(|_| package_input(name, false))
}

fn incoming(previous: &Index, local: &Index, node: &Index) -> CoreResult<Vec<String>> {
    let mut paths = Vec::new();
    for (name, hash) in node {
        verify_source(name)?;
        let base = previous.get(name);
        let current = local.get(name);
        if base == Some(hash) || current == Some(hash) {
            continue;
        }
        if base != current {
            return Err(invalid(format!(
                "Both copies changed: {name}. Resolve the conflict before syncing."
            )));
        }
        paths.push(name.clone());
    }
    Ok(paths)
}

fn hash_file(path: &Path) -> CoreResult<Option<[u8; 32]>> {
    if !path.try_exists().map_err(failed)? {
        return Ok(None);
    }
    let mut digest = Sha256::new();
    if std::io::copy(
        &mut fs::File::open(path).map_err(failed)?.take(MAX_FILE + 1),
        &mut digest,
    )
    .map_err(failed)?
        > MAX_FILE
    {
        return Err(invalid("Source file exceeds synchronization size limit"));
    }
    Ok(Some(digest.finalize().into()))
}

impl Connection {
    pub(super) fn synchronize(&self) -> CoreResult<()> {
        let mut previous = self.sync.lock().unwrap_or_else(|e| e.into_inner());
        let mut index = scan(&self.root)?;
        let remote: Index = self.call("sync", &Request::Index)?;
        if remote.len() > 50_000 {
            return Err(invalid("Too many node files"));
        }
        let mut bytes = 0;
        for name in incoming(&previous, &index, &remote)? {
            let path = join(&self.root, &name)?;
            let temp = self.receive(&name, &path, &mut bytes)?;
            if hash_file(temp.path())? != Some(remote[&name])
                || hash_file(&path)?.as_ref() != index.get(&name)
            {
                return Err(failed(format!(
                    "Source changed during synchronization: {name}"
                )));
            }
            if path.exists() {
                let permissions = path.metadata().map_err(failed)?.permissions();
                temp.as_file()
                    .set_permissions(permissions)
                    .map_err(failed)?;
                temp.persist(&path).map_err(failed)?;
            } else {
                temp.persist_noclobber(&path).map_err(failed)?;
            }
            index.insert(name.clone(), remote[&name]);
        }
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
            if remote.get(&name) == Some(&hash) {
                previous.insert(name, hash);
                continue;
            }
            let path = join(&self.root, &name)?;
            if self.send_file(&path, &name)? != hash {
                return Err(failed("The project changed during synchronization"));
            }
            previous.insert(name, hash);
        }
        self.call("sync", &Request::Finish)
    }

    fn send_file(&self, path: &Path, name: &str) -> CoreResult<[u8; 32]> {
        verify_upload(name)?;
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

    pub(super) fn native_output(&self, name: &str) -> CoreResult<PathBuf> {
        let path = join(&self.root, name)?;
        if !name
            .split('/')
            .any(|p| matches!(p, "build" | ".cxx" | "target"))
            || name.split('/').any(|p| matches!(p, ".git" | ".ssh"))
        {
            return Err(invalid("Expected a generated native output"));
        }
        self.receive(name, &path, &mut 0)?
            .persist(&path)
            .map_err(failed)?;
        Ok(path)
    }

    pub(super) fn download(&self, name: &str) -> CoreResult<PathBuf> {
        let path = join(&self.root, name)?;
        // A remote build may only replace a generated product inside build/.
        if !name.split('/').any(|p| p == "build")
            || !matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("hap" | "app" | "har" | "hsp" | "hqf" | "apk" | "aab" | "ipa" | "framework")
            )
        {
            return Err(invalid("Unexpected build artifact path"));
        }
        if matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("app" | "framework")
        ) && let Some(entries) = self.directory(name)?
        {
            return self.install_directory(name, entries);
        }
        self.receive(name, &path, &mut 0)?
            .persist(&path)
            .map_err(failed)?;
        Ok(path)
    }

    fn directory(&self, name: &str) -> CoreResult<Option<Vec<(String, bool)>>> {
        self.call("sync", &Request::Directory(name.to_owned()))
    }

    pub(super) fn download_directory(&self, name: &str) -> CoreResult<PathBuf> {
        if !name.starts_with("build/releases/") {
            return Err(invalid("Expected a release archive directory"));
        }
        let entries = self
            .directory(name)?
            .ok_or_else(|| invalid("Missing release directory"))?;
        self.install_directory(name, entries)
    }

    fn install_directory(&self, name: &str, entries: Vec<(String, bool)>) -> CoreResult<PathBuf> {
        let path = join(&self.root, name)?;
        if entries.is_empty() || entries.len() > 50_000 {
            return Err(invalid("Invalid artifact directory size"));
        }
        let dir = path
            .parent()
            .ok_or_else(|| invalid("Missing artifact directory"))?;
        fs::create_dir_all(dir).map_err(failed)?;
        let staging = tempfile::tempdir_in(dir).map_err(failed)?;
        let output = staging.path().join("new");
        let mut bytes = 0;
        for (item, executable) in entries {
            if item.is_empty() {
                return Err(invalid("Empty bundle entry"));
            }
            let dest = join(&output, &item)?;
            let file = self.receive(&format!("{name}/{item}"), &dest, &mut bytes)?;
            #[cfg(unix)]
            if executable {
                use std::os::unix::fs::PermissionsExt;
                file.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o700))
                    .map_err(failed)?;
            }
            #[cfg(not(unix))]
            let _ = executable;
            file.persist_noclobber(dest).map_err(failed)?;
        }
        let backup = staging.path().join("previous");
        if path.exists() {
            fs::rename(&path, &backup).map_err(failed)?;
        }
        if let Err(e) = fs::rename(&output, &path) {
            if backup.exists()
                && let Err(restore) = fs::rename(&backup, &path)
            {
                let saved = staging.keep();
                return Err(failed(format!(
                    "Cannot restore {name}: {restore}. Previous bundle saved in {}",
                    saved.display()
                )));
            }
            return Err(failed(e));
        }
        Ok(path)
    }

    fn receive(
        &self,
        name: &str,
        path: &Path,
        total: &mut u64,
    ) -> CoreResult<tempfile::NamedTempFile> {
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
            *total += bytes.len() as u64;
            if bytes.len() > CHUNK || offset > MAX_FILE || *total > MAX_TOTAL {
                return Err(invalid("Artifact exceeds size limit"));
            }
            output.write_all(&bytes).map_err(failed)?;
            if bytes.len() < CHUNK {
                break;
            }
        }
        Ok(output)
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
        Request::Index => return serde_json::to_value(scan(&node.root)?).map_err(failed),
        Request::Directory(path) => {
            let dir = node.resolve(&path)?;
            if !dir.is_dir() {
                return Ok(serde_json::Value::Null);
            }
            let mut entries = Vec::new();
            let mut dirs = vec![dir.clone()];
            while let Some(parent) = dirs.pop() {
                for item in fs::read_dir(parent).map_err(failed)? {
                    let item = item.map_err(failed)?;
                    let kind = item.file_type().map_err(failed)?;
                    if kind.is_dir() {
                        dirs.push(item.path());
                        continue;
                    }
                    if !kind.is_file() || entries.len() >= 50_000 {
                        return Err(invalid("Unsafe or oversized project bundle"));
                    }
                    #[cfg(unix)]
                    let executable = {
                        use std::os::unix::fs::PermissionsExt;
                        item.metadata().map_err(failed)?.permissions().mode() & 0o111 != 0
                    };
                    #[cfg(not(unix))]
                    let executable = false;
                    entries.push((relative(&dir, &item.path())?, executable));
                }
            }
            return serde_json::to_value(entries).map_err(failed);
        }
        Request::Put {
            path,
            offset,
            data,
            complete,
            executable,
        } => {
            verify_upload(&path)?;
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
    fn explicit_package_uploads_cannot_bypass_secret_filters() {
        for name in [
            "entry/build/key.p12",
            "entry/build/.env/app.hap",
            "signingConfigs/build/input.hap",
            "../build/app.hap",
            "../app.hap",
            "entry/build/.git/data.hap",
            "entry/build/source.ets",
        ] {
            assert!(verify_upload(name).is_err());
            assert!(package_input(name, true).is_err());
            assert!(package_input(name, false).is_err());
        }
        assert!(verify_upload("entry/build/output/app.hap").is_ok());
        assert!(verify_upload("entry/src/main/Index.ets").is_ok());
        assert!(package_input("entry/build/output/app.hap", true).is_ok());
        assert!(package_input("entry/build/output/lib.har", true).is_err());
        assert!(package_input("entry/lib.har", false).is_ok());
    }
    #[test]
    fn reverse_sync_rejects_conflicts_and_private_files() {
        let source = |value| Index::from([("entry/Page.ets".into(), [value; 32])]);
        assert_eq!(
            incoming(&source(1), &source(1), &source(2)).unwrap(),
            ["entry/Page.ets"]
        );
        assert!(incoming(&source(1), &source(2), &source(3)).is_err());
        assert!(
            incoming(&source(1), &source(2), &source(1))
                .unwrap()
                .is_empty()
        );
        assert!(
            incoming(&source(1), &source(1), &Index::new())
                .unwrap()
                .is_empty()
        );
        assert!(
            incoming(
                &Index::new(),
                &Index::new(),
                &Index::from([(".git/config".into(), [1; 32])])
            )
            .is_err()
        );
    }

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
            "android/key.properties",
            "keystore.properties",
            ".gradle/generated",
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
