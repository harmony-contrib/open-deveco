//! Credential storage backed by the OS keyring with optional environment overrides.
//! Supports one or more API client profiles (teams). Secrets are never persisted
//! in plaintext files or printed in diagnostics.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};

const KEYRING_SERVICE: &str = "com.opendeveco.desktop.agc";
const KEYRING_ACCOUNT: &str = "api-client";

pub const ENV_CLIENT_ID: &str = "AGC_CLIENT_ID";
pub const ENV_CLIENT_SECRET: &str = "AGC_CLIENT_SECRET";
pub const ENV_DEVICE_TYPE: &str = "AGC_DEVICE_TYPE";
pub const ENV_TEAM_ID: &str = "AGC_TEAM_ID";
pub const ENV_TEAM_NAME: &str = "AGC_TEAM_NAME";

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Credentials {
    pub client_id: String,
    pub client_secret: String,
    #[serde(default = "default_device_type")]
    pub device_type: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_name: Option<String>,
}

impl Credentials {
    pub fn team_id(&self) -> String {
        self.team_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| mask_client_id(&self.client_id))
    }

    pub fn team_name(&self) -> String {
        self.team_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("AGC {}", mask_client_id(&self.client_id)))
    }
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("client_id_masked", &mask_client_id(&self.client_id))
            .field("team_id", &self.team_id())
            .field("team_name", &self.team_name())
            .field("device_type", &self.device_type)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredConfig {
    pub active: String,
    pub teams: Vec<Credentials>,
}

impl StoredConfig {
    pub fn upsert(&mut self, creds: Credentials) {
        let id = creds.team_id();
        if let Some(existing) = self.teams.iter_mut().find(|item| item.team_id() == id) {
            *existing = creds;
        } else {
            self.teams.push(creds);
        }
        self.active = id;
    }

    pub fn find(&self, requested: Option<&str>) -> Option<&Credentials> {
        let req = requested.map(str::trim).filter(|s| !s.is_empty());
        if let Some(target) = req {
            self.teams
                .iter()
                .find(|item| item.team_id() == target || item.team_name() == target)
                .or_else(|| (self.teams.len() == 1).then(|| &self.teams[0]))
        } else {
            self.teams
                .iter()
                .find(|item| item.team_id() == self.active)
                .or_else(|| self.teams.first())
        }
    }
}

pub const fn default_device_type() -> u32 {
    // Huawei AGC deviceType: 4 = phone, 5 = tablet, 19 = PC / 2-in-1.
    4
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialSource {
    Env,
    Keyring,
}

impl CredentialSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::Keyring => "keyring",
        }
    }
}

pub trait CredentialStore {
    fn load_config(&self) -> Result<Option<StoredConfig>, String>;
    fn save_config(&self, config: &StoredConfig) -> Result<(), String>;
    fn clear(&self) -> Result<(), String>;

    fn upsert(&self, creds: Credentials) -> Result<(), String> {
        validate_credentials(&creds)?;
        let mut cfg = self.load_config()?.unwrap_or_default();
        cfg.upsert(creds);
        self.save_config(&cfg)
    }
}

pub struct SystemKeyring;

impl SystemKeyring {
    fn entry() -> Result<keyring::Entry, String> {
        keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .map_err(|_| "Cannot access OS credential store".to_owned())
    }
}

impl CredentialStore for SystemKeyring {
    fn load_config(&self) -> Result<Option<StoredConfig>, String> {
        let entry = Self::entry()?;
        match entry.get_password() {
            Ok(raw) => {
                let cfg = parse_stored_config(&raw)?;
                Ok(Some(cfg))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err("Cannot read credentials from OS credential store".to_owned()),
        }
    }

    fn save_config(&self, config: &StoredConfig) -> Result<(), String> {
        for team in &config.teams {
            validate_credentials(team)?;
        }
        let raw = serde_json::to_string(config)
            .map_err(|_| "Cannot serialize AGC credentials".to_owned())?;
        Self::entry()?
            .set_password(&raw)
            .map_err(|_| "Cannot save credentials to OS credential store".to_owned())
    }

    fn clear(&self) -> Result<(), String> {
        let entry = Self::entry()?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err("Cannot remove credentials from OS credential store".to_owned()),
        }
    }
}

pub(crate) fn parse_stored_config(raw: &str) -> Result<StoredConfig, String> {
    if let Ok(cfg) = serde_json::from_str::<StoredConfig>(raw)
        && !cfg.teams.is_empty()
    {
        for team in &cfg.teams {
            validate_credentials(team)?;
        }
        return Ok(cfg);
    }
    let single: Credentials = serde_json::from_str(raw)
        .map_err(|_| "Stored AGC credentials are malformed; run login again".to_owned())?;
    validate_credentials(&single)?;
    let mut cfg = StoredConfig::default();
    cfg.upsert(single);
    Ok(cfg)
}

