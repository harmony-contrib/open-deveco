//! HarmonyOS / OpenHarmony 应用包纯 Rust 签名实现（基于 `harmony-contrib/hapsigner-rs`，零 JRE 依赖）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use hapsigner::{FileSigningMaterial, HapSigner, InputFormat, SignOptions, SigningAlgorithm};
use open_deveco_core::{
    BuildArtifact, BuildTarget, CertificateInfo, CoreError, CoreResult, KeyRequest, RemoteSigner,
    SignatureVerification, SigningConfig, SigningProvider, SigningSettings,
};
use serde_json::Value;

use crate::BuildRunner;
use crate::runner::push_stream_line;
mod agc;
pub(crate) use agc::distribute;
mod certificates;
pub(crate) use certificates::{certificate, release_profile, verify_profile};
mod config;
pub(crate) use config::{MISSING_SIGNING_CONFIG, has_dynamic_signing_script, module_target};
mod har;
mod vault;

fn invalid(reason: &str) -> CoreError {
    CoreError::InvalidInput(reason.to_owned())
}
fn io_error(e: std::io::Error) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}

impl BuildRunner {
    fn signing_dir(&self) -> CoreResult<PathBuf> {
        #[cfg(test)]
        if let Some(dir) = &self.signing_dir {
            return Ok(dir.clone());
        }
        Ok(open_deveco_core::AppPaths::discover()
            .data_dir
            .join("signing"))
    }
}

impl SigningProvider for BuildRunner {
    fn settings(&self, root: &Path) -> CoreResult<SigningSettings> {
        config::read(root, &self.signing_dir()?)
    }
    fn save(&self, root: &Path, settings: &SigningSettings) -> CoreResult<SigningSettings> {
        config::save(root, &self.signing_dir()?, settings)
    }
    fn generate_key_and_csr(&self, request: &KeyRequest) -> CoreResult<()> {
        certificates::generate(request)
    }
    fn generate_debug(&self, name: &str, bundle: &str) -> CoreResult<SigningConfig> {
        let dir = self.signing_dir()?;
        vault::directory(&dir)?;
        certificates::debug(&dir, name, bundle)
    }
    fn certificate(&self, path: &Path) -> CoreResult<CertificateInfo> {
        certificates::certificate(&fs::read(path).map_err(io_error)?)
    }
    fn verify(&self, path: &Path) -> CoreResult<SignatureVerification> {
        certificates::verify(path)
    }
    fn remote(&self) -> Option<&dyn RemoteSigner> {
        self.adapters.remote()
    }
}

/// 解析工程根目录 `build-profile.json5` 中的 `app.signingConfigs` 配置列表。
pub fn parse_signing_configs(workspace_root: &Path) -> CoreResult<Vec<SigningConfig>> {
    let profile_path = workspace_root.join("build-profile.json5");
    let raw = fs::read_to_string(&profile_path).map_err(|err| {
        CoreError::InvalidInput(format!("cannot read {}: {err}", profile_path.display()))
    })?;
    let val: Value = json5::from_str(&raw).map_err(|_| invalid("Invalid build-profile.json5"))?;
    configs(workspace_root, &val)
}

fn configs(workspace_root: &Path, val: &Value) -> CoreResult<Vec<SigningConfig>> {
    let mut out = Vec::new();
    let Some(arr) = val
        .get("app")
        .and_then(|app| app.get("signingConfigs"))
        .and_then(Value::as_array)
    else {
        return Ok(out);
    };

    for item in arr {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| invalid("Missing signing config name"))?
            .to_owned();
        let material_type = item
            .get("type")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let material = item.get("material");

        let resolve_rel = |key: &str| -> Option<PathBuf> {
            let raw_path = material?.get(key)?.as_str()?.trim();
            if raw_path.is_empty() {
                return None;
            }
            let p = PathBuf::from(raw_path);
            Some(if p.is_absolute() {
                p
            } else {
                workspace_root.join(p)
            })
        };
        let get_str = |key: &str| -> Option<String> {
            material?
                .get(key)?
                .as_str()
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        };

        out.push(SigningConfig {
            name,
            material_type,
            store_file: resolve_rel("storeFile"),
            store_password: get_str("storePassword"),
            key_alias: get_str("keyAlias"),
            key_password: get_str("keyPassword"),
            sign_alg: get_str("signAlg"),
            profile: resolve_rel("profile"),
            certpath: resolve_rel("certpath"),
        });
    }

    Ok(out)
}

