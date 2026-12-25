//! Trust roots come only from the embedding application. A package cannot
//! supply a public key, select an installation source, or widen its identity.
use crate::{
    api::{PluginSourceIssue, Release},
    package::{Package, check_resource, read_bounded, valid_id},
    registry::Record,
};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const MAX_SOURCE_BYTES: usize = 256 * 1024;
const MAX_SOURCES: usize = 64;

/// Compute the exact lowercase ASCII SHA-256 digest signed by a distributor.
/// The digest covers the raw manifest and every referenced package resource.
/// Write the Ed25519 signature as hex to extension.sig beside extension.toml.
pub fn package_digest(dir: &Path) -> Result<String, String> {
    Ok(Package::read(dir)?.digest)
}

pub(super) fn hex<const N: usize>(value: &str) -> Result<[u8; N], String> {
    if value.len() != N * 2 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("Expected {} hexadecimal digits", N * 2));
    }
    let mut result = [0; N];
    for (i, byte) in result.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[2 * i..2 * i + 2], 16)
            .map_err(|_| "Invalid hexadecimal digit")?;
    }
    Ok(result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    id: String,
    directory: PathBuf,
    public_key: String,
}

/// Persist the signature and the version floor separately from the immutable
/// package. A disconnected source does not prevent offline verification.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Pin {
    key: [u8; 32],
    signature: String,
    version: String,
}

impl Pin {
    pub(super) fn version(&self) -> &str {
        &self.version
    }

    pub(super) fn read(key: [u8; 32], source: &Path, package: &Package) -> Result<Self, String> {
        let raw = read_bounded(&check_resource(source, "extension.sig")?, 256)?;
        let signature = std::str::from_utf8(&raw).map_err(|_| "Invalid signature encoding")?;
        let pin = Self {
            key,
            signature: signature.trim().to_owned(),
            version: package.manifest.version.clone(),
        };
        pin.verify(package)?;
        Ok(pin)
    }

    pub(super) fn check_key(&self, key: &str) -> Result<(), String> {
        if hex::<32>(key)? != self.key {
            return Err("Marketplace key no longer matches package signature".into());
        }
        Ok(())
    }

    pub fn verify(&self, package: &Package) -> Result<(), String> {
        if package.manifest.version != self.version {
            return Err("Installed version differs from the signed version".into());
        }
        let signature = hex::<64>(&self.signature)?;
        UnparsedPublicKey::new(&ED25519, self.key)
            .verify(package.digest.as_bytes(), &signature)
            .map_err(|_| "Invalid plugin signature".into())
    }
}

/// All resources are captured once. Installation consumes the same bytes
/// whose fingerprint was verified, even if the source changes meanwhile.
pub(super) struct Import {
    pub source: PathBuf,
    pub package: Package,
    pub pin: Option<Pin>,
}

#[derive(Default)]
pub(super) struct Sources {
    entries: BTreeMap<String, Source>,
    /// IDs named by any syntactically valid entry, including rejected ones.
    /// Keeping them reserved prevents a broken source from silently authorizing
    /// a local or marketplace installation for the same plugin ID.
    reserved_ids: BTreeSet<String>,
    pub(super) file_error: Option<String>,
    pub(super) issues: Vec<PluginSourceIssue>,
}