pub fn validate_credentials(creds: &Credentials) -> Result<(), String> {
    if creds.client_id.trim().is_empty()
        || creds.client_id.len() > 256
        || creds.client_id.chars().any(char::is_control)
    {
        return Err("Invalid AGC client ID".to_owned());
    }
    if creds.client_secret.trim().is_empty()
        || creds.client_secret.len() > 2048
        || creds.client_secret.chars().any(char::is_control)
    {
        return Err("Invalid AGC client secret".to_owned());
    }
    if creds.device_type == 0 {
        return Err("Invalid device type".to_owned());
    }
    Ok(())
}

pub fn mask_client_id(id: &str) -> String {
    let trimmed = id.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        return "****".to_owned();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("****{tail}")
}

/// Resolve all configured teams (env override takes precedence over OS keyring).
pub fn resolve_teams(
    store: &dyn CredentialStore,
) -> Result<Option<(StoredConfig, CredentialSource)>, String> {
    resolve_with_env(
        store,
        std::env::var(ENV_CLIENT_ID).ok(),
        std::env::var(ENV_CLIENT_SECRET).ok(),
        std::env::var(ENV_DEVICE_TYPE).ok(),
        std::env::var(ENV_TEAM_ID).ok(),
        std::env::var(ENV_TEAM_NAME).ok(),
    )
}

pub(crate) fn resolve_with_env(
    store: &dyn CredentialStore,
    env_id: Option<String>,
    env_secret: Option<String>,
    env_device_type: Option<String>,
    env_team_id: Option<String>,
    env_team_name: Option<String>,
) -> Result<Option<(StoredConfig, CredentialSource)>, String> {
    let env_id = env_id.filter(|v| !v.trim().is_empty());
    let env_secret = env_secret.filter(|v| !v.trim().is_empty());
    let override_device_type = match env_device_type.filter(|v| !v.trim().is_empty()) {
        Some(raw) => Some(
            raw.trim()
                .parse::<u32>()
                .ok()
                .filter(|&v| v > 0)
                .ok_or_else(|| "AGC_DEVICE_TYPE must be a positive integer".to_owned())?,
        ),
        None => None,
    };

    match (env_id, env_secret) {
        (Some(client_id), Some(client_secret)) => {
            let creds = Credentials {
                client_id: client_id.trim().to_owned(),
                client_secret: client_secret.trim().to_owned(),
                device_type: override_device_type.unwrap_or_else(default_device_type),
                team_id: env_team_id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty()),
                team_name: env_team_name
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty()),
            };
            validate_credentials(&creds)?;
            let mut cfg = StoredConfig::default();
            cfg.upsert(creds);
            Ok(Some((cfg, CredentialSource::Env)))
        }
        (Some(_), None) | (None, Some(_)) => {
            Err("Set both AGC_CLIENT_ID and AGC_CLIENT_SECRET together".to_owned())
        }
        (None, None) => match store.load_config()? {
            Some(mut cfg) => {
                if let Some(dt) = override_device_type {
                    for team in &mut cfg.teams {
                        team.device_type = dt;
                    }
                }
                Ok(Some((cfg, CredentialSource::Keyring)))
            }
            None => Ok(None),
        },
    }
}

