//! Save notifications honor includeText. Watchers filter the workspace
//! events already produced by the host, never open filesystem handles.
use super::*;
use globset::{GlobBuilder, GlobMatcher};
use open_deveco_core::{WatchedFileChange, WatchedFileKind};

const METHOD: &str = "workspace/didChangeWatchedFiles";

pub(super) fn save_support(sync: &Value) -> Option<bool> {
    match &sync["save"] {
        Value::Bool(true) => Some(false),
        Value::Object(options) => Some(options.get("includeText") == Some(&Value::Bool(true))),
        // Older servers use the numeric shorthand and accept didSave.
        _ if matches!(sync.as_u64(), Some(1 | 2)) => Some(false),
        _ => None,
    }
}

struct Watch {
    base: PathBuf,
    glob: GlobMatcher,
    kind: u64,
    absolute: bool,
}

impl Watch {
    fn parse(root: &Path, watch: &Value) -> Option<Self> {
        let pattern = &watch["globPattern"];
        let (base, glob) = if let Some(glob) = pattern.as_str() {
            (root.to_owned(), glob)
        } else {
            let base = &pattern["baseUri"];
            let base = open_deveco_core::path::file_uri_to_path(
                base.as_str().or_else(|| base["uri"].as_str())?,
            )?;
            open_deveco_core::path::to_posix_rel_path(root, &base)?;
            (base, pattern["pattern"].as_str()?)
        };
        let kind = watch.get("kind").map_or(Some(7), Value::as_u64)?;
        if kind > 7 || glob.is_empty() {
            return None;
        }
        let absolute = Path::new(glob).is_absolute();
        let glob = GlobBuilder::new(glob)
            .literal_separator(true)
            .case_insensitive(cfg!(windows))
            .build()
            .ok()?
            .compile_matcher();
        Some(Self {
            base,
            glob,
            kind,
            absolute,
        })
    }
    fn matches(&self, path: &Path, event: u64) -> bool {
        if self.kind & event == 0 {
            return false;
        }
        if self.absolute {
            self.glob.is_match(path)
        } else {
            path.strip_prefix(&self.base)
                .is_ok_and(|relative| self.glob.is_match(relative))
        }
    }
}

pub(super) struct Watchers {
    root: PathBuf,
    // None is the legacy mode. Once a server registers watches, honor its
    // filters even if the last registration has since been removed.
    registrations: Option<HashMap<String, Vec<Watch>>>,
}

impl Watchers {
    pub(super) fn new(root: &Path) -> Self {
        Self {
            root: protocol::absolute(root),
            registrations: None,
        }
    }

    pub(super) fn update(&mut self, request: &Value, register: bool) -> Option<()> {
        let params = &request["params"];
        let entries = if register {
            params.get("registrations")?
        } else {
            // The original LSP spec misspells this property.
            params
                .get("unregisterations")
                .or_else(|| params.get("unregistrations"))?
        };
        let mut delta = Vec::new();
        for entry in entries.as_array()? {
            match entry["method"].as_str()? {
                "workspace/didChangeConfiguration" => continue,
                METHOD => {}
                _ => return None,
            }
            let id = entry["id"].as_str()?.to_owned();
            let rules = if register {
                entry["registerOptions"]["watchers"]
                    .as_array()?
                    .iter()
                    .map(|watch| Watch::parse(&self.root, watch))
                    .collect::<Option<Vec<_>>>()?
            } else {
                Vec::new()
            };
            delta.push((id, rules));
        }
        // A single unsupported registration rejects the entire request.
        for (id, rules) in delta {
            let watches = self.registrations.get_or_insert_default();
            if register {
                watches.insert(id, rules);
            } else {
                watches.remove(&id);
            }
        }
        Some(())
    }

    fn event(&self, change: &WatchedFileChange) -> Option<Value> {
        let path = &change.path;
        let relative = open_deveco_core::path::to_posix_rel_path(&self.root, path)?;
        if relative.is_empty() {
            return None;
        }
        // WatchKind uses flags 1/2/4 but FileChangeType uses 1/2/3.
        let (event, kind) = match change.kind {
            WatchedFileKind::Created => (1, 1),
            WatchedFileKind::Changed => (2, 2),
            WatchedFileKind::Deleted => (4, 3),
        };
        if self.registrations.as_ref().is_some_and(|rules| {
            !rules
                .values()
                .flatten()
                .any(|watch| watch.matches(path, event))
        }) {
            return None;
        }
        Some(json!({"uri":path_to_uri(path),"type":kind}))
    }
}

/// Work stays in the transport FIFO, ordered with didOpen/change/close.
/// Neither filesystem-event filtering nor serialization runs on the UI.
pub(super) enum Notification {
    Change {
        path: PathBuf,
        version: i64,
        previous: Option<String>,
        current: String,
    },
    Saved {
        path: PathBuf,
        text: Option<String>,
    },
    Changed {
        changes: Arc<[WatchedFileChange]>,
        watchers: Arc<Mutex<Watchers>>,
    },
}

