//! The UI only records snapshots. A worker flushes pending edits on the
//! next query. In particular the UI never waits on a transport mutex.
use super::*;
use std::{
    collections::BTreeMap,
    sync::{Mutex, Weak},
};

#[derive(Default)]
pub(crate) struct LspState {
    buffers: Mutex<Buffers>,
    sent: Mutex<Sent>,
}

#[derive(Clone, Default)]
pub(super) struct Buffers {
    root: Option<PathBuf>,
    files: BTreeMap<PathBuf, Arc<str>>,
    pub product: Option<String>,
    pub native: Option<Arc<Native>>,
}

#[derive(Default)]
struct Sent {
    peer: Weak<crate::Connection>,
    last: Buffers,
}

impl Buffers {
    pub fn current(&self, root: &Path) -> bool {
        self.root.as_deref() == Some(root)
    }
    pub fn select(&mut self, root: &Path) {
        if self.root.as_deref() != Some(root) {
            *self = Self {
                root: Some(root.to_owned()),
                ..Self::default()
            };
        }
    }

    pub fn edit(&mut self, file: &Path, content: &str) {
        if LanguageId::builtin(file).is_some()
            && self.root.as_ref().is_some_and(|r| allowed(r, file))
        {
            self.files.insert(file.to_owned(), Arc::from(content));
        }
    }

    pub fn close(&mut self, file: &Path) {
        self.files.remove(file);
    }

    fn changes(
        &self,
        old: &Self,
        focus: Option<&Path>,
        relative: impl Fn(&Path) -> CoreResult<String>,
    ) -> CoreResult<Vec<Change>> {
        let mut delta = Vec::new();
        for file in old.files.keys() {
            if !self.files.contains_key(file) {
                delta.push(Change {
                    file: relative(file)?,
                    text: None,
                });
            }
        }
        for (file, content) in &self.files {
            if Some(file.as_path()) != focus
                && !old.files.get(file).is_some_and(|v| Arc::ptr_eq(v, content))
            {
                delta.push(Change {
                    file: relative(file)?,
                    text: Some(content.to_string()),
                });
            }
        }
        Ok(delta)
    }
}

impl LspState {
    pub(super) fn update(&self, action: impl FnOnce(&mut Buffers)) {
        action(&mut self.buffers.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub(super) fn paired(&self, root: &Path) -> bool {
        self.buffers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .root
            .as_deref()
            == Some(root)
    }

    pub(super) fn request<T: DeserializeOwned>(
        &self,
        client: &Client,
        peer: &Arc<crate::Connection>,
        focus: Option<&Path>,
        mut query: Query,
    ) -> CoreResult<T> {
        // A failed or superseded connection must not mark new buffers as delivered.
        let mut sent = self
            .sent
            .lock()
            .map_err(|_| invalid("Companion LSP unavailable"))?;
        let ensure_active = || {
            if client.lsp_peer().is_some_and(|c| Arc::ptr_eq(&c, peer)) {
                Ok(())
            } else {
                Err(invalid("LSP connection changed"))
            }
        };
        ensure_active()?;
        if !sent.peer.ptr_eq(&Arc::downgrade(peer)) {
            *sent = Sent {
                peer: Arc::downgrade(peer),
                ..Sent::default()
            };
        }
        let snapshot = self
            .buffers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if snapshot.root.as_deref() != Some(&peer.root) {
            return Err(invalid("LSP workspace changed"));
        }
        if let (
            Some(file),
            Query::Document {
                text, temporary, ..
            },
        ) = (focus, &mut query)
        {
            match snapshot.files.get(file) {
                Some(current) if current.as_ref() != text.as_str() => {
                    return Err(invalid("LSP document changed"));
                }
                Some(_) => {}
                None => *temporary = true,
            }
        }
        let changes = snapshot.changes(&sent.last, focus, |f| peer.relative(f))?;
        let native = snapshot
            .native
            .as_ref()
            .filter(|v| {
                !sent
                    .last
                    .native
                    .as_ref()
                    .is_some_and(|last| Arc::ptr_eq(last, v))
            })
            .map(|v| v.as_ref().clone());
        let product = snapshot
            .product
            .as_ref()
            .filter(|v| Some(*v) != sent.last.product.as_ref())
            .cloned();
        let result = peer.call(
            "lsp",
            &Request {
                changes,
                product,
                native,
                query,
            },
        )?;
        ensure_active()?;
        sent.last = snapshot;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coalesces_updates_tracks_closes_and_separates_connections() {
        let mut current = Buffers::default();
        current.select(Path::new("work"));
        current.edit(Path::new("work/a.ets"), "first");
        current.edit(Path::new("work/b.ets"), "other");
        current.edit(Path::new("another/secret.ets"), "ignored");
        current.edit(Path::new("work/sub/.ENV/config.ets"), "ignored");
        current.edit(Path::new("work/Build/cache.ets"), "ignored");
        current.edit(Path::new("work/keystore/config.json5"), "ignored");
        current.edit(Path::new("work/custom.plugin"), "plugin");
        let last = current.clone();
        current.edit(Path::new("work/a.ets"), "latest");
        current.close(Path::new("work/b.ets"));
        let relative = |path: &Path| Ok(path.file_name().unwrap().to_string_lossy().into_owned());
        let changes = current.changes(&last, None, relative).unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].file, "b.ets");
        assert!(changes[0].text.is_none());
        assert_eq!(changes[1].text.as_deref(), Some("latest"));
        assert_eq!(
            current
                .changes(&last, Some(Path::new("work/a.ets")), relative)
                .unwrap()
                .len(),
            1
        );
        assert!(
            current
                .changes(&current, None, relative)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            current
                .changes(&Buffers::default(), None, relative)
                .unwrap()
                .len(),
            1
        );
        current.select(Path::new("other"));
        assert!(current.files.is_empty());
    }
}
