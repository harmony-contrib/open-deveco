//! Watch user-edited host configuration files and reload them without an IDE restart.
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{path::Path, sync::mpsc, thread, time::Duration};

pub(super) struct WatcherHandle {
    _watcher: RecommendedWatcher,
}

pub(super) fn watch_file(
    path: &Path,
    reload: impl FnMut() + Send + 'static,
) -> Option<WatcherHandle> {
    let name = path.file_name()?.to_os_string();
    let directory = path.parent()?.to_path_buf();
    let (tx, rx) = mpsc::channel::<()>();
    let watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
        let Ok(event) = result else {
            return;
        };
        if !matches!(
            event.kind,
            EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) | EventKind::Any
        ) {
            return;
        }
        if event
            .paths
            .iter()
            .any(|changed| changed.file_name() == Some(name.as_os_str()))
        {
            let _ = tx.send(());
        }
    })
    .map_err(|error| log::warn!("Cannot watch {}: {error}", path.display()))
    .ok()?;
    let mut watcher = watcher;
    if let Err(error) = watcher.watch(&directory, RecursiveMode::NonRecursive) {
        log::warn!("Cannot watch {}: {error}", directory.display());
        return None;
    }
    let mut reload = reload;
    thread::Builder::new()
        .name("open-deveco-config-watch".into())
        .spawn(move || {
            while rx.recv().is_ok() {
                thread::sleep(Duration::from_millis(150));
                while rx.try_recv().is_ok() {}
                reload();
            }
        })
        .ok()?;
    Some(WatcherHandle { _watcher: watcher })
}