pub(crate) fn signed_output_path(unsigned_path: &Path) -> PathBuf {
    let file_name = unsigned_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("output.hap");
    let signed_name = if file_name.contains("-unsigned.") {
        file_name.replace("-unsigned.", "-signed.")
    } else if let Some(stem) = unsigned_path.file_stem().and_then(|s| s.to_str()) {
        let ext = unsigned_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("hap");
        format!("{stem}-signed.{ext}")
    } else {
        format!("{file_name}-signed")
    };
    unsigned_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(signed_name)
}

fn detect_profile_signed(profile_path: &Path) -> CoreResult<bool> {
    let bytes = fs::read(profile_path).map_err(io_error)?;
    Ok(bytes.iter().find(|b| !b.is_ascii_whitespace()).copied() != Some(b'{'))
}

struct AgcSigner {
    remote: Arc<dyn RemoteSigner>,
    alias: String,
}

impl hapsigner::ExternalSigner for AgcSigner {
    fn certificates(&self) -> Result<Vec<Vec<u8>>, hapsigner::SignError> {
        self.remote
            .certificates(&self.alias)
            .map_err(|_| hapsigner::SignError::Config("AGC certificate unavailable".into()))
    }
    fn sign(
        &self,
        der: &[u8],
        algorithm: SigningAlgorithm,
    ) -> Result<Vec<u8>, hapsigner::SignError> {
        self.remote
            .sign(&self.alias, der, algorithm.hvigor_name())
            .map_err(|_| hapsigner::SignError::Config("AGC signing failed".into()))
    }
}

impl BuildRunner {
    pub(crate) fn product_config(&self, root: &Path, product: &str) -> CoreResult<SigningConfig> {
        config::selected(&self.settings(root)?, product)
    }

