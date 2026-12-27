//! The profile stores only random references. The account derived from each reference
//! also binds the secret to its profile, HTTP endpoint and authentication scheme.
use super::{Assistant, PathSlot, Session, failed, invalid, local, mcp};
use open_deveco_core::{CoreResult, ai::*};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, RwLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

const MAX_SETTINGS: usize = 64 * 1024;
const REFS: &str = "_credential_refs";
static PATHS: LazyLock<Mutex<HashMap<PathBuf, Weak<PathSlot>>>> = LazyLock::new(Default::default);

fn slot_key(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut tail = Vec::new();
    let mut cur = abs.as_path();
    while let Some(parent) = cur.parent() {
        if let Ok(canon) = fs::canonicalize(cur) {
            let mut out = canon;
            for part in tail.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        if let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
        }
        cur = parent;
    }
    abs
}

fn slot_for(path: &Path) -> Arc<PathSlot> {
    let key = slot_key(path);
    let mut map = PATHS.lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, entry| entry.strong_count() > 0);
    if let Some(slot) = map.get(&key).and_then(Weak::upgrade) {
        return slot;
    }
    let slot = Arc::new(PathSlot::default());
    map.insert(key, Arc::downgrade(&slot));
    slot
}

fn apply_sandbox_filter(settings: &mut AiSettings) {
    settings.mcp_command.clear();
    settings.mcp_args.clear();
    settings.mcp_env.clear();
    settings.mcp_servers.retain(|s| s.command.is_empty());
    settings.trusted_plugin_mcp.clear();
}

