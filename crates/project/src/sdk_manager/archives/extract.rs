//! All ordinary entries are written before any link. A link therefore cannot
//! redirect extraction, even if a later member names a child of that link.
use super::*;
use std::io::{Read, Write};
use std::path::Component;

const MAX_LINK: u64 = 4096;

#[derive(Default)]
struct Limits {
    entries: usize,
    bytes: u64,
}
impl Limits {
    fn member(&mut self, size: u64) -> CoreResult<()> {
        self.entries += 1;
        self.bytes = self.bytes.saturating_add(size);
        if self.entries > MAX_ARCHIVE_ENTRIES || self.bytes > MAX_EXTRACTED_BYTES {
            return Err(invalid("SDK archive exceeds extraction limits"));
        }
        Ok(())
    }
}

// Reject Windows prefixes and stream names on all hosts. Parent components
// are legal only when resolving an internal link against its base directory.
fn resolve(raw: &Path, base: Option<&Path>) -> CoreResult<PathBuf> {
    let mut path = base.unwrap_or(Path::new("")).to_path_buf();
    let name = raw
        .to_str()
        .ok_or_else(|| invalid("Invalid SDK archive name"))?;
    if name.contains([':', '\0']) || name.len() > 4096 {
        return Err(invalid("Invalid SDK archive path"));
    }
    let portable = name.replace('\\', "/");
    for c in Path::new(&portable).components() {
        match c {
            Component::Normal(s) => {
                if cfg!(windows)
                    && s.as_encoded_bytes()
                        .last()
                        .is_some_and(|b| matches!(b, b' ' | b'.'))
                {
                    return Err(invalid("Invalid Windows archive path"));
                }
                path.push(s);
            }
            Component::CurDir => (),
            Component::ParentDir if base.is_some() && path.pop() => (),
            _ => return Err(invalid(format!("Unsafe SDK archive path: {name}"))),
        }
    }
    Ok(path)
}

fn component_zip(path: &Path) -> Option<Kind> {
    if !path.extension()?.eq_ignore_ascii_case("zip") {
        return None;
    }
    path.file_stem()?
        .to_str()?
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter_map(Kind::from_id)
        .find(|k| *k != Kind::Bundle)
}

fn for_host(path: &Path) -> bool {
    let name = path.to_string_lossy().to_ascii_lowercase();
    for tag in name.split(|c: char| !c.is_ascii_alphanumeric()) {
        match tag {
            "windows" | "win32" | "win64" => return cfg!(windows),
            "macos" | "mac" | "darwin" | "osx" => return cfg!(target_os = "macos"),
            "linux" => return cfg!(target_os = "linux"),
            _ => (),
        }
    }
    true
}

struct Tree {
    root: PathBuf,
    links: BTreeMap<PathBuf, (PathBuf, bool)>,
    nested: Vec<(PathBuf, Kind)>,
    files: usize,
}

impl Tree {
    fn new(root: PathBuf) -> CoreResult<Self> {
        fs::create_dir_all(&root).map_err(io_error)?;
        Ok(Self {
            root,
            links: BTreeMap::new(),
            nested: Vec::new(),
            files: 0,
        })
    }
    fn link(&mut self, name: PathBuf, raw: &Path, hard: bool) -> CoreResult<()> {
        if name.as_os_str().is_empty() || raw.as_os_str().is_empty() {
            return Err(invalid("Empty SDK link path"));
        }
        let base = if hard {
            Path::new("")
        } else {
            name.parent().unwrap()
        };
        let target = resolve(raw, Some(base))?;
        fs::create_dir_all(self.root.join(name.parent().unwrap())).map_err(io_error)?;
        if self.links.insert(name, (target, hard)).is_some() {
            return Err(invalid("Duplicate SDK link"));
        }
        Ok(())
    }
    fn file(
        &mut self,
        name: PathBuf,
        reader: &mut impl Read,
        size: u64,
        mode: Option<u32>,
        cancel: &Cancel<'_>,
    ) -> CoreResult<()> {
        if name.as_os_str().is_empty() {
            return Err(invalid("Empty SDK file name"));
        }
        let dest = self.root.join(&name);
        fs::create_dir_all(dest.parent().unwrap()).map_err(io_error)?;
        let mut out = fs::File::create_new(dest).map_err(io_error)?;
        copy(reader, &mut out, size, cancel)?;
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::PermissionsExt;
            out.set_permissions(fs::Permissions::from_mode(mode & 0o777))
                .map_err(io_error)?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        self.files += 1;
        if let Some(kind) = component_zip(&name) {
            self.nested.push((name, kind));
        }
        Ok(())
    }
    fn finish(&self, roots: &[PathBuf], cancel: &Cancel<'_>) -> CoreResult<()> {
        if self.files == 0 {
            return Err(invalid("SDK archive contains no files"));
        }
        let mut links = Vec::new();
        for (name, (target, hard)) in &self.links {
            check(cancel)?;
            let dest = self.root.join(name);
            let mut source = target;
            let mut hops = 0;
            while let Some((next, _)) = self.links.get(source) {
                hops += 1;
                if hops > 64 {
                    return Err(invalid("Circular or excessively long SDK link"));
                }
                source = next;
            }
            let source = self.root.join(source);
            let boundary = roots
                .iter()
                .find(|p| dest.starts_with(p))
                .unwrap_or(&self.root);
            if !source.starts_with(boundary)
                || dest.starts_with(&source)
                || dest.try_exists().map_err(io_error)?
            {
                return Err(invalid(
                    "SDK link crosses a component boundary or conflicts with an entry",
                ));
            }
            let info = fs::symlink_metadata(&source)
                .map_err(|_| invalid("SDK link target does not exist inside the archive"))?;
            if !info.is_file() && (*hard || !info.is_dir()) {
                return Err(invalid("Invalid SDK link target type"));
            }
            links.push((dest, source, *hard, info.is_dir()));
        }
        for (dest, source, hard, dir) in links {
            check(cancel)?;
            if hard {
                fs::hard_link(source, dest).map_err(io_error)?;
            } else {
                let parent = dest.parent().unwrap();
                let common = parent.ancestors().find(|p| source.starts_with(p)).unwrap();
                let mut relative = PathBuf::new();
                for _ in parent.strip_prefix(common).unwrap().components() {
                    relative.push("..");
                }
                relative.push(source.strip_prefix(common).unwrap());
                symbolic_link(&relative, &dest, dir).map_err(io_error)?;
            }
        }
        Ok(())
    }
}

