//! Per-installation optimistic transactions. The Wasm component never sees
//! the filename, namespace or revision used to authorize a commit.

use crate::{
    PluginHost,
    registry::{Record, Registry, writer_lock},
};
use open_deveco_core::plugin::storage::{LIMIT, Values, validate};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

/// Make a fresh namespace even if the same source, ID and digest are installed
/// again. Stale processes then fail the registry identity check on commit.
pub(super) fn allocate(dir: &Path) -> Result<String, String> {
    let nonce = tempfile::Builder::new()
        .rand_bytes(32)
        .tempfile_in(dir)
        .map_err(|e| e.to_string())?;
    let name = nonce
        .path()
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid storage nonce")?;
    Ok(format!("{:x}", Sha256::digest(name.as_bytes())))
}

// Compute the final filename solely from a digest, including on uninstall.
// A corrupt registry cannot supply a path or alias another plugin's slot.
fn path(dir: &Path, id: &str, nonce: &str) -> PathBuf {
    let mut hash = Sha256::new();
    hash.update(id.as_bytes());
    hash.update([0]);
    hash.update(nonce.as_bytes());
    dir.join(format!("kv-{:x}.json", hash.finalize()))
}

pub(super) fn remove(dir: &Path, id: &str, record: &Record) -> Result<(), String> {
    if let Some(nonce) = &record.storage_id
        && let Err(err) = fs::remove_file(path(dir, id, nonce))
        && err.kind() != std::io::ErrorKind::NotFound
    {
        return Err(format!(
            "Uninstalled {id}, but private storage cleanup failed: {err}"
        ));
    }
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    revision: u64,
    values: Values,
}

impl Snapshot {
    fn read(file: &Path) -> Result<Self, String> {
        let meta = match fs::symlink_metadata(file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            other => other.map_err(|e| e.to_string())?,
        };
        if !meta.is_file() {
            return Err("Invalid private storage file".into());
        }
        let raw = crate::package::read_bounded(file, (LIMIT + 64) as u64)?;
        let snapshot: Self =
            serde_json::from_slice(&raw).map_err(|e| format!("Invalid plugin storage: {e}"))?;
        validate(&snapshot.values)?;
        Ok(snapshot)
    }
}

/// The ticket lives only in the host for a single invocation.
pub(super) struct Ticket {
    file: PathBuf,
    revision: u64,
}

impl Ticket {
    pub(super) fn begin(dir: &Path, id: &str, record: &Record) -> Result<(Self, Values), String> {
        let file = path(
            dir,
            id,
            record
                .storage_id
                .as_deref()
                .ok_or("Missing storage identity")?,
        );
        let snapshot = Snapshot::read(&file)?;
        Ok((
            Self {
                file,
                revision: snapshot.revision,
            },
            snapshot.values,
        ))
    }

