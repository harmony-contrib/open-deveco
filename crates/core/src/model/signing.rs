use super::SigningConfig;
use std::path::PathBuf;

impl std::fmt::Debug for SigningConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningConfig")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProductSigning {
    pub name: String,
    pub bundle: String,
    pub config: Option<String>,
    pub sign_on_build: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SigningSettings {
    pub revision: String,
    pub configs: Vec<SigningConfig>,
    pub products: Vec<ProductSigning>,
    pub selected_product: String,
}

/// An existing store is only opened for reading. A new store is never overwritten.
#[derive(Clone, Default)]
pub struct KeyRequest {
    pub store: PathBuf,
    pub existing: bool,
    pub alias: String,
    pub store_password: String,
    pub key_password: String,
    pub subject: String,
    pub years: u32,
    pub csr: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CertificateInfo {
    pub subject: String,
    pub issuer: String,
    pub valid_from: String,
    pub valid_until: String,
    pub valid_now: bool,
    pub sha256: String,
}

/// Integrity and certificate dates do not establish trust in the issuer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureVerification {
    pub block_version: u32,
    pub package_sha256: [u8; 32],
    pub algorithm: String,
    pub certificate: CertificateInfo,
    pub debug: bool,
}

/// Developer team returned by an optional external signing adapter.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SigningTeam {
    pub id: String,
    pub name: String,
}

/// Registered app returned by an optional external signing adapter.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SigningApp {
    pub id: String,
    pub name: String,
    pub bundle: String,
}
