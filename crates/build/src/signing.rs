//! HarmonyOS / OpenHarmony 应用包纯 Rust 签名实现（基于 `harmony-contrib/hapsigner-rs`，零 JRE 依赖）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hapsigner::{FileSigningMaterial, HapSigner, InputFormat, SignOptions, SigningAlgorithm};
use open_deveco_core::{BuildArtifact, BuildTarget, CoreError, CoreResult, SigningConfig};
use serde_json::Value;

use crate::runner::push_stream_line;

/// 解析工程根目录 `build-profile.json5` 中的 `app.signingConfigs` 配置列表。
pub fn parse_signing_configs(workspace_root: &Path) -> CoreResult<Vec<SigningConfig>> {
    signing_configs(&read_profile(workspace_root)?, workspace_root)
}

fn read_profile(workspace_root: &Path) -> CoreResult<Value> {
    let profile_path = workspace_root.join("build-profile.json5");
    let raw = fs::read_to_string(&profile_path).map_err(|err| {
        CoreError::InvalidInput(format!("cannot read {}: {err}", profile_path.display()))
    })?;
    let val: Value = json5::from_str(&raw).map_err(|err| {
        CoreError::InvalidInput(format!("failed to parse {}: {err}", profile_path.display()))
    })?;

    Ok(val)
}

fn signing_configs(val: &Value, workspace_root: &Path) -> CoreResult<Vec<SigningConfig>> {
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
            .unwrap_or("default")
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
                .map(str::trim)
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

fn detect_profile_signed(profile_path: &Path) -> bool {
    match fs::read(profile_path) {
        Ok(bytes) => {
            let first = bytes.iter().find(|b| !b.is_ascii_whitespace()).copied();
            first != Some(b'{')
        }
        Err(_) => true,
    }
}

/// 使用内置 `hapsigner` 对 `.hap` / `.hsp` / `.app` 产物执行纯 Rust 本地签名（无需 JRE / `hap-sign-tool.jar`）。
pub(crate) fn sign_artifact(
    workspace_root: &Path,
    unsigned_path: &Path,
    target: BuildTarget,
    product: &str,
    stream_buf: &Arc<Mutex<Vec<String>>>,
    cancel_flag: &Arc<AtomicBool>,
) -> CoreResult<BuildArtifact> {
    if cancel_flag.load(Ordering::SeqCst) {
        return Err(CoreError::ProcessFailed("signing cancelled".to_owned()));
    }

    let profile = read_profile(workspace_root)?;
    let configs = signing_configs(&profile, workspace_root)?;
    let name = profile
        .pointer("/app/products")
        .and_then(Value::as_array)
        .and_then(|products| products.iter().find(|p| p["name"] == product))
        .and_then(|p| p["signingConfig"].as_str())
        .unwrap_or(product);
    let cfg = configs
        .into_iter()
        .find(|cfg| cfg.name == name)
        .ok_or_else(|| {
            CoreError::InvalidInput(format!(
                "missing signingConfig '{name}' for product '{product}'"
            ))
        })?;

    let keystore_path = cfg.store_file.ok_or_else(|| {
        CoreError::InvalidInput(format!("signingConfig '{}' is missing storeFile", cfg.name))
    })?;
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

    let profile_signed = detect_profile_signed(&profile_path);
    let out_file = signed_output_path(unsigned_path);

    push_stream_line(
        stream_buf,
        format!(
            "[sign] Signing {} via hapsigner ({}) -> {}",
            unsigned_path.display(),
            algorithm.hvigor_name(),
            out_file.display()
        ),
    );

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

    let loaded = material.load().map_err(|err| {
        CoreError::ProcessFailed(format!("hapsigner failed to load signing material: {err}"))
    })?;
    let signer = HapSigner::new(loaded, SignOptions::default());
    signer
        .sign_application_file(unsigned_path, &out_file, InputFormat::Zip)
        .map_err(|err| CoreError::ProcessFailed(format!("hapsigner signing failed: {err}")))?;

    push_stream_line(
        stream_buf,
        format!("[sign] Signed artifact ready: {}", out_file.display()),
    );

    Ok(BuildArtifact {
        target,
        output_path: out_file,
        signed: true,
    })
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

        let logs = Arc::new(Mutex::new(Vec::new()));
        let cancel = Arc::new(AtomicBool::new(false));
        let signed = sign_artifact(
            &root,
            &unsigned_hap,
            BuildTarget::Hap,
            "default",
            &logs,
            &cancel,
        )
        .expect("pure-Rust hapsigner should sign HAP cleanly");

        assert!(signed.signed);
        assert!(signed.output_path.is_file());
        let bytes = fs::read(&signed.output_path).unwrap();
        let verification = ApplicationVerifier::new(&bytes)
            .verify(InputFormat::Zip)
            .expect("signed HAP should verify");
        assert_eq!(verification.signing_block_version, Some(3));

        let _ = fs::remove_dir_all(&root);
    }
}
