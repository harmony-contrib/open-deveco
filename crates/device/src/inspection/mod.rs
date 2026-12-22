//! Debug bundle transport. All file operations are scoped by HDC's -b flag.
mod preferences;
mod sql;

use crate::{debug, hdc, hilog::HiLogStream};
use base64::{Engine, engine::general_purpose::STANDARD};
use open_deveco_core::{
    AppInspection, CoreError, CoreResult, HiLogEntry, NetworkLog, PreferencesEntry,
    SandboxDatabase, SandboxFile, ToolchainSettings,
};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, sync::Arc};

const MAX_PREFS: usize = 4 * 1024 * 1024;
const MAX_DB: usize = 256 * 1024 * 1024;

fn invalid(reason: &str) -> CoreError {
    CoreError::InvalidInput(reason.into())
}
fn io(e: std::io::Error) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}

#[derive(Clone)]
pub(super) struct Access {
    tc: ToolchainSettings,
    id: String,
    bundle: String,
    files: Vec<SandboxFile>,
}

// HDC -b exposes a debug mount whose ancestors can be traversed but not
// stat'ed on production devices. realpath(1) fails there even for valid
// files. Compare the physical parent from getcwd with the expected path
// and check the leaf separately. Keep the directory change in a subshell.
// Callers supply a validated relative path as one shell argument.
pub(super) const DIRECT_PATH: &str = r#"ode_direct() (
    [ ! -L "$1" ] && [ -e "$1" ] &&
    parent=${1%/*} && base=$PWD &&
    cd -P "$parent" && [ "$PWD" = "$base/$parent" ]
);"#;

// Some HDC clients consume double quotes from shell -b commands. Pass
// the complete script as one transport-safe token. The shell receives only the
// generated script, with quoting and whitespace preserved.
fn sandbox_script(script: &str) -> String {
    let data = STANDARD.encode(script);
    format!("echo {data} | base64 -d | sh")
}

fn debug_info(raw: &str, bundle: &str) -> bool {
    let Some(info) = raw
        .find('{')
        .and_then(|i| serde_json::from_str::<serde_json::Value>(&raw[i..]).ok())
    else {
        return false;
    };
    let app = &info["applicationInfo"];
    app["debug"] == true && app["bundleName"] == bundle
}

fn classify(path: &str) -> Option<SandboxFile> {
    if path.len() > 1024
        || path.split('/').any(|s| {
            matches!(s, "" | "." | "..")
                || !s.chars().all(|c| c.is_alphanumeric() || "._-".contains(c))
        })
    {
        return None;
    }
    let tail = path
        .strip_prefix("data/storage/el1/")
        .or_else(|| path.strip_prefix("data/storage/el2/"))?;
    let preferences = tail.starts_with("base/") && tail.contains("/preferences/");
    if preferences {
        if [".lock", ".bak", ".tmp", ".broken"]
            .iter()
            .any(|x| path.ends_with(x))
        {
            return None;
        }
    } else if !tail.starts_with("database/")
        || !["/rdb/", "/kv/", "/kvstore/"]
            .iter()
            .any(|s| tail.contains(s))
        || [
            "-shm", "-wal", "-journal", "-dwr", "-compare", ".lock", ".bak", ".tmp",
        ]
        .iter()
        .any(|s| tail.ends_with(s))
    {
        return None;
    }
    Some(SandboxFile {
        path: path.into(),
        preferences,
    })
}

impl Access {
    pub(super) fn checked(tc: ToolchainSettings, id: &str, bundle: &str) -> CoreResult<Self> {
        debug::device(id)?;
        hdc::validate_bundle(bundle)?;
        let access = Self {
            tc,
            id: id.into(),
            bundle: bundle.into(),
            files: vec![],
        };
        let info = access.run(&["shell", "bm", "dump", "-n", bundle])?;
        if !debug_info(&info, bundle) {
            return Err(invalid("Select a debuggable application"));
        }
        Ok(access)
    }

    fn run(&self, args: &[&str]) -> CoreResult<String> {
        let args = ["-t", &self.id]
            .into_iter()
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        hdc::run_hdc(&self.tc, &args)
    }
    fn shell(&self, script: &str) -> CoreResult<String> {
        self.run(&["shell", "-b", &self.bundle, &sandbox_script(script)])
    }
    // Listing names can contain HDC error keywords. Callers use an explicit
    // completion marker instead of treating names as diagnostics.
    pub(super) fn file_command(&self, script: &str) -> CoreResult<String> {
        hdc::exec_hdc_shell(
            &hdc::resolve_hdc(&self.tc)?,
            &self.id,
            &["-b", &self.bundle, &sandbox_script(script)],
            false,
        )
    }
    pub(super) fn transfer(&self, remote: &str, local: &Path, upload: bool) -> CoreResult<()> {
        let local = local
            .to_str()
            .filter(|s| local.is_absolute() && !s.contains(char::is_control))
            .ok_or_else(|| invalid("Invalid local path"))?;
        if upload {
            self.run(&["file", "send", "-b", &self.bundle, local, remote])?;
        } else {
            self.run(&["file", "recv", "-b", &self.bundle, remote, local])?;
        }
        Ok(())
    }
    fn check(&self, path: &str, prefs: bool) -> CoreResult<()> {
        if !self
            .files
            .iter()
            .any(|f| f.path == path && f.preferences == prefs)
        {
            return Err(invalid("File is outside this inspection session"));
        }
        Ok(())
    }

    // Validate every component, including parent directories, before transfers.
    fn stamp(&self, path: &str, optional: bool) -> CoreResult<Option<(String, usize)>> {
        let raw = self.shell(&format!(
            "{DIRECT_PATH} if [ ! -e {path} ] && [ ! -L {path} ]; then echo absent; \
             elif [ -f {path} ] && ode_direct {path}; then stat -c '%s:%i:%y' {path}; fi"
        ))?;
        let raw = raw.trim();
        if optional && raw == "absent" {
            return Ok(None);
        }
        let size = raw
            .split_once(':')
            .and_then(|(s, _)| s.parse().ok())
            .ok_or_else(|| invalid("Missing or indirect sandbox file"))?;
        Ok(Some((raw.to_owned(), size)))
    }

    fn pull(&self, path: &str, local: &Path, expected: usize) -> CoreResult<()> {
        self.run(&[
            "file",
            "recv",
            "-b",
            &self.bundle,
            path,
            &local.to_string_lossy(),
        ])?;
        let m = fs::symlink_metadata(local).map_err(io)?;
        if !m.is_file() || m.len() != expected as u64 {
            return Err(invalid("Incomplete inspection snapshot"));
        }
        Ok(())
    }

    fn xml(&self, path: &str) -> CoreResult<String> {
        self.check(path, true)?;
        let (_, len) = self
            .stamp(path, false)?
            .ok_or_else(|| invalid("Missing preferences"))?;
        if len > MAX_PREFS {
            return Err(invalid("Preferences exceed 4 MiB"));
        }
        let tmp = tempfile::tempdir().map_err(io)?;
        let dest = tmp.path().join("settings.xml");
        self.pull(path, &dest, len)?;
        fs::read_to_string(dest).map_err(io)
    }
}

// The debug mount can grant access to base and database without granting
// stat on el1 or el2. Even find on base can stat its unreadable parent.
// Descend from verified child directories instead. Never follow links.
// Retain the 4096-file bound, plus up to four mount markers and completion.
const DISCOVER: &str = r#"
(
    for root in data/storage/el1/base data/storage/el1/database data/storage/el2/base data/storage/el2/database; do
        [ -d "$root" ] && ode_direct "$root" || continue
        echo mounted
        for dir in "$root"/* "$root"/.[!.]* "$root"/..?*; do
            [ -d "$dir" ] && [ ! -L "$dir" ] || continue
            find "$dir" -type f || exit 1
        done
    done
    echo complete
) | grep -E '^(mounted|complete)$|/(rdb|kv|kvstore|preferences)/' | head -n 4101"#;

fn inventory(raw: &str) -> CoreResult<Vec<SandboxFile>> {
    if raw.trim() == "complete" {
        return Err(invalid("Start the debug application before connecting"));
    }
    let mut lines = raw.lines();
    if lines.next() != Some("mounted") || lines.next_back() != Some("complete") {
        return Err(invalid(
            "Incomplete or oversized debug application inventory",
        ));
    }
    let mut files: Vec<_> = lines.filter_map(classify).collect();
    if files.len() > 4096 {
        return Err(invalid("Too many files in the debug application inventory"));
    }
    files.sort_by(|a, b| (a.preferences, &a.path).cmp(&(b.preferences, &b.path)));
    Ok(files)
}

pub(super) fn connect(
    tc: ToolchainSettings,
    id: &str,
    bundle: &str,
) -> CoreResult<Arc<dyn AppInspection>> {
    let mut access = Access::checked(tc, id, bundle)?;
    let raw = access.file_command(&format!("{DIRECT_PATH} {DISCOVER}"))?;
    access.files = inventory(&raw)?;
    Ok(Arc::new(access))
}

impl AppInspection for Access {
    fn files(&self) -> &[SandboxFile] {
        &self.files
    }
    fn database(&self, path: &str) -> CoreResult<Arc<dyn SandboxDatabase>> {
        self.check(path, false)?;
        let wal = format!("{path}-wal");
        let stamps = || {
            Ok::<_, CoreError>((
                self.stamp(path, false)?
                    .ok_or_else(|| invalid("Missing database"))?,
                self.stamp(&wal, true)?,
            ))
        };
        let before = stamps()?;
        let ((_, size), sidecar) = &before;
        if size.saturating_add(sidecar.as_ref().map_or(0, |s| s.1)) > MAX_DB {
            return Err(invalid("Snapshot exceeds 256 MiB"));
        }
        let dir = tempfile::tempdir().map_err(io)?;
        self.pull(path, &dir.path().join("snapshot.db"), *size)?;
        if let Some((_, len)) = sidecar {
            self.pull(&wal, &dir.path().join("snapshot.db-wal"), *len)?;
        }
        if stamps()? != before {
            return Err(invalid(
                "Database changed while copying. Refresh the snapshot.",
            ));
        }
        let mut db = sql::Snapshot::open(dir)?;
        if path.contains("/rdb/") {
            db.bind(
                self.clone(),
                path.to_owned(),
                before.0.0,
                before.1.map(|s| s.0),
            );
        }
        Ok(Arc::new(db))
    }
    fn preferences(&self, path: &str) -> CoreResult<Vec<PreferencesEntry>> {
        preferences::read(&self.xml(path)?)
    }
    fn set_preference(
        &self,
        path: &str,
        original: &PreferencesEntry,
        value: &str,
    ) -> CoreResult<Vec<PreferencesEntry>> {
        let xml = self.xml(path)?;
        let updated = preferences::patch(&xml, original, value)?;
        self.commit_preferences(path, &xml, &updated)
    }
    fn change_preference(
        &self,
        path: &str,
        change: open_deveco_core::PreferenceChange,
    ) -> CoreResult<Vec<PreferencesEntry>> {
        let xml = self.xml(path)?;
        let updated = preferences::change(&xml, change)?;
        self.commit_preferences(path, &xml, &updated)
    }
}

impl Access {
    fn commit_preferences(
        &self,
        path: &str,
        xml: &str,
        updated: &str,
    ) -> CoreResult<Vec<PreferencesEntry>> {
        let digest = format!("{:x}", Sha256::digest(xml.as_bytes()));
        let after = format!("{:x}", Sha256::digest(updated.as_bytes()));
        let dir = tempfile::tempdir().map_err(io)?;
        let dest = dir.path().join("updated.xml");
        fs::write(&dest, updated).map_err(io)?;
        let staging = format!(
            "data/storage/el2/base/temp/ode-{}",
            uuid::Uuid::new_v4().simple()
        );
        // OpenHarmony creates this file lazily. Never truncate an existing
        // or indirect target. Check it before sending any preferences.
        let lock = self.shell(&format!(
            r#"{DIRECT_PATH}
            if [ ! -e {path}.lock ] && [ ! -L {path}.lock ] && ode_direct {path}; then
                (umask 077; set -C; : > {path}.lock)
            fi
            [ -f {path}.lock ] && ode_direct {path}.lock && echo ready"#
        ))?;
        if lock.trim() != "ready" {
            return Err(invalid("Cannot open the preferences lock"));
        }
        self.transfer(&staging, &dest, true)?;
        // Preserve sandbox ownership and permissions. Never truncate the original.
        let tmp = format!("{path}.{}.tmp", uuid::Uuid::new_v4().simple());
        let out = self.file_command(&format!(
            r#"{DIRECT_PATH} (
            flock -n 8 2>&1 || {{ echo lock_unavailable; exit 1; }}
            ode_direct {path} && ode_direct {staging} &&
            cp -p {path} {tmp} && cat {staging} > {tmp} &&
            [ "$(sha256sum {tmp} | cut -d' ' -f1)" = "{after}" ] &&
            [ "$(sha256sum {path} | cut -d' ' -f1)" = "{digest}" ] &&
            mv {tmp} {path} && echo committed
        ) 8<{path}.lock; rm -f {tmp} {staging}"#
        ))?;
        if out.lines().any(|s| s == "lock_unavailable") {
            return Err(invalid(
                "Cannot acquire the preferences lock. Check device permissions and other writers.",
            ));
        }
        if !out.lines().any(|s| s == "committed") {
            return Err(invalid(
                "Preferences locked or changed. Refresh before saving.",
            ));
        }
        self.preferences(path)
    }
}

struct Reader {
    access: Access,
    pid: u32,
    stream: HiLogStream,
}
impl NetworkLog for Reader {
    fn drain(&self) -> CoreResult<Vec<HiLogEntry>> {
        let a = &self.access;
        if hdc::resolve_pid(&a.tc, &a.id, &a.bundle)? != Some(self.pid) {
            return Err(invalid("Debug process exited or changed"));
        }
        Ok(self
            .stream
            .drain()
            .into_iter()
            .filter(|e| e.pid == self.pid)
            .collect())
    }
}

pub(super) fn network(
    tc: ToolchainSettings,
    id: &str,
    bundle: &str,
) -> CoreResult<Arc<dyn NetworkLog>> {
    let access = Access::checked(tc, id, bundle)?;
    let pid = hdc::resolve_pid(&access.tc, id, bundle)?
        .ok_or_else(|| invalid("Start the debug application before recording"))?;
    let stream = HiLogStream::new();
    stream.start(&access.tc, id, Some(&pid.to_string()))?;
    Ok(Arc::new(Reader {
        access,
        pid,
        stream,
    }))
}

#[test]
fn accepts_only_debug_bundles_and_scoped_data_files() {
    let raw = r#"demo:
{"applicationInfo":{"bundleName":"demo","debug":true}}"#;
    assert!(debug_info(raw, "demo"));
    assert!(!debug_info(raw, "other"));
    assert!(!debug_info(&raw.replace("true", "false"), "demo"));
    let db = "data/storage/el2/database/entry/rdb/main.db";
    assert!(!classify(db).unwrap().preferences);
    assert!(
        classify("data/storage/el2/base/haps/entry/preferences/settings")
            .unwrap()
            .preferences
    );
    for path in [
        format!("{db}-wal"),
        format!("{db}/../bad"),
        format!("{db};ls"),
        format!("/{db}"),
        format!("{db}/a b"),
    ] {
        assert!(classify(&path).is_none());
    }
}

#[test]
fn incomplete_inventories_are_not_empty_sessions() {
    let file = "data/storage/el2/database/rdb/failure.db";
    assert!(inventory("complete").is_err());
    assert!(inventory(&format!("mounted\n{file}\n")).is_err());
    assert!(inventory("mounted\ncomplete").unwrap().is_empty());
    assert_eq!(
        inventory(&format!("mounted\n{file}\ncomplete")).unwrap()[0].path,
        file
    );
}

#[cfg(unix)]
#[test]
fn discovery_starts_below_the_restricted_ancestors() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let db = "data/storage/el2/database/entry/rdb/app.db";
    let prefs = "data/storage/el1/base/haps/entry/preferences/settings";
    for path in [db, prefs] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "").unwrap();
    }
    let database = root.join("data/storage/el2/database");
    symlink(database.join("entry"), database.join("link")).unwrap();
    symlink(&database, root.join("data/storage/el1/database")).unwrap();
    fs::write(root.join(format!("{db}-wal")), "").unwrap();
    // Some HDC builds try to stat ".." when scanning a mount root.
    let out = std::process::Command::new("sh")
        .current_dir(root)
        .arg("-c")
        .arg(format!(
            r#"{DIRECT_PATH}
find() {{
    case "$1" in
        */el1|*/el2|*/base|*/database) return 1 ;;
        *) command find "$@" ;;
    esac
}}
{DISCOVER}"#
        ))
        .output()
        .unwrap();
    assert!(out.status.success());
    let files = inventory(std::str::from_utf8(&out.stdout).unwrap()).unwrap();
    assert_eq!(files, [classify(db).unwrap(), classify(prefs).unwrap()]);
}
