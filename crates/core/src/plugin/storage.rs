//! Private SDK wire envelopes. The public Request and Response remain unchanged.

use super::{Request, Response};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub type Values = BTreeMap<String, Value>;
pub const LIMIT: usize = 64 * 1024;

#[derive(Serialize, Deserialize)]
pub struct Call {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<Values>,
    #[serde(flatten)]
    pub request: Request,
}

#[derive(Serialize, Deserialize)]
pub struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<Values>,
    #[serde(flatten)]
    pub response: Response,
}

pub fn validate_key(key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > 128 || key.chars().any(char::is_control) {
        return Err("Storage keys must be 1–128 bytes without control characters".into());
    }
    Ok(())
}

pub fn validate(values: &Values) -> Result<(), String> {
    if values.len() > 256 {
        return Err("Plugin storage exceeds 256 keys".into());
    }
    for key in values.keys() {
        validate_key(key)?;
    }
    let bytes = serde_json::to_vec(values).map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err("Plugin storage exceeds 64 KiB".into());
    }
    Ok(())
}
