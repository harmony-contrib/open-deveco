//! Worktree-local metadata. Changelists do not toggle the user's index. Only
//! explicit, reviewed Commit and Shelve actions can affect Git state.
mod selection;
use super::{MAX_BYTES, MAX_CHANGES, Repository, invalid, repository_root, review};
use open_deveco_core::{
    CoreError, CoreResult,
    change_lists::{Assignment, Block, Item, List, Request, Snapshot},
    plugin::{ChangeKind, VcsChange},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::Path,
};

fn io(e: std::io::Error) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Lists {
    lists: Vec<List>,
    active: u64,
    next: u64,
    files: BTreeMap<String, Assignment>,
}

impl Default for Lists {
    fn default() -> Self {
        Self {
            lists: vec![List::default()],
            active: 0,
            next: 1,
            files: BTreeMap::new(),
        }
    }
}

impl Lists {
    fn open(path: &Path) -> CoreResult<Self> {
        let meta = match path.symlink_metadata() {
            Ok(m) if m.is_file() => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(io(e)),
            _ => return Err(invalid("Invalid changelist file")),
        };
        if meta.len() > MAX_BYTES as u64 {
            return Err(invalid("Changelist file is too large"));
        }
        let db: Self =
            serde_json::from_reader(fs::File::open(path).map_err(io)?.take(MAX_BYTES as u64))
                .map_err(|_| invalid("Invalid changelist data"))?;
        let ids = db.lists.iter().map(|l| l.id).collect::<BTreeSet<_>>();
        if !ids.contains(&db.active)
            || ids.len() != db.lists.len()
            || ids.iter().any(|id| *id >= db.next)
            || db
                .files
                .values()
                .any(|a| !ids.contains(&a.list) || a.blocks.values().any(|id| !ids.contains(id)))
        {
            return Err(invalid("Invalid changelist references"));
        }
        Ok(db)
    }
    fn save(&self, path: &Path) -> CoreResult<()> {
        let bytes = serde_json::to_vec(self).map_err(|e| CoreError::Internal(e.to_string()))?;
        if bytes.len() > MAX_BYTES {
            return Err(invalid("Changelist file is too large"));
        }
        let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(io)?;
        temp.write_all(&bytes).map_err(io)?;
        temp.as_file().sync_all().map_err(io)?;
        temp.persist(path).map_err(|e| io(e.error))?;
        Ok(())
    }

    fn list(&self, id: u64) -> CoreResult<&List> {
        self.lists
            .iter()
            .find(|l| l.id == id)
            .ok_or_else(|| invalid("Changelist no longer exists"))
    }

    fn edit(&mut self, id: u64, name: &str, comment: &str, activate: bool) -> CoreResult<()> {
        let name = name.trim();
        if name.is_empty()
            || name.len() > 240
            || name.chars().any(char::is_control)
            || comment.len() > 8192
            || comment.contains('\0')
            || self.lists.iter().any(|l| {
                l.id != id
                    && (l.name.eq_ignore_ascii_case(name)
                        || (l.name.is_empty() && name.eq_ignore_ascii_case("Changes")))
            })
        {
            return Err(invalid("Enter a unique changelist name"));
        }
        let target = self
            .lists
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or_else(|| invalid("Changelist no longer exists"))?;
        target.name = name.into();
        target.comment = comment.into();
        if activate {
            self.active = id;
        }
        Ok(())
    }

    fn delete(&mut self, id: u64) -> CoreResult<()> {
        self.list(id)?;
        if self.lists.len() <= 1 {
            return Err(invalid("Keep at least one changelist"));
        }
        self.lists.retain(|l| l.id != id);
        if self.active == id {
            self.active = self.lists[0].id
        }
        for file in self.files.values_mut() {
            if file.list == id {
                file.list = self.active
            }
            for block in file.blocks.values_mut() {
                if *block == id {
                    *block = self.active
                }
            }
            file.blocks.retain(|_, v| *v != file.list);
        }
        Ok(())
    }

    fn sync(&mut self, changes: &[VcsChange]) {
        let mut previous = std::mem::take(&mut self.files);
        for change in changes
            .iter()
            .filter(|c| c.status != ChangeKind::Conflicted)
        {
            self.files.entry(change.path.clone()).or_insert_with(|| {
                previous
                    .remove(&change.path)
                    .or_else(|| change.previous.as_ref().and_then(|p| previous.remove(p)))
                    .unwrap_or(Assignment {
                        list: self.active,
                        ..Default::default()
                    })
            });
        }
    }

