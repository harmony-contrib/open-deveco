use crate::api::storage::{Values, validate, validate_key};
use serde::{Serialize, de::DeserializeOwned};

/// OS keyring credentials exposed by the `storage.secrets` permission.
/// Values are scoped by plugin ID and active workspace and are never written
/// to the plaintext private storage snapshot.
pub struct Secrets;

impl Secrets {
    /// Read a credential. A missing key returns `None`.
    pub fn get(key: &str) -> Result<Option<String>, String> {
        crate::host::secret_get(key)
    }

    /// Store or replace a credential.
    pub fn set(key: &str, value: &str) -> Result<(), String> {
        crate::host::secret_set(key, value)
    }

    /// Delete a credential and report whether it was present.
    pub fn delete(key: &str) -> Result<bool, String> {
        crate::host::secret_delete(key)
    }
}

/// The calling plugin's private JSON snapshot, available with `storage.private`.
/// Changes commit together only after a successful invocation. Use these values
/// for non-sensitive preferences or history, never for credentials.
pub struct Storage {
    values: Option<Values>,
    dirty: bool,
}

impl Storage {
    pub(crate) fn new(values: Option<Values>) -> Self {
        Self {
            values,
            dirty: false,
        }
    }

    /// Check whether this call has access to private storage.
    pub fn available(&self) -> bool {
        self.values.is_some()
    }

    fn values(&self) -> Result<&Values, String> {
        self.values
            .as_ref()
            .ok_or_else(|| "Missing storage.private permission".into())
    }

    /// Read a typed value. A missing key returns None. A wrong type returns an error.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, String> {
        validate_key(key)?;
        self.values()?
            .get(key)
            .map(|value| T::deserialize(value).map_err(|e| e.to_string()))
            .transpose()
    }

    /// Stage a JSON-serializable value for commit.
    pub fn set<T: Serialize>(&mut self, key: &str, value: T) -> Result<(), String> {
        validate_key(key)?;
        let values = self
            .values
            .as_mut()
            .ok_or("Missing storage.private permission")?;
        let encoded = serde_json::to_value(value).map_err(|e| e.to_string())?;
        if values.get(key) != Some(&encoded) {
            values.insert(key.into(), encoded);
            self.dirty = true;
        }
        Ok(())
    }

    /// Remove a single key and report whether it was present.
    pub fn remove(&mut self, key: &str) -> Result<bool, String> {
        validate_key(key)?;
        let values = self
            .values
            .as_mut()
            .ok_or("Missing storage.private permission")?;
        let removed = values.remove(key).is_some();
        self.dirty |= removed;
        Ok(removed)
    }

    /// Remove every key owned by this plugin.
    pub fn clear(&mut self) -> Result<(), String> {
        let values = self
            .values
            .as_mut()
            .ok_or("Missing storage.private permission")?;
        self.dirty |= !values.is_empty();
        values.clear();
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<Option<Values>, String> {
        if !self.dirty {
            return Ok(None);
        }
        if let Some(values) = &self.values {
            validate(values)?;
        }
        Ok(self.values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Extension, Request, Response, dispatch, json};

    struct Counter;
    impl Extension for Counter {
        fn invoke_with_storage(
            _request: Request,
            storage: &mut Storage,
        ) -> Result<Response, String> {
            let value = storage.get::<u64>("count")?.unwrap_or_default() + 1;
            storage.set("count", value)?;
            assert!(storage.get::<String>("count").is_err());
            Ok(Response::default())
        }
    }

    #[test]
    fn only_the_host_envelope_grants_storage() {
        assert!(dispatch::<Counter>(r#"{"data":{"storage":{"count":1}}}"#).is_err());
        let output = dispatch::<Counter>(r#"{"storage":{"count":1}}"#).unwrap();
        let reply: crate::api::storage::Reply = serde_json::from_str(&output).unwrap();
        assert_eq!(reply.storage.unwrap()["count"], json!(2));
    }

    #[test]
    fn read_only_calls_do_not_write_and_removal_is_explicit() {
        let snapshot: Values = [("key".into(), json!("value"))].into();
        let storage = Storage::new(Some(snapshot.clone()));
        assert_eq!(
            storage.get::<String>("key").unwrap().as_deref(),
            Some("value")
        );
        assert!(storage.finish().unwrap().is_none());
        let mut storage = Storage::new(Some(snapshot));
        assert!(storage.remove("key").unwrap());
        assert!(!storage.remove("key").unwrap());
        storage.set("x", 42).unwrap();
        storage.clear().unwrap();
        assert!(storage.finish().unwrap().unwrap().is_empty());
    }
}
