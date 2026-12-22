//! Plan every destination before starting HDC. No user path goes to HDC:
//! incoming data is staged privately, then published relative to opened folders.
use super::*;
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, Metadata, OpenOptions};
use open_deveco_core::{
    DebugFiles, DeviceDownload, DownloadChoice as Choice, DownloadResult, TaskContext,
};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fs, io, path::PathBuf, sync::Arc};

type List<'a> = dyn FnMut(&str) -> CoreResult<Vec<Entry>> + 'a;
type Read<'a> = dyn FnMut(&str, &Path) -> CoreResult<()> + 'a;
type Identity = (u64, u64);
fn identity(m: &Metadata) -> Identity {
    (m.dev(), m.ino())
}

#[derive(PartialEq, Eq)]
enum Local {
    Free,
    Directory(Identity),
    File(Identity, [u8; 32]),
    Protected,
    Duplicate,
}

fn open_root(path: &Path) -> CoreResult<Dir> {
    if !path.is_absolute() {
        return Err(invalid("Expected an absolute download directory"));
    }
    let dir = if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        Dir::open_ambient_dir(parent, cap_std::ambient_authority())
            .and_then(|d| d.open_dir_nofollow(name))
    } else {
        Dir::open_ambient_dir(path, cap_std::ambient_authority())
    }
    .map_err(failed)?;
    if dir.dir_metadata().map_err(failed)?.permissions().readonly() {
        return Err(invalid("Read-only destination folder"));
    }
    Ok(dir)
}

fn inspect(dir: &Dir, name: &str, is_dir: bool) -> CoreResult<Local> {
    let meta = match dir.symlink_metadata(name) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Local::Free),
        Err(e) => return Err(failed(e)),
    };
    if meta.permissions().readonly() {
        return Ok(Local::Protected);
    }
    if is_dir && meta.is_dir() {
        return Ok(Local::Directory(identity(&meta)));
    }
    if is_dir || !meta.is_file() || meta.nlink() != 1 {
        return Ok(Local::Protected);
    }
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let mut file = match dir.open_with(name, &opts) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Ok(Local::Protected),
        Err(e) => return Err(failed(e)),
    };
    let opened = file.metadata().map_err(failed)?;
    if !opened.is_file() || opened.nlink() != 1 || identity(&opened) != identity(&meta) {
        return Err(invalid("Destination changed"));
    }
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).map_err(failed)?;
    Ok(Local::File(identity(&opened), hash.finalize().into()))
}

fn key(name: &str) -> String {
    if cfg!(any(windows, target_os = "macos")) {
        name.to_lowercase()
    } else {
        name.to_owned()
    }
}

fn alternate(
    name: &str,
    is_dir: bool,
    parent: Option<&Dir>,
    reserved: &mut HashSet<String>,
) -> CoreResult<String> {
    let (base, suffix) = if !is_dir
        && let Some((base, ext)) = name.rsplit_once('.')
        && !base.is_empty()
    {
        (base, format!(".{ext}"))
    } else {
        (name, String::new())
    };
    for n in 1..=100_000 {
        let candidate = format!("{base} ({n}){suffix}");
        if !reserved.insert(key(&candidate)) {
            continue;
        }
        if let Some(dir) = parent {
            match dir.symlink_metadata(&candidate) {
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(failed(e)),
            }
        }
        return Ok(candidate);
    }
    Err(invalid("No unique local name available"))
}

struct Item {
    remote: String,
    name: String,
    alternate: Option<String>,
    local: Local,
    children: Option<Vec<Item>>,
}
struct Plan {
    root: PathBuf,
    root_id: Identity,
    conflicts: Vec<PathBuf>,
    can_replace: bool,
    skipped: usize,
    task: TaskContext,
}

impl Plan {
    fn new(root: &Path, task: TaskContext) -> CoreResult<(Self, Dir)> {
        let dir = open_root(root)?;
        Ok((
            Self {
                root: root.into(),
                root_id: identity(&dir.dir_metadata().map_err(failed)?),
                conflicts: vec![],
                can_replace: true,
                skipped: 0,
                task,
            },
            dir,
        ))
    }