    fn blocks(
        &self,
        repo: &Repository<'_>,
        changes: &[VcsChange],
        path: &str,
    ) -> CoreResult<Vec<Block>> {
        let assigned = self
            .files
            .get(path)
            .ok_or_else(|| invalid("File is no longer modified"))?;
        selection::blocks(repo, changes, path, assigned)
    }

    fn assign(
        &mut self,
        repo: &Repository<'_>,
        changes: &[VcsChange],
        item: &Item,
        id: u64,
    ) -> CoreResult<()> {
        self.list(id)?;
        let path = &item.path;
        repo.check_path(path)?;
        if let Some(key) = &item.block {
            let blocks = self.blocks(repo, changes, path)?;
            if !blocks.iter().any(|h| &h.id == key) {
                return Err(invalid("The diff changed. Select the hunk again."));
            }
            let file = self.files.get_mut(path).unwrap();
            file.blocks.insert(key.clone(), id);
            file.blocks.retain(|_, v| *v != file.list);
            if blocks
                .iter()
                .all(|h| file.blocks.get(&h.id).copied().unwrap_or(file.list) == id)
            {
                file.list = id;
                file.blocks.clear();
            }
        } else {
            let file = self
                .files
                .get_mut(path)
                .ok_or_else(|| invalid("File is no longer modified"))?;
            file.list = id;
            file.blocks.clear();
        }
        Ok(())
    }
}

pub(crate) fn execute(root: &Path, request: &Request) -> CoreResult<Snapshot> {
    let root = repository_root(root)?;
    let repo = Repository(&root);
    let _guard = review::WRITES
        .lock()
        .map_err(|_| invalid("Git transaction unavailable"))?;
    let dir = repo.git(&["rev-parse", "--absolute-git-dir"])?;
    let path = Path::new(dir.trim_end_matches(['\r', '\n'])).join("open-deveco-changelists.json");
    let mut db = Lists::open(&path)?;
    let original = db.clone();
    let changes = repo.status()?;
    db.sync(&changes);
    let mut out = Snapshot::default();
    match request {
        Request::Refresh => {}
        Request::Create {
            name,
            comment,
            activate,
            item,
        } => {
            let id = db.next;
            db.next = id
                .checked_add(1)
                .ok_or_else(|| invalid("No changelist ID available"))?;
            db.lists.push(List {
                id,
                ..Default::default()
            });
            db.edit(id, name, comment, *activate)?;
            if let Some(item) = item {
                db.assign(&repo, &changes, item, id)?
            }
        }
        Request::Edit {
            list,
            name,
            comment,
            activate,
        } => db.edit(*list, name, comment, *activate)?,
        Request::Activate(id) => db.active = db.list(*id)?.id,
        Request::Delete(id) => db.delete(*id)?,
        Request::Move {
            item,
            list,
            activate,
        } => {
            db.assign(&repo, &changes, item, *list)?;
            if *activate {
                db.active = *list;
            }
        }
        Request::Blocks(path) => out.blocks = db.blocks(&repo, &changes, path)?,
        Request::Check { list, action } => {
            let plan = selection::prepare(&repo, &db, &changes, *list, action)?;
            out.sources = Some(plan.sources(&repo)?);
        }
        Request::Preview { list, action } => {
            out.review = Some(selection::prepare(&repo, &db, &changes, *list, action)?.review);
        }
        Request::Apply(expected) => {
            let plan = selection::prepare(&repo, &db, &changes, expected.list, &expected.action)?;
            if &plan.review != expected {
                return Err(invalid("Review expired. Review the changelist again."));
            }
            plan.apply(&repo, &mut db)?;
            db.sync(&repo.status()?);
        }
    }
    // Merely opening ordinary Git projects must not create a metadata file.
    if db != original && (db.next > 1 || path.exists() || matches!(request, Request::Edit { .. })) {
        db.save(&path)?;
    }
    out.active = db.active;
    out.lists = db.lists;
    out.files = db.files;
    Ok(out)
}