impl Notification {
    pub(super) fn write(self, writer: &mut impl Write) -> CoreResult<()> {
        match self {
            Self::Change {
                path,
                version,
                previous,
                current,
            } => {
                let mut frame = json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":path_to_uri(&path),"version":version}}});
                let change = match previous {
                    Some(old) => sync::replacement(&old, &current),
                    None => {
                        let mut full = json!({});
                        full["text"] = Value::String(current);
                        full
                    }
                };
                frame["params"]["contentChanges"] = Value::Array(vec![change]);
                write_lsp_frame(writer, &frame)
            }
            Self::Saved { path, text } => {
                let mut frame = json!({"jsonrpc":"2.0","method":"textDocument/didSave","params":{"textDocument":{"uri":path_to_uri(&path)}}});
                if let Some(text) = text {
                    frame["params"]["text"] = Value::String(text);
                }
                write_lsp_frame(writer, &frame)
            }
            Self::Changed { changes, watchers } => {
                for chunk in changes.chunks(512) {
                    let events = {
                        let watches = watchers.lock().unwrap_or_else(|e| e.into_inner());
                        chunk
                            .iter()
                            .filter_map(|change| watches.event(change))
                            .collect::<Vec<_>>()
                    };
                    if !events.is_empty() {
                        let mut frame = json!({"jsonrpc":"2.0","method":METHOD,"params":{}});
                        frame["params"]["changes"] = Value::Array(events);
                        write_lsp_frame(writer, &frame)?;
                    }
                }
                Ok(())
            }
        }
    }
}

impl LspClient {
    /// A lazily synchronized sidecar may still hold the text of its previous
    /// query. Queue the change first, using the same FIFO as the save.
    pub(crate) fn save_lazy(
        &self,
        path: &Path,
        content: &str,
        current: Option<&mut (i64, String)>,
    ) -> CoreResult<()> {
        if self.save.is_some()
            && let Some((version, sent)) = current
            && sent.as_str() != content
        {
            *version += 1;
            self.track_document(path, *version);
            let old = std::mem::replace(sent, content.to_owned());
            self.writer.notify(Notification::Change {
                path: path.to_owned(),
                version: *version,
                previous: self.incremental.then_some(old),
                current: content.to_owned(),
            })?;
        }
        self.did_save(path, content)
    }

    pub fn did_save(&self, path: &Path, content: &str) -> CoreResult<()> {
        let Some(include_text) = self.save else {
            return Ok(());
        };
        if self.stamp(path).is_none() {
            return Ok(());
        }
        self.writer.notify(Notification::Saved {
            path: path.to_owned(),
            text: include_text.then(|| content.to_owned()),
        })
    }

    pub fn did_change_watched_files(&self, changes: &[WatchedFileChange]) -> CoreResult<()> {
        self.enqueue_changes(Arc::from(changes))
    }

    pub(crate) fn enqueue_changes(&self, changes: Arc<[WatchedFileChange]>) -> CoreResult<()> {
        if changes.is_empty() {
            return Ok(());
        }
        self.writer.notify(Notification::Changed {
            changes,
            watchers: self.watchers.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use WatchedFileKind::*;

    #[test]
    fn dynamic_registration_filters_events_without_reaching_another_root() {
        let root = std::env::temp_dir().join("watch root");
        let mut watches = Watchers::new(&root);
        let change = |s: &str, kind| WatchedFileChange {
            path: root.join(s),
            kind,
        };
        let item = change("a #.ets", Deleted);
        assert_eq!(watches.event(&item).unwrap()["type"], 3);
        let add = json!({"params":{"registrations":[{"id":"1","method":METHOD,"registerOptions":{"watchers":[
            {"globPattern":"**/*.{ets,ts}","kind":5},
            {"globPattern":{"baseUri":{"uri":path_to_uri(&root.join("app"))},"pattern":"*.json5"}}
        ]}}]}});
        watches.update(&add, true).unwrap();
        assert!(
            watches.event(&item).unwrap()["uri"]
                .as_str()
                .unwrap()
                .ends_with("a%20%23.ets")
        );
        assert!(watches.event(&change("src/n.ts", Created)).is_some());
        assert!(watches.event(&change("src/n.ts", Changed)).is_none());
        assert!(watches.event(&change("../src/n.ts", Created)).is_none());
        assert!(
            watches
                .event(&change("app/module.json5", Changed))
                .is_some()
        );
        assert!(
            watches
                .event(&change("app/src/module.json5", Changed))
                .is_none()
        );
        assert!(watches.event(&change("module.json5", Changed)).is_none());
        watches
            .update(
                &json!({"params":{"unregisterations":[{"id":"1","method":METHOD}]}}),
                false,
            )
            .unwrap();
        assert!(watches.event(&item).is_none());
    }

    #[test]
    fn writer_flushes_notifications_in_bounded_frames() {
        let root = std::env::temp_dir().join("workspace");
        let path = root.join("a file.rs");
        let watchers = Arc::new(Mutex::new(Watchers::new(&root)));
        let mut output = Vec::new();
        Notification::Saved {
            path: path.clone(),
            text: Some("file snapshot".into()),
        }
        .write(&mut output)
        .unwrap();
        Notification::Changed {
            changes: vec![
                WatchedFileChange {
                    path,
                    kind: Changed
                };
                513
            ]
            .into(),
            watchers,
        }
        .write(&mut output)
        .unwrap();
        let mut input = std::io::Cursor::new(output);
        let first = read_lsp_frame(&mut input).unwrap().unwrap();
        assert_eq!(first["method"], "textDocument/didSave");
        assert_eq!(first["params"]["text"], "file snapshot");
        for size in [512, 1] {
            let frame = read_lsp_frame(&mut input).unwrap().unwrap();
            assert_eq!(frame["method"], METHOD);
            assert_eq!(frame["params"]["changes"].as_array().unwrap().len(), size);
        }
        assert!(read_lsp_frame(&mut input).unwrap().is_none());
    }

    #[test]
    fn saves_follow_the_negotiated_shape() {
        assert_eq!(save_support(&json!({"save":true})), Some(false));
        assert_eq!(
            save_support(&json!({"save":{"includeText":true}})),
            Some(true)
        );
        assert_eq!(save_support(&json!(2)), Some(false));
        assert_eq!(save_support(&json!({"change":2,"save":false})), None);
        assert_eq!(save_support(&json!({})), None);
    }
}