    fn scan(
        &mut self,
        entries: Vec<Entry>,
        folder: Option<&Dir>,
        relative: &Path,
        list: &mut List<'_>,
    ) -> CoreResult<Vec<Item>> {
        if relative.components().count() > 128 {
            return Err(invalid("Download tree too deep"));
        }
        let mut reserved = entries.iter().map(|e| key(&e.name)).collect::<HashSet<_>>();
        let mut names = HashSet::new();
        let mut items = Vec::new();
        for entry in entries {
            self.task.check()?;
            validate(&entry.path, false)?;
            if is_symlink(&entry) || (!entry.is_dir && !entry.permissions.starts_with('-')) {
                self.skipped += 1;
                continue;
            }
            let name = entry.name;
            if !safe_entry_name(&name)
                || name.trim() != name
                || (cfg!(windows) && name.ends_with('.'))
            {
                return Err(invalid("Unsafe device entry name"));
            }
            let path = relative.join(&name);
            let local = if !names.insert(key(&name)) {
                Local::Duplicate
            } else if let Some(dir) = folder {
                inspect(dir, &name, entry.is_dir)?
            } else {
                Local::Free
            };
            let alternate = if matches!(local, Local::Free | Local::Directory(_)) {
                None
            } else {
                self.conflicts.push(self.root.join(&path));
                self.can_replace &= matches!(local, Local::File(..));
                Some(alternate(&name, entry.is_dir, folder, &mut reserved)?)
            };
            let children = if entry.is_dir {
                let child = if let (Some(parent), Local::Directory(id)) = (folder, &local) {
                    let dir = parent.open_dir_nofollow(&name).map_err(failed)?;
                    if identity(&dir.dir_metadata().map_err(failed)?) != *id {
                        return Err(invalid("Download folder changed"));
                    }
                    Some(dir)
                } else {
                    None
                };
                let children = list(&entry.path)?;
                if children
                    .iter()
                    .any(|e| e.path != format!("{}/{}", entry.path, e.name))
                {
                    return Err(invalid("Invalid device child"));
                }
                Some(self.scan(children, child.as_ref(), &path, list)?)
            } else {
                None
            };
            items.push(Item {
                remote: entry.path,
                name,
                alternate,
                local,
                children,
            });
        }
        Ok(items)
    }

    // An earlier component may have been moved while HDC was reading.
    fn verify_folder(&self, dir: &Dir, relative: &Path) -> CoreResult<()> {
        self.task.check()?;
        let mut current = open_root(&self.root)?;
        if identity(&current.dir_metadata().map_err(failed)?) != self.root_id {
            return Err(invalid("Selected folder changed"));
        }
        for part in relative {
            current = current.open_dir_nofollow(part).map_err(failed)?;
        }
        let current_meta = current.dir_metadata().map_err(failed)?;
        if current_meta.permissions().readonly()
            || identity(&current_meta) != identity(&dir.dir_metadata().map_err(failed)?)
        {
            return Err(invalid("Download folder changed"));
        }
        Ok(())
    }

    fn run(
        &self,
        items: &[Item],
        choice: Choice,
        read: &mut Read<'_>,
    ) -> CoreResult<DownloadResult> {
        self.task.check()?;
        if choice == Choice::Replace && !self.can_replace {
            return Err(invalid(
                "Cannot replace links, protected files or duplicate names",
            ));
        }
        let root = open_root(&self.root)?;
        if identity(&root.dir_metadata().map_err(failed)?) != self.root_id {
            return Err(invalid("Selected folder changed"));
        }
        let mut result = DownloadResult {
            skipped: self.skipped,
            ..Default::default()
        };
        let mut job = Job {
            plan: self,
            choice,
            read,
            result: &mut result,
        };
        job.write(&root, Path::new(""), items)?;
        Ok(result)
    }
}

struct Job<'a, 'b> {
    plan: &'a Plan,
    choice: Choice,
    read: &'a mut Read<'b>,
    result: &'a mut DownloadResult,
}

impl Job<'_, '_> {
    fn write(&mut self, dir: &Dir, relative: &Path, items: &[Item]) -> CoreResult<()> {
        for item in items {
            self.plan.task.check()?;
            let (name, expected) = match (&item.alternate, self.choice) {
                (Some(_), Choice::Skip) => {
                    self.result.skipped += 1;
                    continue;
                }
                (Some(new), Choice::KeepBoth) => (new, &Local::Free),
                _ => (&item.name, &item.local),
            };
            let path = relative.join(name);
            let outcome: CoreResult<()> = (|| {
                if let Some(children) = &item.children {
                    self.plan.verify_folder(dir, relative)?;
                    if *expected == Local::Free {
                        dir.create_dir(name).map_err(failed)?;
                    }
                    let child = dir.open_dir_nofollow(name).map_err(failed)?;
                    if let Local::Directory(id) = expected
                        && identity(&child.dir_metadata().map_err(failed)?) != *id
                    {
                        return Err(invalid("Download folder changed"));
                    }
                    self.write(&child, &path, children)?;
                    if children.is_empty() && *expected == Local::Free {
                        self.result.saved += 1;
                    }
                } else {
                    let tmp = tempfile::tempdir().map_err(failed)?;
                    let src = tmp.path().join("download");
                    (self.read)(&item.remote, &src)?;
                    self.plan.task.check()?;
                    if !src.symlink_metadata().map_err(failed)?.is_file() {
                        return Err(invalid("Expected a device file"));
                    }
                    self.plan.verify_folder(dir, relative)?;
                    publish(dir, name, expected, &src, || {
                        self.plan.verify_folder(dir, relative)
                    })?;
                    self.result.saved += 1;
                }
                if name != &item.name {
                    self.result.renamed.push(self.plan.root.join(&path));
                }
                Ok(())
            })();
            if let Err(error) = outcome {
                self.plan.task.check()?;
                self.result
                    .failures
                    .push(format!("{} · {error}", path.display()));
            }
        }
        Ok(())
    }
}