fn read_profile(path: &Path) -> CoreResult<Option<(Vec<u8>, [u8; 32])>> {
    match fs::File::open(path) {
        Ok(f) => {
            let mut bytes = Vec::new();
            f.take((MAX_SETTINGS + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(failed)?;
            if bytes.len() > MAX_SETTINGS {
                return Err(invalid("Assistant settings exceed 64 KiB"));
            }
            let digest = Sha256::digest(&bytes).into();
            Ok(Some((bytes, digest)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(failed(e)),
    }
}

fn profile_digest(path: &Path) -> CoreResult<Option<[u8; 32]>> {
    match fs::File::open(path) {
        Ok(mut f) => {
            let mut hasher = Sha256::new();
            let mut buf = [0_u8; 4096];
            let mut total = 0_usize;
            loop {
                let n = f.read(&mut buf).map_err(failed)?;
                if n == 0 {
                    break;
                }
                total += n;
                if total > MAX_SETTINGS {
                    return Err(invalid("Assistant settings exceed 64 KiB"));
                }
                hasher.update(&buf[..n]);
            }
            Ok(Some(hasher.finalize().into()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(failed(e)),
    }
}

fn parse_session(
    bytes: Option<&[u8]>,
    path: &Path,
    vault: Option<&dyn Vault>,
    sandboxed: bool,
) -> CoreResult<Session> {
    let mut data: Value = match bytes {
        Some(raw) => serde_json::from_slice(raw).map_err(invalid)?,
        None => json!({}),
    };
    let mut session = Session::default();
    if let Some(refs) = data.get_mut(REFS) {
        session.credentials.refs = serde_json::from_value(refs.take()).map_err(invalid)?;
    }
    session.settings = serde_json::from_value(data).map_err(invalid)?;
    if sandboxed {
        apply_sandbox_filter(&mut session.settings);
    }
    restore(&mut session, path, vault, [true, true]);
    Ok(session)
}

pub(super) trait Vault: Send + Sync {
    fn get(&self, account: &str) -> Option<String>;
    fn set(&self, account: &str, secret: &str) -> bool;
    fn delete(&self, account: &str) -> bool;
}

// keyring's fallback on other platforms is an in-memory mock, not secure storage.
#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", not(target_env = "ohos"))
))]
mod native {
    pub(super) struct System;

    fn entry(account: &str) -> keyring::Result<keyring::Entry> {
        keyring::Entry::new("com.opendeveco.desktop.ai", account)
    }

    impl super::Vault for System {
        fn get(&self, account: &str) -> Option<String> {
            entry(account).and_then(|e| e.get_password()).ok()
        }
        fn set(&self, account: &str, secret: &str) -> bool {
            entry(account).and_then(|e| e.set_password(secret)).is_ok()
        }
        fn delete(&self, account: &str) -> bool {
            matches!(
                entry(account).and_then(|e| e.delete_credential()),
                Ok(()) | Err(keyring::Error::NoEntry)
            )
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Bindings {
    pub state: CredentialState,
    refs: [Option<String>; 2],
}

fn scopes(settings: &AiSettings) -> [Option<Value>; 2] {
    [
        settings
            .enabled
            .then(|| json!(["api", settings.provider, settings.endpoint])),
        (settings.enabled && !settings.mcp_endpoint.is_empty() && settings.mcp_command.is_empty())
            .then(|| json!(["mcp", settings.mcp_endpoint, settings.mcp_header])),
    ]
}

fn account(path: &Path, scope: &Value, reference: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.update([0]);
    hash.update(json!([scope, reference]).to_string());
    format!("{:x}", hash.finalize())
}

pub(super) fn redact(chat: &mut ChatRecord, session: &Session) {
    let authorization = session.mcp_key.strip_prefix("Bearer ").unwrap_or_default();
    let mut secrets = [
        session.key.as_str(),
        session.mcp_key.as_str(),
        authorization,
    ];
    // A token can be a prefix of another. Remove the longest one first.
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for secret in secrets.into_iter().filter(|s| !s.is_empty()) {
        let mask = |text: &mut String| {
            if text.contains(secret) {
                *text = text.replace(secret, "•••");
            }
        };
        mask(&mut chat.title);
        for exchange in &mut chat.exchanges {
            mask(&mut exchange.prompt);
            mask(&mut exchange.reply);
        }
    }
}

fn restore(session: &mut Session, path: &Path, vault: Option<&dyn Vault>, wanted: [bool; 2]) {
    let scopes = scopes(&session.settings);
    for (i, secret, status) in [
        (0, &mut session.key, &mut session.credentials.state.api),
        (1, &mut session.mcp_key, &mut session.credentials.state.mcp),
    ] {
        if !wanted[i] || !secret.is_empty() {
            continue;
        }
        let (Some(scope), Some(reference)) = (&scopes[i], &session.credentials.refs[i]) else {
            continue;
        };
        let key = vault
            .and_then(|v| v.get(&account(path, scope, reference)))
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control));
        if let Some(value) = key {
            *secret = value;
            *status = CredentialStatus::Stored;
        } else {
            *status = CredentialStatus::Unavailable;
        }
    }
}

impl Assistant {
    /// Open without consulting system credentials (e.g. headless diagnostics).
    pub fn open(path: PathBuf) -> CoreResult<Self> {
        Self::with_vault(path, None)
    }

    /// Use session credentials and HTTP transports only. Ignore imported desktop
    /// commands even when a profile was copied before this process started.
    pub fn open_sandboxed(path: PathBuf) -> CoreResult<Self> {
        let mut assistant = Self::open(path)?;
        assistant.sandboxed = true;
        let session = assistant
            .session
            .get_mut()
            .unwrap_or_else(|e| e.into_inner());
        session.sandboxed = true;
        apply_sandbox_filter(&mut session.settings);
        Ok(assistant)
    }

    /// Native desktop entry point. Never contact the OS store for disabled or keyless profiles.
    pub fn open_with_system_credentials(path: PathBuf) -> CoreResult<Self> {
        #[cfg(any(
            target_os = "macos",
            target_os = "windows",
            all(target_os = "linux", not(target_env = "ohos"))
        ))]
        let vault = Some(Arc::new(native::System) as Arc<dyn Vault>);
        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            all(target_os = "linux", not(target_env = "ohos"))
        )))]
        let vault = None;
        Self::with_vault(path, vault)
    }

    fn with_vault(path: PathBuf, vault: Option<Arc<dyn Vault>>) -> CoreResult<Self> {
        let slot = slot_for(&path);
        let (initial_rev, digest, session) = {
            let _guard = slot.write_lock.lock().unwrap_or_else(|e| e.into_inner());
            let initial_rev = slot.revision.load(Ordering::Acquire);
            let loaded = read_profile(&path)?;
            let digest = loaded.as_ref().map(|(_, d)| *d);
            let session = parse_session(
                loaded.as_ref().map(|(b, _)| b.as_slice()),
                &path,
                vault.as_deref(),
                false,
            )?;
            (initial_rev, digest, session)
        };
        Ok(Self {
            path: Some(path),
            slot,
            session: RwLock::new(session),
            synced_rev: AtomicU64::new(initial_rev),
            synced_digest: RwLock::new(digest),
            vault,
            ..Self::default()
        })
    }

    pub(super) fn sync_if_stale(&self, check_disk: bool) -> CoreResult<()> {
        let stale_rev =
            self.slot.revision.load(Ordering::Acquire) != self.synced_rev.load(Ordering::Acquire);
        if !stale_rev {
            let Some(path) = &self.path else {
                return Ok(());
            };
            if !check_disk {
                return Ok(());
            }
            let disk = profile_digest(path)?;
            let prev = *self.synced_digest.read().unwrap_or_else(|e| e.into_inner());
            if disk == prev {
                return Ok(());
            }
        }
        let _guard = self
            .slot
            .write_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.reload_locked(check_disk)
    }

    fn reload_locked(&self, detect_external: bool) -> CoreResult<()> {
        let _sync = self.sync_mu.lock().unwrap_or_else(|e| e.into_inner());
        let target_rev = self.slot.revision.load(Ordering::Acquire);
        let stale_rev = target_rev != self.synced_rev.load(Ordering::Acquire);
        let Some(path) = &self.path else {
            self.synced_rev.store(target_rev, Ordering::Release);
            return Ok(());
        };
        let loaded = read_profile(path)?;
        let digest = loaded.as_ref().map(|(_, d)| *d);
        let prev_digest = *self.synced_digest.read().unwrap_or_else(|e| e.into_inner());
        if !stale_rev && (!detect_external || digest == prev_digest) {
            return Ok(());
        }
        let mut session = parse_session(
            loaded.as_ref().map(|(b, _)| b.as_slice()),
            path,
            self.vault.as_deref(),
            self.sandboxed,
        )?;
        session.sandboxed = self.sandboxed;
        session.plugin_bridge = self.plugin_bridge_opt();
        *self.session.write().unwrap_or_else(|e| e.into_inner()) = session;
        *self
            .synced_digest
            .write()
            .unwrap_or_else(|e| e.into_inner()) = digest;
        if !stale_rev && detect_external && digest != prev_digest {
            let next = self.slot.revision.fetch_add(1, Ordering::AcqRel) + 1;
            self.synced_rev.store(next, Ordering::Release);
        } else {
            self.synced_rev.store(target_rev, Ordering::Release);
        }
        Ok(())
    }

    fn validate_settings(&self, settings: &mut AiSettings, key: &str) -> CoreResult<()> {
        if self.sandboxed
            && (!settings.mcp_command.is_empty()
                || !settings.mcp_args.is_empty()
                || settings.mcp_servers.iter().any(|s| !s.command.is_empty())
                || !settings.trusted_plugin_mcp.is_empty())
        {
            return Err(invalid(
                "Only HTTP MCP servers are available in the app sandbox",
            ));
        }
        settings.endpoint = settings.endpoint.trim().trim_end_matches('/').to_owned();
        settings.model = settings.model.trim().to_owned();
        settings.completion_model = settings.completion_model.trim().to_owned();
        if settings.max_turns > 32 || settings.completion_model.len() > 256 {
            return Err(invalid("Invalid completion model or agent turn limit"));
        }
        if settings.prompt_templates.len() > 32 {
            return Err(invalid("Too many prompt templates"));
        }
        let mut template_names = std::collections::HashSet::new();
        for template in &settings.prompt_templates {
            let name = template.name.trim();
            if name.is_empty()
                || name.len() > 80
                || name.chars().any(char::is_control)
                || template.prompt.trim().is_empty()
                || template.prompt.len() > 8000
                || !template_names.insert(name.to_lowercase())
            {
                return Err(invalid("Invalid prompt template"));
            }
        }
        settings.mcp_endpoint = settings.mcp_endpoint.trim().to_owned();
        settings.mcp_header = settings.mcp_header.trim().to_owned();
        if settings.enabled || !settings.endpoint.is_empty() {
            local(&settings.endpoint)?;
        }
        if settings.enabled
            && (settings.model.is_empty()
                || settings.model.len() > 256
                || key.chars().any(char::is_control))
        {
            return Err(invalid("Invalid model name or API key"));
        }
        Ok(())
    }

    pub(super) fn update_settings(
        &self,
        mut settings: AiSettings,
        key: String,
        mcp_key: String,
    ) -> CoreResult<()> {
        self.validate_settings(&mut settings, &key)?;
        let _guard = self
            .slot
            .write_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // Keep this session's credentials across out-of-band file edits, while still
        // syncing updates published by other live Assistant instances via `PathSlot`.
        self.reload_locked(false)?;
        self.apply_settings_locked(settings, key, mcp_key)
    }

    pub(super) fn update_settings_checked(
        &self,
        expected_revision: u64,
        mut settings: AiSettings,
        key: String,
        mcp_key: String,
    ) -> CoreResult<bool> {
        self.validate_settings(&mut settings, &key)?;
        let _guard = self
            .slot
            .write_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.reload_locked(true)?;
        if self.slot.revision.load(Ordering::Acquire) != expected_revision {
            return Ok(false);
        }
        self.apply_settings_locked(settings, key, mcp_key)?;
        Ok(true)
    }

    pub(super) fn patch_settings(&self, apply: impl FnOnce(&mut AiSettings)) -> CoreResult<()> {
        let _guard = self
            .slot
            .write_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.reload_locked(true)?;
        let mut settings = self
            .session
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .settings
            .clone();
        apply(&mut settings);
        self.validate_settings(&mut settings, "")?;
        self.apply_settings_locked(settings, String::new(), String::new())
    }

    fn apply_settings_locked(
        &self,
        settings: AiSettings,
        mut key: String,
        mut mcp_key: String,
    ) -> CoreResult<()> {
        let mut old = self
            .session
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let previous = scopes(&old.settings);
        let next = scopes(&settings);
        let retain = [
            next[0].is_some() && previous[0] == next[0] && key.is_empty(),
            next[1].is_some() && previous[1] == next[1] && mcp_key.is_empty(),
        ];
        if let Some(path) = &self.path {
            // Saving after unlocking the keychain can restore a previously unavailable key.
            restore(&mut old, path, self.vault.as_deref(), retain);
        }
        for secret in [&key, &mcp_key, &old.key, &old.mcp_key] {
            if secret.is_empty() {
                continue;
            }
            let public_fields = [
                &settings.endpoint,
                &settings.mcp_endpoint,
                &settings.mcp_header,
                &settings.instructions,
                &settings.model,
                &settings.completion_model,
                &settings.mcp_command,
            ];
            if settings
                .mcp_args
                .iter()
                .chain(&settings.mcp_env)
                .chain(settings.mcp_servers.iter().flat_map(|s| {
                    [&s.name, &s.endpoint, &s.command]
                        .into_iter()
                        .chain(&s.args)
                        .chain(&s.env)
                }))
                .any(|arg| arg.contains(secret.as_str()))
                || public_fields.iter().any(|field| {
                    *field == secret || (secret.len() >= 8 && field.contains(secret.as_str()))
                })
                || settings.prompt_templates.iter().any(|template| {
                    template.name.contains(secret.as_str())
                        || template.prompt.contains(secret.as_str())
                })
            {
                return Err(invalid("Credentials cannot appear in public settings"));
            }
        }
        if !settings.enabled {
            key.clear();
            mcp_key.clear();
        }
        if retain[0] {
            key.clone_from(&old.key);
        }
        if retain[1] {
            mcp_key.clone_from(&old.mcp_key);
        }
        mcp::validate(&settings, &mcp_key)?;
        let mut data = serde_json::to_value(&settings).map_err(invalid)?;
        let mut credentials = Bindings::default();
        let mut staged = Vec::new();
        let mut retired = Vec::new();
        let file = if let Some(path) = &self.path {
            let dir = path
                .parent()
                .ok_or_else(|| invalid("Invalid settings path"))?;
            fs::create_dir_all(dir).map_err(failed)?;
            Some(
                tempfile::Builder::new()
                    .rand_bytes(24)
                    .tempfile_in(dir)
                    .map_err(failed)?,
            )
        } else {
            None
        };
        for (i, secret, status, old_status) in [
            (
                0,
                &key,
                &mut credentials.state.api,
                old.credentials.state.api,
            ),
            (
                1,
                &mcp_key,
                &mut credentials.state.mcp,
                old.credentials.state.mcp,
            ),
        ] {
            if retain[i] && old_status != CredentialStatus::SessionOnly {
                credentials.refs[i].clone_from(&old.credentials.refs[i]);
                *status = old_status;
                continue;
            }
            if !secret.is_empty() {
                *status = CredentialStatus::SessionOnly;
            }
            let (Some(path), Some(file), Some(vault)) = (&self.path, &file, &self.vault) else {
                continue;
            };
            if let (Some(scope), Some(reference)) = (&previous[i], &old.credentials.refs[i]) {
                retired.push(account(path, scope, reference));
            }
            if let Some(scope) = &next[i]
                && !secret.is_empty()
            {
                // New accounts ensure a failed profile write never replaces the active secret.
                let reference = file
                    .path()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                let id = account(path, scope, &reference);
                if vault.set(&id, secret) {
                    credentials.refs[i] = Some(reference);
                    *status = CredentialStatus::Stored;
                    staged.push(id);
                }
            }
        }
        let persist = || -> CoreResult<Option<[u8; 32]>> {
            data[REFS] = json!(credentials.refs);
            let bytes = serde_json::to_vec_pretty(&data).map_err(invalid)?;
            if bytes.len() > MAX_SETTINGS {
                return Err(invalid("Assistant settings exceed 64 KiB"));
            }
            if let (Some(path), Some(mut file)) = (&self.path, file) {
                file.write_all(&bytes).map_err(failed)?;
                file.persist(path).map_err(failed)?;
                Ok(Some(Sha256::digest(&bytes).into()))
            } else {
                Ok(None)
            }
        };
        let persisted_digest = match persist() {
            Ok(digest) => digest,
            Err(error) => {
                if let Some(vault) = &self.vault {
                    let mut cleanup_failed = false;
                    for id in staged {
                        cleanup_failed |= !vault.delete(&id);
                    }
                    if cleanup_failed {
                        return Err(failed(format!(
                            "{error}. Could not remove unused system credentials"
                        )));
                    }
                }
                return Err(error);
            }
        };
        if let Some(vault) = &self.vault {
            for id in retired {
                credentials.state.cleanup_failed |= !vault.delete(&id);
            }
        }
        if self.path.is_some() {
            *self
                .synced_digest
                .write()
                .unwrap_or_else(|e| e.into_inner()) = persisted_digest;
        }
        let static_mcp_unchanged = old.settings.enabled == settings.enabled
            && old.settings.mcp_endpoint == settings.mcp_endpoint
            && old.settings.mcp_header == settings.mcp_header
            && old.settings.mcp_command == settings.mcp_command
            && old.settings.mcp_args == settings.mcp_args
            && old.settings.mcp_env == settings.mcp_env
            && old.settings.mcp_servers == settings.mcp_servers
            && retain[1];
        let clients = if static_mcp_unchanged {
            old.clients.clone()
        } else {
            Default::default()
        };
        let plugin_bridge = old
            .plugin_bridge
            .clone()
            .or_else(|| self.plugin_bridge_opt());
        *self.session.write().unwrap_or_else(|e| e.into_inner()) = Session {
            settings,
            key,
            mcp_key,
            credentials,
            clients,
            sandboxed: self.sandboxed,
            plugin_bridge,
        };
        let next = self.slot.revision.fetch_add(1, Ordering::AcqRel) + 1;
        self.synced_rev.store(next, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
