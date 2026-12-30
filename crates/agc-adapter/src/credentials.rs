//! Credential storage backed by the OS keyring with optional environment overrides.
//! Secrets are never persisted in plaintext files or printed in diagnostics.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};

const KEYRING_SERVICE: &str = "com.opendeveco.desktop.agc";
const KEYRING_ACCOUNT: &str = "api-client";

pub const ENV_CLIENT_ID: &str = "AGC_CLIENT_ID";
pub const ENV_CLIENT_SECRET: &str = "AGC_CLIENT_SECRET";
pub const ENV_DEVICE_TYPE: &str = "AGC_DEVICE_TYPE";

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Credentials {
    pub client_id: String,
    pub client_secret: String,
    #[serde(default = "default_device_type")]
    pub device_type: u32,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("client_id_masked", &mask_client_id(&self.client_id))
            .field("device_type", &self.device_type)
            .finish_non_exhaustive()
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
    fn load(&self) -> Result<Option<Credentials>, String>;
    fn save(&self, creds: &Credentials) -> Result<(), String>;
    fn clear(&self) -> Result<(), String>;
}

pub struct SystemKeyring;

impl SystemKeyring {
    fn entry() -> Result<keyring::Entry, String> {
        keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .map_err(|_| "Cannot access OS credential store".to_owned())
    }
}

impl CredentialStore for SystemKeyring {
    fn load(&self) -> Result<Option<Credentials>, String> {
        let entry = Self::entry()?;
        match entry.get_password() {
            Ok(raw) => {
                let creds: Credentials = serde_json::from_str(&raw).map_err(|_| {
                    "Stored AGC credentials are malformed; run login again".to_owned()
                })?;
                validate_credentials(&creds)?;
                Ok(Some(creds))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err("Cannot read credentials from OS credential store".to_owned()),
        }
    }

    fn save(&self, creds: &Credentials) -> Result<(), String> {
        validate_credentials(creds)?;
        let raw = serde_json::to_string(creds)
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

/// Resolve active credentials: explicit env vars take precedence over the OS keyring.
pub fn resolve_credentials(
    store: &dyn CredentialStore,
) -> Result<Option<(Credentials, CredentialSource)>, String> {
    resolve_with_env(
        store,
        std::env::var(ENV_CLIENT_ID).ok(),
        std::env::var(ENV_CLIENT_SECRET).ok(),
        std::env::var(ENV_DEVICE_TYPE).ok(),
    )
}

pub(crate) fn resolve_with_env(
    store: &dyn CredentialStore,
    env_id: Option<String>,
    env_secret: Option<String>,
    env_device_type: Option<String>,
) -> Result<Option<(Credentials, CredentialSource)>, String> {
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
            };
            validate_credentials(&creds)?;
            Ok(Some((creds, CredentialSource::Env)))
        }
        (Some(_), None) | (None, Some(_)) => {
            Err("Set both AGC_CLIENT_ID and AGC_CLIENT_SECRET together".to_owned())
        }
        (None, None) => match store.load()? {
            Some(mut creds) => {
                if let Some(dt) = override_device_type {
                    creds.device_type = dt;
                }
                Ok(Some((creds, CredentialSource::Keyring)))
            }
            None => Ok(None),
        },
    }
}

/// Read `client_id` and `client_secret` either from a single JSON object on stdin
/// or via two line prompts.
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
    }
    let input: LoginInput =
        serde_json::from_str(raw).map_err(|_| "Invalid login JSON payload".to_owned())?;
    let creds = Credentials {
        client_id: input.client_id.trim().to_owned(),
        client_secret: input.client_secret.trim().to_owned(),
        device_type: input.device_type.unwrap_or_else(default_device_type),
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
        saved: RefCell<Option<Credentials>>,
    }

    impl CredentialStore for MemoryStore {
        fn load(&self) -> Result<Option<Credentials>, String> {
            Ok(self.saved.borrow().clone())
        }
        fn save(&self, creds: &Credentials) -> Result<(), String> {
            validate_credentials(creds)?;
            *self.saved.borrow_mut() = Some(creds.clone());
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
            .save(&Credentials {
                client_id: "stored-12345".into(),
                client_secret: "stored-secret".into(),
                device_type: 5,
            })
            .unwrap();
        let (creds, source) = resolve_with_env(&store, None, None, None).unwrap().unwrap();
        assert_eq!(source, CredentialSource::Keyring);
        assert_eq!(creds.client_id, "stored-12345");
        assert_eq!(creds.device_type, 5);

        let (creds, source) = resolve_with_env(
            &store,
            Some("env-9999".into()),
            Some("env-secret".into()),
            Some("19".into()),
        )
        .unwrap()
        .unwrap();
        assert_eq!(source, CredentialSource::Env);
        assert_eq!(creds.device_type, 19);

        assert!(resolve_with_env(&store, Some("only-id".into()), None, None).is_err());
        assert!(resolve_with_env(&store, None, None, Some("0".into())).is_err());
    }

    #[test]
    fn masks_client_id_and_never_exposes_secret_in_debug() {
        let creds = Credentials {
            client_id: "1234567890".into(),
            client_secret: "super-secret-value".into(),
            device_type: 4,
        };
        let dbg = format!("{creds:?}");
        assert!(!dbg.contains("super-secret-value"));
        assert!(!dbg.contains("1234567890"));
        assert!(dbg.contains("****7890"));
        assert_eq!(mask_client_id("abc"), "****");
    }

    #[test]
    fn parses_prompt_and_json_login_inputs() {
        let mut out = Vec::new();
        let mut line_in = &b"my-client-id\nmy-secret\n"[..];
        let creds = prompt_credentials(&mut line_in, &mut out).unwrap();
        assert_eq!(creds.client_id, "my-client-id");
        assert_eq!(creds.device_type, 4);

        let creds =
            parse_login_json(r#"{"clientId":"cid-12345","clientSecret":"sec-abc","deviceType":5}"#)
                .unwrap();
        assert_eq!(creds.device_type, 5);
    }
}