fn publish(
    dir: &Dir,
    name: &str,
    expected: &Local,
    source: &Path,
    verify: impl Fn() -> CoreResult<()>,
) -> CoreResult<()> {
    let temp = format!(".ode-{}", uuid::Uuid::new_v4().simple());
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
    let mut staged = dir.open_with(&temp, &options).map_err(failed)?;
    let result = (|| {
        io::copy(&mut fs::File::open(source).map_err(failed)?, &mut staged).map_err(failed)?;
        #[cfg(unix)]
        if matches!(expected, Local::File(..)) {
            use cap_std::fs::{Permissions, PermissionsExt};
            let permissions = dir.symlink_metadata(name).map_err(failed)?.permissions();
            staged
                .set_permissions(Permissions::from_mode(permissions.mode() & 0o777))
                .map_err(failed)?;
        }
        staged.sync_all().map_err(failed)?;
        let id = identity(&staged.metadata().map_err(failed)?);
        drop(staged);
        let meta = dir.symlink_metadata(&temp).map_err(failed)?;
        if !meta.is_file() || meta.nlink() != 1 || identity(&meta) != id {
            return Err(invalid("Temporary file changed"));
        }
        verify()?;
        if *expected == Local::Free {
            // A concurrent creator wins. An unconfirmed file is never replaced.
            dir.hard_link(&temp, dir, name).map_err(failed)?;
        } else {
            if inspect(dir, name, false)? != *expected {
                return Err(invalid("File changed after confirmation"));
            }
            verify()?;
            dir.rename(&temp, dir, name).map_err(failed)?;
        }
        Ok(())
    })();
    if *expected == Local::Free || result.is_err() {
        dir.remove_file(&temp).map_err(failed)?;
    }
    result
}

fn exact(
    remote: &str,
    local: &Path,
    directory: bool,
    list: &mut List<'_>,
    read: &mut Read<'_>,
) -> CoreResult<()> {
    let parent = local
        .parent()
        .ok_or_else(|| invalid("Missing download folder"))?;
    let name = local
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(|| invalid("Missing download filename"))?;
    let (mut plan, dir) = Plan::new(parent, TaskContext::default())?;
    let entry = Entry {
        name: name.to_owned(),
        path: remote.into(),
        is_dir: directory,
        size: 0,
        modified: String::new(),
        permissions: if directory { "d" } else { "-" }.into(),
    };
    let items = plan.scan(vec![entry], Some(&dir), Path::new(""), list)?;
    if !plan.conflicts.is_empty() {
        return Err(invalid("Download requires conflict resolution"));
    }
    let result = plan.run(&items, Choice::Skip, read)?;
    if !result.failures.is_empty() {
        return Err(failed(result.failures.join("\n")));
    }
    Ok(())
}
pub(super) fn tree(
    remote: &str,
    local: &Path,
    list: &mut List<'_>,
    read: &mut Read<'_>,
) -> CoreResult<()> {
    exact(remote, local, true, list, read)
}
pub(super) fn single(remote: &str, local: &Path, read: &mut Read<'_>) -> CoreResult<()> {
    exact(remote, local, false, &mut |_| unreachable!(), read)
}

struct Download {
    plan: Plan,
    items: Vec<Item>,
    source: Source,
}
enum Source {
    Normal(Box<Settings>, String),
    Debug(Box<sandbox::Browser>),
}
impl DeviceDownload for Download {
    fn conflicts(&self) -> &[PathBuf] {
        &self.plan.conflicts
    }
    fn can_replace(&self) -> bool {
        self.plan.can_replace
    }
    fn save(&self, choice: Choice) -> CoreResult<DownloadResult> {
        self.plan.run(
            &self.items,
            choice,
            &mut |remote, local| match &self.source {
                Source::Normal(tc, id) => transfer(tc, id, local, remote, false),
                Source::Debug(files) => files.read(remote, local, u64::MAX),
            },
        )
    }
}

pub(crate) fn prepare(
    tc: Settings,
    id: &str,
    bundle: Option<&str>,
    selection: &[Entry],
    destination: &Path,
    task: &TaskContext,
) -> CoreResult<Arc<dyn DeviceDownload>> {
    task.check()?;
    device(id)?;
    let source = match bundle {
        Some(bundle) => Source::Debug(Box::new(sandbox::open(tc, id, bundle, task)?)),
        None => Source::Normal(Box::new(tc), id.to_owned()),
    };
    let mut entries = selection.to_owned();
    let root = if let [entry] = entries.as_mut_slice()
        && !entry.is_dir
    {
        entry.name = destination
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| invalid("Invalid local filename"))?
            .to_owned();
        destination
            .parent()
            .ok_or_else(|| invalid("Missing target folder"))?
    } else {
        destination
    };
    let (mut plan, dir) = Plan::new(root, task.clone())?;
    let items = plan.scan(
        entries,
        Some(&dir),
        Path::new(""),
        &mut |remote| match &source {
            Source::Normal(tc, id) => list(tc, id, remote),
            Source::Debug(files) => files.list(remote),
        },
    )?;
    Ok(Arc::new(Download {
        plan,
        items,
        source,
    }))
}

#[cfg(test)]
mod tests;
