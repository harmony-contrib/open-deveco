//! The profile stores only random references. The account derived from each reference
//! also binds the secret to its profile, HTTP endpoint and authentication scheme.
use super::{Assistant, Session, failed, invalid, local, mcp};
use open_deveco_core::{CoreResult, ai::*};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

const MAX_SETTINGS: usize = 64 * 1024;
const REFS: &str = "_credential_refs";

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
        session.settings.mcp_command.clear();
        session.settings.mcp_args.clear();
        session.settings.mcp_env.clear();
        session
            .settings
            .mcp_servers
            .retain(|s| s.command.is_empty());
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
        let mut data: Value = match fs::File::open(&path) {
            Ok(f) => serde_json::from_reader(f.take(MAX_SETTINGS as u64)).map_err(invalid)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(failed(e)),
        };
        let mut session = Session::default();
        if let Some(refs) = data.get_mut(REFS) {
            session.credentials.refs = serde_json::from_value(refs.take()).map_err(invalid)?;
        }
        session.settings = serde_json::from_value(data).map_err(invalid)?;
        restore(&mut session, &path, vault.as_deref(), [true, true]);
        Ok(Self {
            path: Some(path),
            session: RwLock::new(session),
            vault,
            ..Self::default()
        })
    }

    pub(super) fn update_settings(
        &self,
        mut settings: AiSettings,
        mut key: String,
        mut mcp_key: String,
    ) -> CoreResult<()> {
        if self.sandboxed
            && (!settings.mcp_command.is_empty()
                || !settings.mcp_args.is_empty()
                || settings.mcp_servers.iter().any(|s| !s.command.is_empty()))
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
        let _guard = self.configuring.lock().unwrap_or_else(|e| e.into_inner());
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
        let persist = || {
            data[REFS] = json!(credentials.refs);
            let bytes = serde_json::to_vec_pretty(&data).map_err(invalid)?;
            if bytes.len() > MAX_SETTINGS {
                return Err(invalid("Assistant settings exceed 64 KiB"));
            }
            if let (Some(path), Some(mut file)) = (&self.path, file) {
                file.write_all(&bytes).map_err(failed)?;
                file.persist(path).map_err(failed)?;
            }
            Ok(())
        };
        if let Err(error) = persist() {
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
        if let Some(vault) = &self.vault {
            for id in retired {
                credentials.state.cleanup_failed |= !vault.delete(&id);
            }
        }
        *self.session.write().unwrap_or_else(|e| e.into_inner()) = Session {
            settings,
            key,
            mcp_key,
            credentials,
            clients: Default::default(),
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests;