fn symbolic_link(source: &Path, dest: &Path, _directory: bool) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(source, dest)
    }
    #[cfg(windows)]
    {
        if _directory {
            std::os::windows::fs::symlink_dir(source, dest)
        } else {
            match std::os::windows::fs::symlink_file(source, dest) {
                Err(e) if e.raw_os_error() == Some(1314) => {
                    fs::hard_link(dest.parent().unwrap().join(source), dest)
                }
                r => r,
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (source, dest);
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

fn copy(
    reader: &mut impl Read,
    out: &mut impl Write,
    size: u64,
    cancel: &Cancel<'_>,
) -> CoreResult<()> {
    let mut buf = [0; DOWNLOAD_CHUNK];
    let mut total = 0;
    loop {
        check(cancel)?;
        let n = reader.read(&mut buf).map_err(io_error)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > size {
            return Err(invalid("SDK archive member exceeds its declared size"));
        }
        out.write_all(&buf[..n]).map_err(io_error)?;
    }
    if total != size {
        return Err(invalid("Truncated SDK archive member"));
    }
    Ok(())
}

fn tar_file(
    archive: &Path,
    tree: &mut Tree,
    limits: &mut Limits,
    cancel: &Cancel<'_>,
) -> CoreResult<()> {
    let file = fs::File::open(archive).map_err(io_error)?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut tar = tar::Archive::new(decoder);
    for entry in tar.entries().map_err(io_error)? {
        check(cancel)?;
        let mut entry = entry.map_err(io_error)?;
        let size = entry.size();
        limits.member(size)?;
        let kind = entry.header().entry_type();
        let name = resolve(entry.path().map_err(io_error)?.as_ref(), None)?;
        if kind.is_dir() {
            fs::create_dir_all(tree.root.join(name)).map_err(io_error)?;
        } else if kind.is_symlink() || kind.is_hard_link() {
            let target = entry
                .link_name()
                .map_err(io_error)?
                .ok_or_else(|| invalid("Missing tar link target"))?;
            tree.link(name, &target, kind.is_hard_link())?;
        } else if kind.is_file() {
            let mode = entry.header().mode().ok();
            tree.file(name, &mut entry, size, mode, cancel)?;
        } else {
            return Err(invalid("Unsupported SDK tar entry type"));
        }
    }
    // A tar reader stops at its zero blocks. Finish gzip too, including
    // trailer validation, before making this installation visible.
    let mut decoder = tar.into_inner();
    let mut tail = [0; DOWNLOAD_CHUNK];
    loop {
        check(cancel)?;
        let n = decoder.read(&mut tail).map_err(io_error)?;
        if n == 0 {
            break;
        }
        limits.bytes += n as u64;
        if limits.bytes > MAX_EXTRACTED_BYTES {
            return Err(invalid("Excessive SDK archive padding"));
        }
    }
    Ok(())
}

fn zip_file(
    archive: &Path,
    tree: &mut Tree,
    limits: &mut Limits,
    component: Option<(Kind, &Path)>,
    cancel: &Cancel<'_>,
) -> CoreResult<()> {
    let mut zip = zip::ZipArchive::new(fs::File::open(archive).map_err(io_error)?)
        .map_err(|e| invalid(format!("Invalid SDK zip: {e}")))?;
    if zip.len() > MAX_ARCHIVE_ENTRIES - limits.entries {
        return Err(invalid("Too many SDK zip entries"));
    }
    // Some mirrors put files directly in a per-component zip, others
    // already include the component directory.
    let prefix = component
        .map(|(kind, base)| {
            let wrapped = zip.file_names().any(|n| {
                let first = n
                    .trim_start_matches("./")
                    .split(['/', '\\'])
                    .next()
                    .unwrap_or_default();
                Kind::from_id(first).is_some_and(|k| k != Kind::Bundle)
            });
            if wrapped {
                base.to_owned()
            } else {
                base.join(kind.id())
            }
        })
        .unwrap_or_default();
    for i in 0..zip.len() {
        check(cancel)?;
        let mut entry = zip
            .by_index(i)
            .map_err(|e| invalid(format!("Invalid SDK zip entry: {e}")))?;
        let size = entry.size();
        limits.member(size)?;
        let name = prefix.join(resolve(Path::new(entry.name()), None)?);
        let mode = entry.unix_mode();
        if entry.is_symlink() {
            if size > MAX_LINK {
                return Err(invalid("Excessive SDK zip link length"));
            }
            let mut buf = Vec::with_capacity(size as usize);
            copy(&mut entry, &mut buf, size, cancel)?;
            let target = std::str::from_utf8(&buf).map_err(|_| invalid("Invalid SDK zip link"))?;
            tree.link(name, Path::new(target), false)?;
        } else if entry.is_dir() {
            fs::create_dir_all(tree.root.join(name)).map_err(io_error)?;
        } else if mode.is_some_and(|m| !matches!(m & 0o170000, 0 | 0o100000)) {
            return Err(invalid("Unsupported SDK zip entry type"));
        } else {
            tree.file(name, &mut entry, size, mode, cancel)?;
        }
    }
    Ok(())
}

fn has_components(root: &Path) -> bool {
    Kind::ALL.into_iter().any(|k| root.join(k.id()).is_dir())
}

fn component_root(tree: &Tree) -> CoreResult<PathBuf> {
    if !has_components(&tree.root) {
        let mut children = fs::read_dir(&tree.root).map_err(io_error)?;
        if let Some(child) = children.next().transpose().map_err(io_error)?
            && children.next().transpose().map_err(io_error)?.is_none()
            && child.file_type().map_err(io_error)?.is_dir()
            && has_components(&child.path())
        {
            return Ok(child.path());
        }
    }
    Ok(tree.root.clone())
}

pub(super) fn prepare(
    archive: &Path,
    work: &Path,
    wanted: &[Kind],
    cancel: &Cancel<'_>,
) -> CoreResult<Vec<PathBuf>> {
    check(cancel)?;
    let mut magic = [0; 2];
    fs::File::open(archive)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map_err(io_error)?;
    let mut limits = Limits::default();
    let mut tree = Tree::new(work.join("payload"))?;
    if magic == [0x1f, 0x8b] {
        tar_file(archive, &mut tree, &mut limits, cancel)?;
    } else {
        zip_file(archive, &mut tree, &mut limits, None, cancel)?;
    }
    let bundle = wanted == [Kind::Bundle];
    // A custom mirror can mix flat component directories with zipped ones.
    // Files inside an existing component (such as project template ZIPs) are
    // part of it, not additional components of the SDK.
    let outer = component_root(&tree)?;
    let source = tree.root.clone();
    let mixed = has_components(&outer);
    let mut archives = std::mem::take(&mut tree.nested);
    if mixed {
        archives.retain(|(path, _)| {
            let file = source.join(path);
            !Kind::ALL
                .into_iter()
                .any(|k| file.starts_with(outer.join(k.id())))
        });
    }
    let nested = !archives.is_empty();
    if nested {
        let prefix = if mixed {
            outer.strip_prefix(&source).unwrap()
        } else {
            tree.finish(&[], cancel)?;
            tree = Tree::new(work.join("components"))?;
            Path::new("")
        };
        for (path, kind) in archives {
            check(cancel)?;
            let file = source.join(&path);
            if for_host(&path) && (bundle || wanted.contains(&kind)) {
                zip_file(&file, &mut tree, &mut limits, Some((kind, prefix)), cancel)?;
            }
            fs::remove_file(file).map_err(io_error)?;
            if mixed {
                tree.files -= 1;
            }
        }
    }
    let base = component_root(&tree)?;
    let roots = if bundle || (!nested && wanted.len() == 1 && !has_components(&base)) {
        vec![base]
    } else {
        wanted
            .iter()
            .map(|kind| {
                let path = base.join(kind.id());
                if !path.is_dir()
                    || fs::read_dir(&path)
                        .map_err(io_error)?
                        .next()
                        .transpose()
                        .map_err(io_error)?
                        .is_none()
                {
                    return Err(invalid(format!(
                        "Missing SDK component for this platform: {}",
                        kind.id()
                    )));
                }
                Ok(path)
            })
            .collect::<CoreResult<Vec<_>>>()?
    };
    tree.finish(&roots, cancel)?;
    Ok(roots)
}