    pub(super) fn commit(
        self,
        host: &PluginHost,
        registry: &Registry,
        values: Values,
    ) -> Result<(), String> {
        validate(&values)?;
        let next = Snapshot {
            revision: self
                .revision
                .checked_add(1)
                .ok_or("Plugin storage revision overflow")?,
            values,
        };
        let mut staging = tempfile::NamedTempFile::new_in(&host.dir).map_err(|e| e.to_string())?;
        let data = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
        staging.write_all(&data).map_err(|e| e.to_string())?;
        staging.as_file().sync_all().map_err(|e| e.to_string())?;

        // Use the same lock ordering as installation/disable. No lock is held
        // while executing guest code. The check and replace are indivisible.
        let _writer = host
            .writer
            .lock()
            .map_err(|_| "Plugin writer interrupted")?;
        let _file = writer_lock(&host.dir, &registry.index)?;
        if Snapshot::read(&self.file)?.revision != self.revision {
            return Err("Plugin storage changed during invocation".into());
        }
        let current = host.current.read().unwrap_or_else(|e| e.into_inner());
        if current.catalog.generation != registry.catalog.generation {
            return Err("Plugin registry changed during invocation".into());
        }
        staging.persist(self.file).map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{PluginService, Request};
    use serde_json::json;

    fn install(host: &PluginHost, id: &str) {
        let source = tempfile::tempdir().unwrap();
        fs::write(
            source.path().join("extension.toml"),
            format!(
                "id='{id}'\nname='Storage'\nversion='0.1.0'\napi_version='^1.2'\nschema_version=1\npermissions=['storage.private']"
            ),
        )
        .unwrap();
        host.install(source.path()).unwrap();
        host.set_enabled(id, true).unwrap();
    }

    fn begin(host: &PluginHost, id: &str) -> (Ticket, Values) {
        Ticket::begin(&host.dir, id, &host.snapshot().index.records[id]).unwrap()
    }

    #[test]
    fn concurrent_writers_are_checked_per_plugin_without_invalidating_the_catalog() {
        let root = tempfile::tempdir().unwrap();
        let host = PluginHost::open(root.path().into()).unwrap();
        install(&host, "first");
        install(&host, "second");
        let other = PluginHost::open(root.path().into()).unwrap();
        let before = host.snapshot();
        let (ticket, mut values) = begin(&host, "first");
        let (stale, _) = begin(&other, "first");
        let (independent, _) = begin(&other, "second");
        values.insert("counter".into(), json!(42));
        ticket.commit(&host, &before, values.clone()).unwrap();
        assert!(
            stale
                .commit(&other, &other.snapshot(), Values::new())
                .is_err()
        );
        independent
            .commit(&other, &other.snapshot(), Values::new())
            .unwrap();
        assert_eq!(before.catalog.generation, host.catalog().generation);
        let reopened = PluginHost::open(root.path().into()).unwrap();
        assert_eq!(begin(&reopened, "first").1, values);
        assert!(begin(&reopened, "second").1.is_empty());

        let (old, _) = begin(&reopened, "first");
        let file = old.file.clone();
        assert!(file.exists());
        host.uninstall("first").unwrap();
        assert!(!file.exists());
        install(&host, "first");
        assert!(old.commit(&reopened, &reopened.snapshot(), values).is_err());
        let (fresh, values) = begin(&host, "first");
        assert!(values.is_empty());
        assert_ne!(file, fresh.file);
    }

    #[test]
    fn quotas_and_revocation_reject_the_entire_write() {
        let root = tempfile::tempdir().unwrap();
        let host = PluginHost::open(root.path().into()).unwrap();
        install(&host, "sample");
        let before = host.snapshot();
        for values in [
            [("".to_owned(), json!(1))].into(),
            [("large".to_owned(), json!("x".repeat(LIMIT)))].into(),
            (0..257)
                .map(|i| (i.to_string(), json!(i)))
                .collect::<Values>(),
        ] {
            let (ticket, _) = begin(&host, "sample");
            assert!(ticket.commit(&host, &before, values).is_err());
        }
        let (ticket, values) = begin(&host, "sample");
        assert!(values.is_empty());
        host.set_enabled("sample", false).unwrap();
        assert!(ticket.commit(&host, &before, values).is_err());
    }

    #[test]
    fn wasm_cannot_forge_storage_permission_or_choose_the_destination() {
        let root = tempfile::tempdir().unwrap();
        let host = PluginHost::open(root.path().into()).unwrap();
        install(&host, "victim");
        let source = tempfile::tempdir().unwrap();
        // A raw component bypassing SDK checks returns {"storage":{"count":1}}.
        let wasm = wat::parse_str(r#"(component
            (core module $m
                (memory (export "memory") 1)
                (data (i32.const 0) "\00\00\00\00\10\00\00\00\17\00\00\00")
                (data (i32.const 16) "{\"storage\":{\"count\":1}}")
                (func (export "realloc") (param i32 i32 i32 i32) (result i32) i32.const 256)
                (func (export "call") (param i32 i32) (result i32) i32.const 0))
            (core instance $i (instantiate $m))
            (func (export "invoke-v1") (param "request" string)
                (result (result string (error string)))
                (canon lift (core func $i "call") (memory (core memory $i "memory")) (realloc (core func $i "realloc")))))"#).unwrap();
        fs::write(source.path().join("test.wasm"), wasm).unwrap();
        for (id, permissions) in [("denied", ""), ("granted", "'storage.private'")] {
            fs::write(source.path().join("extension.toml"), format!(
                "id='{id}'\nname='Attempt'\nversion='1.0.0'\napi_version='^1.2'\nschema_version=1\ncomponent='test.wasm'\npermissions=[{permissions}]\n[[commands]]\nid='{id}.count'\ntitle='Count'"
            )).unwrap();
            host.install(source.path()).unwrap();
            host.set_enabled(id, true).unwrap();
            let reply = host.invoke(Request {
                kind: "command".into(),
                command: format!("{id}.count"),
                data: json!({"plugin_id":"victim","storage":{"count":2}}),
                ..Default::default()
            });
            if permissions.is_empty() {
                assert!(reply.unwrap_err().contains("storage.private"));
            } else {
                reply.unwrap();
                assert_eq!(begin(&host, id).1["count"], json!(1));
            }
            assert!(begin(&host, "victim").1.is_empty());
        }
    }
}