/// Read `client_id` and `client_secret` (and optional team metadata) either
/// from a single JSON object on stdin or via line prompts.
pub fn prompt_credentials(
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> Result<Credentials, String> {
    write!(writer, "AGC Client ID: ").map_err(|e| e.to_string())?;
    writer.flush().map_err(|e| e.to_string())?;
    let mut first = String::new();
    reader
        .read_line(&mut first)
        .map_err(|_| "Cannot read AGC Client ID".to_owned())?;
    let first_trimmed = first.trim();
    if first_trimmed.starts_with('{') {
        let mut raw = first;
        reader
            .read_to_string(&mut raw)
            .map_err(|_| "Cannot read login JSON".to_owned())?;
        return parse_login_json(&raw);
    }
    write!(writer, "AGC Client Secret: ").map_err(|e| e.to_string())?;
    writer.flush().map_err(|e| e.to_string())?;
    let mut secret = String::new();
    reader
        .read_line(&mut secret)
        .map_err(|_| "Cannot read AGC Client Secret".to_owned())?;
    let creds = Credentials {
        client_id: first_trimmed.to_owned(),
        client_secret: secret.trim().to_owned(),
        device_type: default_device_type(),
        team_id: None,
        team_name: None,
    };
    validate_credentials(&creds)?;
    Ok(creds)
}

pub fn parse_login_json(raw: &str) -> Result<Credentials, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct LoginInput {
        client_id: String,
        client_secret: String,
        device_type: Option<u32>,
        team_id: Option<String>,
        team_name: Option<String>,
    }
    let input: LoginInput =
        serde_json::from_str(raw).map_err(|_| "Invalid login JSON payload".to_owned())?;
    let creds = Credentials {
        client_id: input.client_id.trim().to_owned(),
        client_secret: input.client_secret.trim().to_owned(),
        device_type: input.device_type.unwrap_or_else(default_device_type),
        team_id: input
            .team_id
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        team_name: input
            .team_name
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
    };
    validate_credentials(&creds)?;
    Ok(creds)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    pub(crate) struct MemoryStore {
        saved: RefCell<Option<StoredConfig>>,
    }

    impl CredentialStore for MemoryStore {
        fn load_config(&self) -> Result<Option<StoredConfig>, String> {
            Ok(self.saved.borrow().clone())
        }
        fn save_config(&self, cfg: &StoredConfig) -> Result<(), String> {
            for team in &cfg.teams {
                validate_credentials(team)?;
            }
            *self.saved.borrow_mut() = Some(cfg.clone());
            Ok(())
        }
        fn clear(&self) -> Result<(), String> {
            *self.saved.borrow_mut() = None;
            Ok(())
        }
    }

    #[test]
    fn resolves_env_over_keyring_and_rejects_partial_env() {
        let store = MemoryStore::default();
        store
            .upsert(Credentials {
                client_id: "stored-12345".into(),
                client_secret: "stored-secret".into(),
                device_type: 5,
                team_id: Some("team-a".into()),
                team_name: Some("Team A Ltd".into()),
            })
            .unwrap();
        let (cfg, source) = resolve_with_env(&store, None, None, None, None, None)
            .unwrap()
            .unwrap();
        assert_eq!(source, CredentialSource::Keyring);
        let creds = cfg.find(Some("team-a")).unwrap();
        assert_eq!(creds.client_id, "stored-12345");
        assert_eq!(creds.team_name(), "Team A Ltd");
        assert_eq!(creds.device_type, 5);

        let (cfg, source) = resolve_with_env(
            &store,
            Some("env-9999".into()),
            Some("env-secret".into()),
            Some("19".into()),
            Some("env-team".into()),
            Some("Env Team".into()),
        )
        .unwrap()
        .unwrap();
        assert_eq!(source, CredentialSource::Env);
        let creds = cfg.find(None).unwrap();
        assert_eq!(creds.device_type, 19);
        assert_eq!(creds.team_name(), "Env Team");

        assert!(resolve_with_env(&store, Some("only-id".into()), None, None, None, None).is_err());
        assert!(resolve_with_env(&store, None, None, Some("0".into()), None, None).is_err());
    }

    #[test]
    fn masks_client_id_and_never_exposes_secret_in_debug() {
        let creds = Credentials {
            client_id: "1234567890".into(),
            client_secret: "super-secret-value".into(),
            device_type: 4,
            team_id: None,
            team_name: None,
        };
        let dbg = format!("{creds:?}");
        assert!(!dbg.contains("super-secret-value"));
        assert!(!dbg.contains("1234567890"));
        assert!(dbg.contains("****7890"));
        assert_eq!(mask_client_id("abc"), "****");
    }

    #[test]
    fn parses_legacy_single_and_multi_team_configs() {
        let legacy_snake = r#"{"client_id":"legacy-1234","client_secret":"sec","device_type":4}"#;
        let cfg = parse_stored_config(legacy_snake).unwrap();
        assert_eq!(cfg.teams.len(), 1);

        let store = MemoryStore::default();
        store
            .upsert(
                parse_login_json(
                    r#"{"clientId":"cid-1","clientSecret":"s1","teamId":"t1","teamName":"Alpha Ltd"}"#,
                )
                .unwrap(),
            )
            .unwrap();
        store
            .upsert(
                parse_login_json(
                    r#"{"clientId":"cid-2","clientSecret":"s2","teamId":"t2","teamName":"Beta Ltd"}"#,
                )
                .unwrap(),
            )
            .unwrap();
        let cfg = store.load_config().unwrap().unwrap();
        assert_eq!(cfg.teams.len(), 2);
        assert_eq!(cfg.find(Some("t1")).unwrap().team_name(), "Alpha Ltd");
        assert_eq!(cfg.find(Some("Beta Ltd")).unwrap().team_id(), "t2");
    }

    #[test]
    fn parses_prompt_and_json_login_inputs() {
        let mut out = Vec::new();
        let mut line_in = &b"my-client-id\nmy-secret\n"[..];
        let creds = prompt_credentials(&mut line_in, &mut out).unwrap();
        assert_eq!(creds.client_id, "my-client-id");
        assert_eq!(creds.device_type, 4);

        let creds = parse_login_json(
            r#"{"clientId":"cid-12345","clientSecret":"sec-abc","deviceType":5,"teamId":"team-x","teamName":"X Co"}"#,
        )
        .unwrap();
        assert_eq!(creds.device_type, 5);
        assert_eq!(creds.team_id(), "team-x");
        assert_eq!(creds.team_name(), "X Co");
    }
}