    pub(crate) fn sign_artifact(
        &self,
        cfg: SigningConfig,
        unsigned_path: &Path,
        target: BuildTarget,
    ) -> CoreResult<BuildArtifact> {
        if self.cancel_flag.load(Ordering::SeqCst) {
            return Err(CoreError::ProcessFailed("signing cancelled".into()));
        }

        if target == BuildTarget::Har {
            return har::sign(self, cfg, unsigned_path);
        }
        let profile_path = cfg.profile.ok_or_else(|| {
            CoreError::InvalidInput(format!("signingConfig '{}' is missing profile", cfg.name))
        })?;
        let certificate_path = cfg.certpath.ok_or_else(|| {
            CoreError::InvalidInput(format!("signingConfig '{}' is missing certpath", cfg.name))
        })?;
        let key_alias = cfg.key_alias.ok_or_else(|| {
            CoreError::InvalidInput(format!("signingConfig '{}' is missing keyAlias", cfg.name))
        })?;

        let store_password = cfg.store_password.unwrap_or_default();
        let key_password = cfg.key_password.unwrap_or_else(|| store_password.clone());
        let alg_name = cfg.sign_alg.as_deref().unwrap_or("SHA256withECDSA");
        let algorithm: SigningAlgorithm = alg_name.parse().map_err(|err| {
            CoreError::InvalidInput(format!("unsupported signing algorithm '{alg_name}': {err}"))
        })?;

        let profile_signed = detect_profile_signed(&profile_path)?;
        let out_file = signed_output_path(unsigned_path);

        push_stream_line(
            &self.stream_output,
            format!(
                "[sign] Signing {} via hapsigner ({}) -> {}",
                unsigned_path.display(),
                algorithm.hvigor_name(),
                out_file.display()
            ),
        );

        let expected = self.certificate(&certificate_path)?;
        if !expected.valid_now {
            return Err(invalid("Signing certificate is not currently valid"));
        }
        let loaded = if let Some(alias) = key_alias.strip_prefix("agc:") {
            let remote = self.adapters.snapshot().signer.ok_or_else(|| {
                invalid("Install an AGC RemoteSigner in the desktop host or select local signing")
            })?;
            hapsigner::SigningMaterial::from_external(
                Arc::new(AgcSigner {
                    remote,
                    alias: alias.into(),
                }),
                fs::read(profile_path).map_err(io_error)?,
                true,
                algorithm,
            )
        } else {
            let keystore_path = cfg.store_file.ok_or_else(|| invalid("Missing storeFile"))?;
            let material = FileSigningMaterial {
                keystore_path,
                profile_path,
                certificate_path,
                key_alias: key_alias.into_boxed_str(),
                store_password: store_password.into_boxed_str(),
                key_password: key_password.into_boxed_str(),
                profile_signed,
                algorithm,
            };

            material.load()
        }
        .map_err(|_| {
            invalid("Cannot load signing material. Check certificate, profile, alias and passwords")
        })?;
        let signer = HapSigner::new(loaded, SignOptions::default());
        // HapSigner atomically replaces its destination. Release the open file
        // handle first so Windows can replace it, retaining cleanup on failure.
        let tmp = tempfile::NamedTempFile::new_in(
            out_file
                .parent()
                .ok_or_else(|| invalid("Missing output path"))?,
        )
        .map_err(io_error)?
        .into_temp_path();
        signer
            .sign_application_file(unsigned_path, &tmp, InputFormat::Zip)
            .map_err(|_| invalid("Application signing failed"))?;
        if self.verify(&tmp)?.certificate.sha256 != expected.sha256 {
            return Err(invalid("Unexpected application signer"));
        }
        if self.cancel_flag.load(Ordering::SeqCst) {
            return Err(CoreError::ProcessFailed("signing cancelled".into()));
        }
        tmp.persist(&out_file).map_err(|e| io_error(e.error))?;

        push_stream_line(
            &self.stream_output,
            format!("[sign] Signed artifact ready: {}", out_file.display()),
        );

        Ok(BuildArtifact {
            target,
            output_path: out_file,
            signed: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use hapsigner::cert_tools::{
        CA_VALIDITY_DAYS, END_CERTIFICATE_VALIDITY_DAYS, IssuanceParameters,
        generate_end_certificate, generate_root_ca, public_key_from_der,
    };
    use hapsigner::{
        ApplicationVerifier, CertificateSignatureAlgorithm, IssuingKey, KeySize, KeystoreEntry,
        KeystoreFormat, SigningCapability, generate_key_pair, parse_distinguished_name,
        write_keystore,
    };

    use super::*;

    fn crc32_ieee(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn encode_pem_cert(der: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut b64 = String::with_capacity(der.len().div_ceil(3) * 4);
        for chunk in der.chunks(3) {
            let b0 = chunk[0];
            let b1 = *chunk.get(1).unwrap_or(&0);
            let b2 = *chunk.get(2).unwrap_or(&0);
            b64.push(TABLE[(b0 >> 2) as usize] as char);
            b64.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
            b64.push(if chunk.len() > 1 {
                TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char
            } else {
                '='
            });
            b64.push(if chunk.len() > 2 {
                TABLE[(b2 & 0x3F) as usize] as char
            } else {
                '='
            });
        }
        let mut pem = String::from("-----BEGIN CERTIFICATE-----\n");
        for line in b64.as_bytes().chunks(64) {
            pem.push_str(std::str::from_utf8(line).unwrap());
            pem.push('\n');
        }
        pem.push_str("-----END CERTIFICATE-----\n");
        pem
    }

    fn tiny_stored_hap() -> Vec<u8> {
        let content = br#"{"module":{"name":"entry"}}"#;
        let name = b"module.json";
        let crc = crc32_ieee(content);

        let mut archive = Vec::new();
        let mut cd = Vec::new();

        archive.extend_from_slice(b"PK\x03\x04");
        archive.extend_from_slice(&20u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&crc.to_le_bytes());
        archive.extend_from_slice(&(content.len() as u32).to_le_bytes());
        archive.extend_from_slice(&(content.len() as u32).to_le_bytes());
        archive.extend_from_slice(&(name.len() as u16).to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(name);
        archive.extend_from_slice(content);

        cd.extend_from_slice(b"PK\x01\x02");
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&(content.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(content.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(name);

        let cd_offset = archive.len() as u32;
        archive.extend_from_slice(&cd);
        let cd_size = cd.len() as u32;

        archive.extend_from_slice(b"PK\x05\x06");
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&1u16.to_le_bytes());
        archive.extend_from_slice(&1u16.to_le_bytes());
        archive.extend_from_slice(&cd_size.to_le_bytes());
        archive.extend_from_slice(&cd_offset.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive
    }

    #[test]
    fn signs_hap_archive_in_pure_rust_via_hapsigner() {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("open_deveco_hapsign_{uniq}"));
        let sign_dir = root.join("sign");
        fs::create_dir_all(&sign_dir).unwrap();

        let ca_pair = generate_key_pair(KeySize::EccP256).unwrap();
        let ca_subj = parse_distinguished_name("C=CN,O=OpenHarmony,CN=Test Root CA").unwrap();
        let ca_issuing = IssuingKey::from_pkcs8_der(ca_pair.private_key_der()).unwrap();
        let ca_spki = public_key_from_der(ca_pair.public_key_der()).unwrap();
        let ca_der = generate_root_ca(
            &IssuanceParameters {
                subject: ca_subj.clone(),
                issuer: ca_subj.clone(),
                subject_public_key: ca_spki.clone(),
                issuer_key: &ca_issuing,
                issuer_public_key: Some(ca_spki),
                signature_algorithm: CertificateSignatureAlgorithm::EcdsaSha256,
                validity_days: CA_VALIDITY_DAYS,
            },
            None,
        )
        .unwrap();

        let app_pair = generate_key_pair(KeySize::EccP256).unwrap();
        let app_subj = parse_distinguished_name("C=CN,O=OpenHarmony,CN=App Debug").unwrap();
        let app_der = generate_end_certificate(
            &IssuanceParameters {
                subject: app_subj,
                issuer: ca_subj,
                subject_public_key: public_key_from_der(app_pair.public_key_der()).unwrap(),
                issuer_key: &ca_issuing,
                issuer_public_key: Some(public_key_from_der(ca_pair.public_key_der()).unwrap()),
                signature_algorithm: CertificateSignatureAlgorithm::EcdsaSha256,
                validity_days: END_CERTIFICATE_VALIDITY_DAYS,
            },
            SigningCapability::Application,
        )
        .unwrap();

        let app_cert_pem = encode_pem_cert(&app_der);
        let chain = [app_der, ca_der];
        let p12_bytes = write_keystore(
            KeystoreFormat::Pkcs12,
            "123456",
            &KeystoreEntry {
                alias: "debugKey",
                key_password: "123456",
                private_key_der: app_pair.private_key_der(),
                certificate_chain: &chain,
            },
        )
        .unwrap();
        fs::write(sign_dir.join("app.p12"), p12_bytes).unwrap();
        fs::write(sign_dir.join("app.cer"), chain.concat()).unwrap();

        let unsigned_profile = serde_json::to_vec(&serde_json::json!({
            "version-name": "1.0.0",
            "version-code": 1,
            "uuid": "00000000-0000-0000-0000-000000000001",
            "validity": { "not-before": 1_600_000_000u64, "not-after": 4_100_000_000u64 },
            "type": "debug",
            "bundle-info": {
                "developer-id": "OpenHarmony",
                "development-certificate": app_cert_pem,
                "bundle-name": "com.example.hapsign",
                "apl": "normal",
                "app-feature": "hos_normal_app"
            }
        }))
        .unwrap();
        fs::write(sign_dir.join("app.json"), unsigned_profile).unwrap();

        fs::write(
            root.join("build-profile.json5"),
            r#"{
              "app": {
                "products": [{"name":"default","signingConfig":"default"}],
                "signingConfigs": [
                  {
                    "name": "default",
                    "material": {
                      "storeFile": "sign/app.p12",
                      "storePassword": "123456",
                      "keyAlias": "debugKey",
                      "keyPassword": "123456",
                      "signAlg": "SHA256withECDSA",
                      "profile": "sign/app.json",
                      "certpath": "sign/app.cer"
                    }
                  }
                ]
              }
            }"#,
        )
        .unwrap();

        let unsigned_hap = root.join("entry-default-unsigned.hap");
        fs::write(&unsigned_hap, tiny_stored_hap()).unwrap();

        let runner = BuildRunner::new();
        let signed = runner
            .sign_artifact(
                runner.product_config(&root, "default").unwrap(),
                &unsigned_hap,
                BuildTarget::Hap,
            )
            .expect("pure-Rust hapsigner should sign HAP cleanly");

        assert!(signed.signed);
        assert!(signed.output_path.is_file());
        let bytes = fs::read(&signed.output_path).unwrap();
        let verification = ApplicationVerifier::new(&bytes)
            .verify(InputFormat::Zip)
            .expect("signed HAP should verify");
        assert_eq!(verification.signing_block_version, Some(3));
        let report = crate::analyzer::analyze(&signed.output_path).unwrap();
        assert!(
            matches!(&report.signatures[0].1,open_deveco_core::PackageSignature::Verified{version:3,certificates,..} if !certificates.is_empty())
        );
        let open_deveco_core::PackageSignature::Verified { profile, .. } = &report.signatures[0].1
        else {
            panic!("signed package should expose its profile");
        };
        let profile = profile.as_ref().expect("embedded profile should parse");
        assert_eq!(profile.bundle_name, "com.example.hapsign");
        assert_eq!(profile.profile_type, "debug");
        assert_eq!(profile.version_name, "1.0.0");
        assert!(profile.certificate.is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_suite_round_trip_preserves_product_bindings_and_private_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let runner = BuildRunner {
            signing_dir: Some(root.join("private")),
            ..Default::default()
        };
        let path = root.join("build-profile.json5");
        fs::write(
            &path,
            r#"{
          // retain { quotes ' and commas,
          app: {products: [
            {name:'dev', bundleName:'org.example.dev', /* keep */},
            {name:'prod', bundleName:'org.example.prod',signingConfig:'release'},
          ], signingConfigs: [
            {name:'release',material:{keyAlias:'untouched',unknown:"/*x*/"}},
          ]}, modules:[{name:'entry'}],
        }"#,
        )
        .unwrap();
        let mut settings = runner.settings(root).unwrap();
        let debug = runner.generate_debug("test", "org.example.dev").unwrap();
        let password = debug.store_password.clone().unwrap();
        let fingerprint = runner
            .certificate(debug.certpath.as_deref().unwrap())
            .unwrap()
            .sha256;
        assert!(!format!("{debug:?}").contains(&password));
        settings.configs.push(debug);
        settings.products[0].config = Some("test".into());
        settings.products[0].sign_on_build = true;
        let mut saved = runner.save(root, &settings).unwrap();
        assert!(runner.save(root, &settings).is_err());
        let raw = fs::read_to_string(&path).unwrap();
        for keep in [
            "// retain { quotes ' and commas,",
            "/* keep */",
            "unknown:\"/*x*/\"",
            "modules:[{name:'entry'}]",
        ] {
            assert!(raw.contains(keep))
        }
        assert!(!raw.contains(&password));
        assert!(runner.settings(root).unwrap().products[0].sign_on_build);
        assert!(runner.product_config(root, "missing").is_err());
        assert_eq!(runner.product_config(root, "prod").unwrap().name, "release");
        for (target, ext) in [
            (BuildTarget::Hap, "hap"),
            (BuildTarget::Hsp, "hsp"),
            (BuildTarget::App, "app"),
        ] {
            let archive = root.join(format!("dev-unsigned.{ext}"));
            fs::write(&archive, tiny_stored_hap()).unwrap();
            let signed = runner
                .sign_artifact(
                    runner.product_config(root, "dev").unwrap(),
                    &archive,
                    target,
                )
                .unwrap();
            let report = runner.verify(&signed.output_path).unwrap();
            assert_eq!(report.certificate.sha256, fingerprint);
            assert!(report.debug && report.certificate.valid_now);
            assert_eq!(report.block_version, 3);
            let mut bytes = fs::read(&signed.output_path).unwrap();
            bytes[34] ^= 1;
            fs::write(&signed.output_path, bytes).unwrap();
            assert!(runner.verify(&signed.output_path).is_err());
        }
        saved.configs.pop();
        saved.products[0].config = None;
        saved.products[0].sign_on_build = false;
        runner.save(root, &saved).unwrap();
        assert!(runner.product_config(root, "dev").is_err());
        assert_eq!(runner.settings(root).unwrap().configs.len(), 1);
    }

    #[test]
    fn creates_key_and_reuses_it_for_csr_without_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let runner = BuildRunner::new();
        let mut request = KeyRequest {
            store: dir.path().join("app.p12"),
            alias: "entry".into(),
            store_password: "abcd5678".into(),
            subject: "C=CN,CN=Entry".into(),
            years: 25,
            csr: dir.path().join("app.csr"),
            ..Default::default()
        };
        runner.generate_key_and_csr(&request).unwrap();
        let bytes = fs::read(&request.store).unwrap();
        use x509_cert::der::{Decode, pem::decode_vec};
        let (_, der) = decode_vec(&fs::read(&request.csr).unwrap()).unwrap();
        let csr = x509_cert::request::CertReq::from_der(&der).unwrap();
        let key =
            hapsigner::SigningKey::from_pkcs12(&bytes, "abcd5678", "entry", "abcd5678").unwrap();
        let issuer = IssuingKey::from_pkcs8_der(&key.private_key_der).unwrap();
        assert_eq!(
            csr.info.public_key,
            public_key_from_der(&issuer.public_key_der().unwrap()).unwrap()
        );
        assert!(runner.generate_key_and_csr(&request).is_err());
        request.existing = true;
        request.csr = dir.path().join("new.csr");
        runner.generate_key_and_csr(&request).unwrap();
        assert_eq!(fs::read(&request.store).unwrap(), bytes);
    }

    #[cfg(unix)]
    #[test]
    fn reload_uses_a_fresh_hap_and_the_same_product_identity_for_the_patch() {
        use open_deveco_core::{BuildRequest, BuildService};
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let runner = BuildRunner {
            signing_dir: Some(root.join("private")),
            ..Default::default()
        };
        fs::write(root.join("build-profile.json5"), r#"{app:{products:[{name:'demo',signingConfig:'debug'}]},modules:[{name:'entry',srcPath:'entries/app'}]}"#).unwrap();
        let mut settings = runner.settings(&root).unwrap();
        settings
            .configs
            .push(runner.generate_debug("debug", "org.test.demo").unwrap());
        runner.save(&root, &settings).unwrap();
        fs::write(root.join("base.hap"), tiny_stored_hap()).unwrap();
        let wrapper = root.join("arkdown");
        fs::write(&wrapper,r#"#!/bin/sh
set -eu
dir=entries/app/build/demo
out="$dir/outputs/mobile"
mkdir -p "$out"
case "$*" in
  *"--action hot-reload-compile")
    case "$*" in *"--no-cache"*) exit 1 ;; esac
    echo compile >> compiles
    echo symbol > "$dir/intermediates/loader_out/mobile/ets/symbolMap.map"
    echo "[arkdown] watching for changes"
    ;;
  *"--action package-quickfix")
    grep -q 'Index.ets' "$dir/intermediates/patch/mobile/changedFileList.json"
    cp patch.hqf "$out/entry-unsigned.hqf"
    ;;
  *)
    case "$*" in *"--no-cache"*) exit 1 ;; esac
    if [ ! -f "$out/entry-unsigned.hap" ]; then
      cp base.hap "$out/entry-unsigned.hap"
    else
      echo "[arkdown] package cache hit"
    fi
    echo "[arkdown] hap packaging completed module=entry"
    echo "error: Sign failed: signing configuration error: encrypted signing password is shorter than 32 hexadecimal characters"
    exit 1
    ;;
esac
"#).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
        let module = root.join("entries/app");
        let pages = module.join("src/main/ets/pages");
        fs::create_dir_all(&pages).unwrap();
        let req = BuildRequest {
            workspace_root: root.clone(),
            module_name: "entry".into(),
            module_root: Some(module.clone()),
            product_name: "demo".into(),
            target_name: "mobile".into(),
            target: Some(BuildTarget::Hap),
            toolchain: open_deveco_core::ToolchainSettings {
                arkdown_path: Some(wrapper.display().to_string()),
                ..Default::default()
            },
            sign: true,
            ..Default::default()
        };
        let report = runner.run_reloadable(&req).unwrap();
        assert!(report.success && report.reload_ready);
        assert!(!report.logs.iter().any(|line| line.contains("password")));
        let hap = report.artifact.unwrap().output_path;
        let mut zip = zip::ZipWriter::new(fs::File::create(root.join("patch.hqf")).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in [
            (
                "patch.json",
                r#"{"app":{"patchVersionCode":3000000,"bundleName":"org.test.demo"},"module":{"name":"entry","type":"patch"}}"#,
            ),
            ("ets/modules.abc", "abc"),
            ("ets/sourceMaps.map", "{}"),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(data.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        fs::write(pages.join("Index.ets"), "let count=1").unwrap();
        let patch = runner.build_patch(&req, &hap).unwrap();
        assert_eq!(patch.source_map.as_deref(), Some(b"{}".as_slice()));
        assert_eq!(
            runner.verify(&hap).unwrap().certificate,
            runner.verify(&patch.package).unwrap().certificate
        );
        assert!(!module.join("build/config/buildConfig.json").exists());
        runner.patch_applied(&req, &patch).unwrap();
        assert!(runner.build_update(&req, &hap).unwrap().is_none());
        assert_eq!(
            fs::read_to_string(root.join("compiles")).unwrap(),
            "compile\n"
        );
        // A regular cached build must never silently sign the earlier HAP.
        assert!(!runner.run_build(&req).unwrap().success);
    }

    #[cfg(unix)]
    #[test]
    fn builds_use_distinct_product_signers_and_redact_both_streams() {
        use open_deveco_core::{BuildRequest, BuildService};
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let runner = BuildRunner {
            signing_dir: Some(root.join("private")),
            ..Default::default()
        };
        fs::write(root.join("build-profile.json5"),r#"{app:{
          products:[{name:'one',signingConfig:'debug'}, {name:'two',signingConfig:'release'}],
          signingConfigs:[{name:'legacy',material:{storePassword:'testStore123',keyPassword:'testKey987'}}]
        },modules:[{name:'entry',targets:[{name:'custom',applyToProducts:['two']}]}]}"#).unwrap();
        let mut settings = runner.settings(root).unwrap();
        for name in ["debug", "release"] {
            settings
                .configs
                .push(runner.generate_debug(name, "org.test.example").unwrap());
        }
        runner.save(root, &settings).unwrap();
        let wrapper = root.join("arkdown");
        fs::write(
            &wrapper,
            r#"#!/bin/sh
case "$*" in
  *"--product one --build-target-name default"*"--module entry"*) output=one/outputs/default ;;
  *"--product two --build-target-name custom"*"--module entry"*) output=two/outputs/custom ;;
  *) exit 1 ;;
esac
echo "Build outputs (1):"
echo "  entry/build/$output/entry-unsigned.hap"
echo 'legacy testStore123'
echo 'testKey987' >&2
echo 'storePassword=otherSecret'
echo 'KEYPASSWORD = differentSecret' >&2
"#,
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
        let mut fingerprints = std::collections::HashSet::new();
        for (product, index) in [("one", 1), ("two", 2)] {
            let dir =
                root.join("entry/build")
                    .join(product)
                    .join("outputs")
                    .join(if product == "one" {
                        "default"
                    } else {
                        "custom"
                    });
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("entry-unsigned.hap"), tiny_stored_hap()).unwrap();
            fs::write(dir.join("entry-signed.hap"), b"stale").unwrap();
            let request = BuildRequest {
                workspace_root: root.to_owned(),
                product_name: product.into(),
                toolchain: open_deveco_core::ToolchainSettings {
                    arkdown_path: Some(wrapper.display().to_string()),
                    ..Default::default()
                },
                sign: true,
                ..Default::default()
            };
            let report = runner.run_build(&request).unwrap();
            let artifact = report.artifact.unwrap();
            assert!(report.success && artifact.signed && artifact.output_path.starts_with(&dir));
            let info = runner.verify(&artifact.output_path).unwrap();
            let cfg = &settings.configs[index];
            assert_eq!(
                runner.certificate(cfg.certpath.as_ref().unwrap()).unwrap(),
                info.certificate
            );
            fingerprints.insert(info.certificate.sha256);
            let logs = format!(
                "{:?}{:?}{:?}",
                report.logs,
                report.diagnostics,
                runner.drain_output()
            );
            for secret in [
                "testStore123",
                "testKey987",
                "otherSecret",
                "differentSecret",
                cfg.store_password.as_deref().unwrap(),
            ] {
                assert!(!logs.contains(secret));
            }
            fs::remove_file(cfg.store_file.as_ref().unwrap()).unwrap();
            assert!(runner.run_build(&request).is_err());
        }
        assert_eq!(fingerprints.len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn hvigor_local_signing_recovers_only_the_selected_fresh_vault_package() {
        use open_deveco_core::{BuildBackend, BuildRequest, BuildService};
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let runner = BuildRunner {
            signing_dir: Some(root.join("private")),
            ..Default::default()
        };
        fs::write(root.join("build-profile.json5"),r#"{app:{products:[{name:'demo',signingConfig:'debug'}]},modules:[{name:'entry',srcPath:'entries/app'}]}"#).unwrap();
        let mut settings = runner.settings(&root).unwrap();
        settings
            .configs
            .push(runner.generate_debug("debug", "org.test.demo").unwrap());
        runner.save(&root, &settings).unwrap();
        fs::write(root.join("base.hap"), tiny_stored_hap()).unwrap();
        let wrapper = root.join("hvigorw");
        fs::write(&wrapper,r#"#!/bin/sh
set -eu
case "$*" in *"--no-incremental"*) ;; *) exit 2 ;; esac
out=entries/app/build/demo/outputs/mobile
mkdir -p "$out"
if ! test -f stale; then cp base.hap "$out/entry-mobile-unsigned.hap"; fi
echo '> hvigor Finished :entry:mobile@PackageHap... after 301 ms'
if test -f extra; then echo '> hvigor ERROR: Failed :entry:customPlugin...'; fi
echo '> hvigor ERROR: Failed :entry:mobile@SignHap...'
if test -f wrong; then echo '> hvigor ERROR: 00303107 Configuration Error'; else echo '> hvigor ERROR: 00303116 Configuration Error'; fi
if ! test -f unrelated; then echo 'Error Message: The length of the storePassword or keyPassword field in the signature configuration is less than 32. At file: build-profile.json5'; fi
echo 'storePassword=private-value'
echo '> hvigor ERROR: BUILD FAILED in 5 seconds'
if test -f abort; then exit 1; fi
exit 255
"#).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
        let mut req = BuildRequest {
            workspace_root: root.clone(),
            module_name: "entry".into(),
            module_root: Some(root.join("entries/app")),
            product_name: "demo".into(),
            target_name: "mobile".into(),
            sign: true,
            ..Default::default()
        };
        req.toolchain.build_backend = BuildBackend::Hvigor;
        let report = runner.run_build(&req).unwrap();
        let output = report.artifact.unwrap();
        assert!(
            report.success
                && output.signed
                && output
                    .output_path
                    .ends_with("demo/outputs/mobile/entry-mobile-signed.hap")
        );
        assert!(
            !format!("{:?} {:?}", report.logs, runner.drain_output()).contains("private-value")
        );
        for flag in ["extra", "wrong", "stale", "unrelated", "abort"] {
            fs::write(root.join(flag), "").unwrap();
            assert!(!runner.run_build(&req).is_ok_and(|r| r.success), "{flag}");
            fs::remove_file(root.join(flag)).unwrap();
        }
        req.sign = false;
        assert!(!runner.run_build(&req).unwrap().success);
    }

    #[test]
    fn external_signer_uses_authenticated_attributes_and_no_local_store() {
        use ring::{
            rand::SystemRandom,
            signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair},
        };
        struct Adapter {
            key: EcdsaKeyPair,
            chain: Vec<Vec<u8>>,
        }
        impl RemoteSigner for Adapter {
            fn certificates(&self, alias: &str) -> CoreResult<Vec<Vec<u8>>> {
                assert_eq!(alias, "remote");
                Ok(self.chain.clone())
            }
            fn sign(&self, alias: &str, attributes: &[u8], algorithm: &str) -> CoreResult<Vec<u8>> {
                assert_eq!(alias, "remote");
                assert_eq!(algorithm, "SHA256withECDSA");
                Ok(self
                    .key
                    .sign(&SystemRandom::new(), attributes)
                    .unwrap()
                    .as_ref()
                    .to_vec())
            }
            fn provision(&self, _: &str, _: &str, _: &str) -> CoreResult<SigningConfig> {
                unreachable!()
            }
            fn distribute(&self, _: &str, _: &Path) -> CoreResult<()> {
                unreachable!()
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let runner = BuildRunner {
            signing_dir: Some(temp.path().join("private")),
            ..Default::default()
        };
        let mut cfg = runner.generate_debug("cloud", "org.test.example").unwrap();
        let password = cfg.store_password.take().unwrap();
        cfg.key_password = None;
        let key = hapsigner::SigningKey::from_pkcs12(
            &fs::read(cfg.store_file.take().unwrap()).unwrap(),
            &password,
            "debugKey",
            &password,
        )
        .unwrap();
        let adapter = Adapter {
            key: EcdsaKeyPair::from_pkcs8(
                &ECDSA_P256_SHA256_ASN1_SIGNING,
                &key.private_key_der,
                &SystemRandom::new(),
            )
            .unwrap(),
            chain: key.cert_chain.clone(),
        };
        cfg.key_alias = Some("agc:remote".into());
        let input = temp.path().join("demo-unsigned.hap");
        fs::write(&input, tiny_stored_hap()).unwrap();
        assert!(
            runner
                .sign_artifact(cfg.clone(), &input, BuildTarget::Hap)
                .unwrap_err()
                .to_string()
                .contains("AGC")
        );
        let runner = runner.with_remote_signer(Arc::new(adapter));
        let artifact = runner.sign_artifact(cfg, &input, BuildTarget::Hap).unwrap();
        assert!(runner.verify(&artifact.output_path).unwrap().debug);
    }
}
