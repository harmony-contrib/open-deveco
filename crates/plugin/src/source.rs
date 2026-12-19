//! Trust roots come only from the embedding application. A package cannot
//! supply a public key, select an installation source, or widen its identity.
use crate::{
    api::Release,
    package::{Package, check_resource, read_bounded, valid_id},
    registry::Record,
};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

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
struct Config {
    #[serde(default)]
    sources: Vec<Source>,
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

pub(super) struct Sources(BTreeMap<String, Source>);

impl Sources {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 256 * 1024 {
            return Err("Source configuration exceeds 256 KiB".into());
        }
        let cfg: Config = toml::from_slice(bytes).map_err(|e| format!("Plugin sources: {e}"))?;
        if cfg.sources.len() > 64 {
            return Err("At most 64 plugin sources may be configured".into());
        }
        let mut sources = BTreeMap::new();
        for source in cfg.sources {
            if !valid_id(&source.id) || !source.directory.is_absolute() {
                return Err(format!("Invalid source ID or directory: {}", source.id));
            }
            hex::<32>(&source.public_key).map_err(|e| format!("{}: {e}", source.id))?;
            if sources.insert(source.id.clone(), source).is_some() {
                return Err("Duplicate plugin source ID".into());
            }
        }
        Ok(Self(sources))
    }

    pub(super) fn reserved(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }

    pub fn local(&self, dir: &Path) -> Result<Import, String> {
        let source = dir.canonicalize().map_err(|e| e.to_string())?;
        let package = Package::read(&source)?;
        if self.0.contains_key(&package.manifest.id) {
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
        for id in self.0.keys() {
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
        self.0
            .get(id)
            .ok_or_else(|| format!("No trusted source for {id}"))?
            .candidate(installed)
            .map_err(|e| format!("{id}: {e}"))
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
