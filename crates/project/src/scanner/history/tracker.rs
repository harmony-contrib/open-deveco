//! A notify removal is too late to read the original bytes. Keep a bounded
//! last-seen copy of watched project entries, and persist only actual losses.
//! All scanning and SQLite writes run off the UI thread.
use super::*;
use crate::db::ProjectDb;
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    thread,
    time::SystemTime,
};

#[derive(Default, Debug)]
pub(crate) struct Tracker(Mutex<Option<Worker>>);

#[derive(Debug)]
enum Request {
    Refresh,
    Forget(Vec<PathBuf>),
    Flush(PathBuf, Sender<CoreResult<()>>),
}

type Pending = Arc<Mutex<Option<BTreeSet<PathBuf>>>>;
#[derive(Debug)]
struct Worker {
    send: Sender<Request>,
    pending: Pending,
    stop: Arc<AtomicBool>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Tracker {
    pub(crate) fn start(&self, db: &ProjectDb, roots: &[PathBuf]) -> CoreResult<()> {
        let roots = roots
            .iter()
            .map(|p| entries::directory(p))
            .collect::<CoreResult<Vec<_>>>()?;
        let db = db.clone();
        let (send, receive) = mpsc::channel();
        let pending: Pending = Default::default();
        let stop = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            send,
            pending: Arc::clone(&pending),
            stop: Arc::clone(&stop),
        };
        thread::Builder::new()
            .name("local-history".into())
            .spawn(move || {
                let mut caches: Vec<_> = roots
                    .into_iter()
                    .map(|root| Cache::new(root, Arc::clone(&stop)))
                    .collect();
                for cache in &mut caches {
                    cache.refresh(&db, &[]);
                }
                for request in receive {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    match request {
                        Request::Forget(paths) => {
                            for cache in &mut caches {
                                cache
                                    .files
                                    .retain(|path, _| !paths.iter().any(|p| path.starts_with(p)));
                                cache.recount();
                            }
                        }
                        Request::Refresh => {
                            let paths: Vec<_> = pending
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .take()
                                .unwrap_or_default()
                                .into_iter()
                                .collect();
                            for cache in &mut caches {
                                cache.refresh(&db, &paths);
                            }
                        }
                        Request::Flush(root, reply) => {
                            let result = caches
                                .iter_mut()
                                .find(|cache| cache.root == root)
                                .map_or(Ok(()), |cache| cache.record_missing(&db));
                            let _ = reply.send(result);
                        }
                    }
                }
            })
            .map_err(io)?;
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(worker);
        Ok(())
    }
    fn sender(&self) -> Option<Sender<Request>> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|w| w.send.clone())
    }
    pub(crate) fn changed(&self, paths: &[PathBuf]) {
        // Keep at most one pending filesystem scan even during a build.
        // An empty batch invalidates every cached path.
        let worker = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(worker) = worker.as_ref() else {
            return;
        };
        let mut pending = worker.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entries) = &mut *pending {
            if paths.is_empty() || entries.len() + paths.len() > 256 {
                entries.clear();
            } else if !entries.is_empty() {
                entries.extend(paths.iter().cloned());
            }
        } else {
            *pending = Some(paths.iter().cloned().collect());
            if let Err(e) = worker.send.send(Request::Refresh) {
                log::warn!("Local History: {e}");
            }
        }
    }
    pub(super) fn forget(&self, paths: Vec<PathBuf>) {
        if let Some(send) = self.sender()
            && let Err(e) = send.send(Request::Forget(paths))
        {
            log::warn!("Local History: {e}");
        }
    }
    pub(crate) fn flush(&self, root: &Path) -> CoreResult<()> {
        if let Some(send) = self.sender() {
            let (reply, response) = mpsc::channel();
            send.send(Request::Flush(entries::directory(root)?, reply))
                .map_err(io)?;
            response.recv().map_err(io)??;
        }
        Ok(())
    }
}

struct Cache {
    root: PathBuf,
    files: BTreeMap<PathBuf, (Snapshot, Option<SystemTime>)>,
    stop: Arc<AtomicBool>,
    bytes: usize,
}
impl Cache {
    const LIMIT: usize = 64 * 1024 * 1024;
    fn new(root: PathBuf, stop: Arc<AtomicBool>) -> Self {
        Self {
            root,
            stop,
            files: Default::default(),
            bytes: 0,
        }
    }
    fn recount(&mut self) {
        self.bytes = self.files.values().map(|(s, _)| s.bytes.len()).sum();
    }
    fn record_missing(&mut self, db: &ProjectDb) -> CoreResult<()> {
        if !self.root.is_dir() {
            return Ok(());
        }
        let removed: Vec<_> = self
            .files
            .iter()
            .filter_map(|(path, (item, _))| {
                if !matches!(path.symlink_metadata(), Err(e) if e.kind()==ErrorKind::NotFound) {
                    return None;
                }
                Some(Snapshot {
                    kind: item.kind,
                    encoding: item.encoding,
                    path: item.path.clone(),
                    bytes: item.bytes.clone(),
                })
            })
            .collect();
        if removed.is_empty() {
            return Ok(());
        }
        db.record_history(&self.root, &removed, None, true)?;
        for entry in removed {
            self.files.remove(&self.root.join(entry.path));
            self.bytes -= entry.bytes.len();
        }
        Ok(())
    }

    fn refresh(&mut self, db: &ProjectDb, paths: &[PathBuf]) {
        if self.stop.load(Ordering::Acquire) {
            return;
        }
        let full = paths.is_empty();
        if (full
            || paths
                .iter()
                .any(|path| path.starts_with(&self.root) && !path.exists()))
            && let Err(e) = self.record_missing(db)
        {
            log::warn!("Local History: {e}");
        }
        if full {
            match files::list_project_files(&self.root) {
                Ok(entries) => {
                    for entry in entries {
                        if self.stop.load(Ordering::Acquire) {
                            return;
                        }
                        self.read(Path::new(&entry.relative_path), true);
                    }
                }
                Err(e) => log::warn!("Local History baseline: {e}"),
            }
        } else {
            for path in paths {
                if let Ok(rel) = path.strip_prefix(&self.root) {
                    self.read(rel, false);
                }
            }
        }
    }
    fn read(&mut self, rel: &Path, check_stamp: bool) {
        if excluded(rel) {
            return;
        }
        let path = self.root.join(rel);
        let Ok(meta) = path.symlink_metadata() else {
            return;
        };
        let stamp = meta.modified().ok();
        let previous = self.files.get(&path).map_or(0, |(old, _)| old.bytes.len());
        if check_stamp
            && self.files.get(&path).is_some_and(|(old, time)| {
                old.kind == Kind::Directory && meta.is_dir()
                    || old.kind != Kind::Directory
                        && meta.is_file()
                        && previous == meta.len() as usize
                        && stamp.is_some()
                        && *time == stamp
            })
        {
            return;
        }
        let allowance = (Self::LIMIT - self.bytes + previous).min(4 * 1024 * 1024);
        if self.files.len() >= MAX_ENTRIES && !self.files.contains_key(&path)
            || meta.len() > allowance as u64 && !meta.is_dir()
        {
            if self.files.remove(&path).is_some() {
                self.bytes -= previous;
            }
            return;
        }
        if entries::resolve(&self.root, rel).is_err() {
            return;
        }
        match snapshot(&path, rel, allowance) {
            Ok(entry) => {
                self.bytes = self.bytes - previous + entry.bytes.len();
                self.files.insert(path, (entry, stamp));
            }
            Err(e) => log::warn!("Local History baseline: {e}"),
        }
    }
}