impl Sources {
    pub(super) fn with_error(error: String) -> Self {
        Self {
            file_error: Some(error),
            ..Self::default()
        }
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Parse every entry independently so one invalid source cannot hide
    /// valid sources or disable the rest of the plugin host.
    pub fn parse(bytes: &[u8]) -> Self {
        if bytes.len() > MAX_SOURCE_BYTES {
            return Self::with_error("Source configuration exceeds 256 KiB".into());
        }
        let value: toml::Value = match toml::from_slice(bytes) {
            Ok(value) => value,
            Err(error) => return Self::with_error(format!("Invalid TOML: {error}")),
        };
        let Some(table) = value.as_table() else {
            return Self::with_error("Expected a TOML table with [[sources]] entries".into());
        };
        let mut file_errors = Vec::new();
        for key in table.keys() {
            if key.as_str() != "sources" {
                file_errors.push(format!(
                    "Unknown field `{key}`; only `sources` is supported"
                ));
            }
        }
        let entries: &[toml::Value] = match table.get("sources") {
            None => &[],
            Some(toml::Value::Array(entries)) => entries,
            Some(_) => {
                file_errors.push("`sources` must be an array of tables".into());
                &[]
            }
        };
        if entries.len() > MAX_SOURCES {
            file_errors.push(format!(
                "At most {MAX_SOURCES} plugin sources may be configured; extra entries were ignored"
            ));
        }
        let mut sources = Self::default();
        for (index, value) in entries.iter().take(MAX_SOURCES).enumerate() {
            let entry = index + 1;
            let Some(table) = value.as_table() else {
                sources.issues.push(PluginSourceIssue {
                    entry,
                    source: None,
                    message: "Expected a table with id, directory and public_key".into(),
                });
                continue;
            };
            let id = table
                .get("id")
                .and_then(toml::Value::as_str)
                .map(str::to_owned);
            if let Some(id) = &id
                && valid_id(id)
            {
                sources.reserved_ids.insert(id.clone());
            }
            let source: Source = match value.clone().try_into() {
                Ok(source) => source,
                Err(error) => {
                    sources.issues.push(PluginSourceIssue {
                        entry,
                        source: id,
                        message: error.message().to_owned(),
                    });
                    continue;
                }
            };
            if !valid_id(&source.id) {
                sources.issues.push(PluginSourceIssue {
                    entry,
                    source: Some(source.id.clone()),
                    message: format!(
                        "Invalid source ID `{}`; use up to 128 letters, digits, dots, hyphens or underscores with nonempty dot-separated parts",
                        source.id
                    ),
                });
                continue;
            }
            if !source.directory.is_absolute() {
                sources.issues.push(PluginSourceIssue {
                    entry,
                    source: Some(source.id.clone()),
                    message: format!(
                        "Directory `{}` must be an absolute path",
                        source.directory.display()
                    ),
                });
                continue;
            }
            if let Err(error) = hex::<32>(&source.public_key) {
                sources.issues.push(PluginSourceIssue {
                    entry,
                    source: Some(source.id.clone()),
                    message: format!("Invalid public_key: {error}"),
                });
                continue;
            }
            if sources.entries.contains_key(&source.id) {
                sources.issues.push(PluginSourceIssue {
                    entry,
                    source: Some(source.id.clone()),
                    message: format!("Duplicate source ID `{}`; this entry is ignored", source.id),
                });
                continue;
            }
            sources.entries.insert(source.id.clone(), source);
        }
        if !file_errors.is_empty() {
            sources.file_error = Some(file_errors.join("; "));
        }
        sources
    }

    pub(super) fn reserved(&self, id: &str) -> bool {
        self.reserved_ids.contains(id)
    }

    pub fn local(&self, dir: &Path) -> Result<Import, String> {
        let source = dir.canonicalize().map_err(|e| e.to_string())?;
        let package = Package::read(&source)?;
        if self.reserved(&package.manifest.id) {
            return Err(format!("{} requires a signed release", package.manifest.id));
        }
        Ok(Import {
            source,
            package,
            pin: None,
        })
    }

    pub fn updates(&self, records: &BTreeMap<String, Record>) -> Result<Vec<Release>, String> {
        let mut releases = Vec::new();
        for id in self.entries.keys() {
            let installed = records.get(id);
            if installed.is_some_and(|record| record.pin.is_none() || record.market.is_some()) {
                continue;
            }
            let (release, _) = self.signed(id, installed)?;
            if release.installed_version.as_ref() != Some(&release.version) {
                releases.push(release);
            }
        }
        Ok(releases)
    }

    pub fn signed(
        &self,
        id: &str,
        installed: Option<&Record>,
    ) -> Result<(Release, Import), String> {
        match self.entries.get(id) {
            Some(source) => source
                .candidate(installed)
                .map_err(|e| format!("{id}: {e}")),
            None if self.reserved(id) => Err(format!(
                "No valid trusted source for {id}; fix the plugin source configuration"
            )),
            None => Err(format!("No trusted source for {id}")),
        }
    }
}

impl Source {
    fn candidate(&self, installed: Option<&Record>) -> Result<(Release, Import), String> {
        let source = self.directory.canonicalize().map_err(|e| e.to_string())?;
        let key = hex::<32>(&self.public_key)?;
        let previous = if let Some(record) = installed {
            let pin = record
                .pin
                .as_ref()
                .ok_or("Cannot replace a local installation")?;
            if pin.key != key || Path::new(&record.source) != source {
                return Err("The configured signing key or directory changed".into());
            }
            Some(pin.version.clone())
        } else {
            None
        };
        let package = Package::read(&source)?;
        let manifest = &package.manifest;
        if manifest.id != self.id {
            return Err("Signed package ID differs from the trusted source ID".into());
        }
        let pin = Pin::read(key, &source, &package)?;
        if let (Some(old), Some(record)) = (&previous, installed) {
            let next = semver::Version::parse(&manifest.version).map_err(|e| e.to_string())?;
            let old = semver::Version::parse(old).map_err(|e| e.to_string())?;
            match next.cmp_precedence(&old) {
                Ordering::Less => return Err("Signed plugin downgrade rejected".into()),
                Ordering::Equal if record.digest != package.digest => {
                    return Err("Signed plugin content changed without a version increase".into());
                }
                _ => {}
            }
        }
        let release = Release {
            id: self.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            description: manifest.description.clone(),
            permissions: manifest.permissions.clone(),
            digest: package.digest.clone(),
            installed_version: previous,
        };
        Ok((
            release,
            Import {
                source,
                package,
                pin: Some(pin),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> String {
        "ab".repeat(32)
    }

    fn source(id: &str, dir: &str, public_key: &str) -> String {
        let dir = toml::Value::String(dir.into());
        format!("[[sources]]\nid = \"{id}\"\ndirectory = {dir}\npublic_key = \"{public_key}\"\n")
    }

    fn abs(name: &str) -> String {
        if cfg!(windows) {
            format!(r"C:\opt\plugins\{name}")
        } else {
            format!("/opt/plugins/{name}")
        }
    }

    #[test]
    fn parse_isolates_invalid_entries_and_reserves_their_ids() {
        let key = key();
        let missing_dir = toml::Value::String(abs("two"));
        let missing_key = format!("[[sources]]\nid = \"missing.key\"\ndirectory = {missing_dir}\n");
        let config = format!(
            "{}{}{}{}{}{}",
            source("valid.one", &abs("one"), &key),
            missing_key,
            source("relative.dir", "plugins/three", &key),
            source("bad.key", &abs("four"), "zz"),
            source("valid.one", &abs("five"), &key),
            source("unknown.field", &abs("six"), &key) + "extra = true\n",
        );
        let sources = Sources::parse(config.as_bytes());
        assert_eq!(sources.len(), 1);
        assert!(sources.entries.contains_key("valid.one"));
        assert!(sources.file_error.is_none());
        assert_eq!(sources.issues.len(), 5);
        for (index, id, needle) in [
            (2, "missing.key", "missing field `public_key`"),
            (3, "relative.dir", "absolute path"),
            (4, "bad.key", "public_key"),
            (5, "valid.one", "Duplicate source ID"),
            (6, "unknown.field", "unknown field `extra`"),
        ] {
            let issue = sources
                .issues
                .iter()
                .find(|issue| issue.entry == index)
                .unwrap_or_else(|| panic!("entry {index}"));
            assert_eq!(issue.source.as_deref(), Some(id));
            assert!(issue.message.contains(needle), "{issue:?}");
        }
        for id in [
            "valid.one",
            "missing.key",
            "relative.dir",
            "bad.key",
            "unknown.field",
        ] {
            assert!(sources.reserved(id), "{id}");
        }
    }

    #[test]
    fn file_errors_keep_valid_entries_and_report_document_problems() {
        let malformed = Sources::parse(b"[[sources]\nid = \"broken\"\n");
        assert!(
            malformed
                .file_error
                .as_deref()
                .unwrap()
                .contains("Invalid TOML")
        );
        assert_eq!(malformed.len(), 0);

        let key = key();
        let mixed = format!(
            "unexpected = true\n{}",
            source("valid.one", &abs("one"), &key)
        );
        let sources = Sources::parse(mixed.as_bytes());
        assert_eq!(sources.len(), 1);
        assert!(
            sources
                .file_error
                .as_deref()
                .unwrap()
                .contains("unexpected")
        );
        assert!(sources.issues.is_empty());

        let mut many = String::new();
        for index in 0..65 {
            many.push_str(&source(
                &format!("source.{index}"),
                &abs(&index.to_string()),
                &key,
            ));
        }
        let sources = Sources::parse(many.as_bytes());
        assert_eq!(sources.len(), 64);
        assert!(
            sources
                .file_error
                .as_deref()
                .unwrap()
                .contains("At most 64")
        );

        let oversized = Sources::parse(&vec![b' '; MAX_SOURCE_BYTES + 1]);
        assert!(oversized.file_error.as_deref().unwrap().contains("256 KiB"));
    }

    #[test]
    fn reserved_id_cannot_resolve_without_a_valid_source() {
        let sources =
            Sources::parse(source("example.tools", "/opt/plugins/tools", "zz").as_bytes());
        assert_eq!(sources.len(), 0);
        assert!(sources.reserved("example.tools"));
        let error = sources.signed("example.tools", None).err().unwrap();
        assert!(error.contains("No valid trusted source"));
        let absent = sources.signed("example.missing", None).err().unwrap();
        assert!(absent.contains("No trusted source"));
    }
}
