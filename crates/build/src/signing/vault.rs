//! Credentials stay in the per-user data directory. Bind authenticated
//! ciphertext to the canonical project and each entry to its public material.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use open_deveco_core::{CoreResult, SigningConfig};
use ring::{
    aead::{self, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use super::{invalid, io_error};

pub(super) fn directory(base: &Path) -> CoreResult<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(base).map_err(io_error)?;
    let metadata = base.symlink_metadata().map_err(io_error)?;
    if !metadata.is_dir() {
        return Err(invalid("Invalid signing directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(invalid("Signing directory must be private (0700)"));
        }
    }
    Ok(())
}

pub(super) fn identity(c: &SigningConfig) -> String {
    format!(
        "{:x}",
        Sha256::digest(
            serde_json::json!([
                c.name,
                c.store_file,
                c.key_alias,
                c.certpath,
                c.profile,
                c.sign_alg
            ])
            .to_string()
        )
    )
}

pub(super) struct Vault {
    path: PathBuf,
    binding: Vec<u8>,
}

fn failure(_: ring::error::Unspecified) -> open_deveco_core::CoreError {
    invalid("Cannot unlock local signing credentials")
}

impl Vault {
    pub(super) fn new(base: &Path, root: &Path) -> CoreResult<Self> {
        let binding = root
            .canonicalize()
            .map_err(io_error)?
            .as_os_str()
            .as_encoded_bytes()
            .to_vec();
        Ok(Self {
            path: base.join(format!("{:x}.vault", Sha256::digest(&binding))),
            binding,
        })
    }

    fn key(&self, create: bool) -> CoreResult<LessSafeKey> {
        let path = self.path.with_file_name("master.key");
        if create && !path.try_exists().map_err(io_error)? {
            let mut bytes = [0; 32];
            SystemRandom::new().fill(&mut bytes).map_err(failure)?;
            let mut temp = NamedTempFile::new_in(path.parent().unwrap()).map_err(io_error)?;
            temp.write_all(&bytes).map_err(io_error)?;
            if let Err(e) = temp.persist_noclobber(&path)
                && e.error.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(io_error(e.error));
            }
        }
        let key = fs::read(path).map_err(io_error)?;
        Ok(LessSafeKey::new(
            UnboundKey::new(&aead::AES_256_GCM, &key).map_err(failure)?,
        ))
    }

    pub(super) fn read(&self) -> CoreResult<Value> {
        let mut data = match fs::read(&self.path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
            Err(e) => return Err(io_error(e)),
        };
        let (nonce, body) = data
            .split_at_mut_checked(aead::NONCE_LEN)
            .ok_or_else(|| invalid("Invalid credential file"))?;
        let clear = self
            .key(false)?
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce).map_err(failure)?,
                Aad::from(&self.binding),
                body,
            )
            .map_err(failure)?;
        serde_json::from_slice(clear).map_err(|_| invalid("Invalid signing settings"))
    }

    pub(super) fn write(&self, value: &Value) -> CoreResult<()> {
        let mut iv = [0; aead::NONCE_LEN];
        SystemRandom::new().fill(&mut iv).map_err(failure)?;
        let mut bytes = value.to_string().into_bytes();
        self.key(true)?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(iv),
                Aad::from(&self.binding),
                &mut bytes,
            )
            .map_err(failure)?;
        let mut temp = NamedTempFile::new_in(self.path.parent().unwrap()).map_err(io_error)?;
        temp.write_all(&iv)
            .and_then(|_| temp.write_all(&bytes))
            .map_err(io_error)?;
        temp.persist(&self.path).map_err(|e| io_error(e.error))?;
        Ok(())
    }
}
