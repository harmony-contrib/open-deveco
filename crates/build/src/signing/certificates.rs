use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use hapsigner::{
    ApplicationVerifier, CertificateOptions, CertificateSignatureAlgorithm, CsrParameters,
    InputFormat, IssuanceParameters, IssuingKey, KeySize, KeyUsage, KeyUsages, KeystoreEntry,
    KeystoreFormat, ProfileSigner, ProfileVerifier, SigningAlgorithm, SigningCapability,
    SigningKey, certificate_request_pem, generate_certificate, generate_csr,
    generate_end_certificate, generate_key_pair, generate_root_ca, parse_distinguished_name,
    public_key_from_der, write_keystore,
};
use open_deveco_core::{
    CertificateInfo, CoreResult, KeyRequest, SignatureVerification, SigningConfig,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use x509_cert::{
    Certificate,
    der::{Decode, EncodePem, pem::LineEnding},
};

use super::{invalid, io_error};

fn crypto(_: hapsigner::SignError) -> open_deveco_core::CoreError {
    invalid("Check key alias, passwords, X.509 certificate chain and signing material")
}

pub(crate) fn certificate(bytes: &[u8]) -> CoreResult<CertificateInfo> {
    let chain = SigningKey::cert_chain_from_bytes(bytes).map_err(crypto)?;
    let der = &chain[0];
    let cert = Certificate::from_der(der)
        .map_err(|_| invalid("Invalid X.509 certificate"))?
        .tbs_certificate;
    let now = SystemTime::now();
    let validity = cert.validity;
    Ok(CertificateInfo {
        subject: cert.subject.to_string(),
        issuer: cert.issuer.to_string(),
        valid_from: validity.not_before.to_date_time().to_string(),
        valid_until: validity.not_after.to_date_time().to_string(),
        valid_now: validity.not_before.to_system_time() <= now
            && now <= validity.not_after.to_system_time(),
        sha256: Sha256::digest(der)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":"),
    })
}

pub(super) fn verify(path: &Path) -> CoreResult<SignatureVerification> {
    verify_profile(path).map(|(verification, _)| verification)
}

pub(crate) fn verify_profile(path: &Path) -> CoreResult<(SignatureVerification, Value)> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("har"))
    {
        return super::har::verify(path);
    }
    let bytes = fs::read(path).map_err(io_error)?;
    let verified = ApplicationVerifier::new(&bytes)
        .verify(InputFormat::Zip)
        .map_err(|_| invalid("Invalid HAP, HSP or APP signature or content digest"))?;
    let certificate = certificate(&verified.certificates.concat())?;
    let profile = verified
        .profile
        .ok_or_else(|| invalid("Missing provisioning profile"))?;
    let doc = checked_document(profile, &certificate)?;
    Ok((
        SignatureVerification {
            package_sha256: Sha256::digest(&bytes).into(),
            block_version: verified
                .signing_block_version
                .ok_or_else(|| invalid("Missing signing block"))?,
            algorithm: verified
                .algorithm
                .ok_or_else(|| invalid("Missing signature algorithm"))?
                .hvigor_name()
                .into(),
            certificate,
            debug: doc["type"] == "debug",
        },
        doc,
    ))
}

pub(super) fn checked_document(
    profile: Vec<u8>,
    certificate: &CertificateInfo,
) -> CoreResult<Value> {
    let (content, signed) = match ProfileVerifier::verify(&profile) {
        Ok(verified) => (verified.content, true),
        Err(_) => (profile, false),
    };
    let doc: Value = serde_json::from_slice(&content).map_err(|_| invalid("Invalid profile"))?;
    check_profile(&doc, certificate, signed)?;
    Ok(doc)
}

pub(crate) fn release_profile(
    cfg: &SigningConfig,
    bundle: &str,
) -> CoreResult<(CertificateInfo, Value)> {
    let cert = fs::read(
        cfg.certpath
            .as_ref()
            .ok_or_else(|| invalid("Missing certificate"))?,
    )
    .map_err(io_error)?;
    if SigningKey::cert_chain_from_bytes(&cert)
        .map_err(crypto)?
        .len()
        < 2
    {
        return Err(invalid(
            "Include the issuer in the distribution certificate chain",
        ));
    }
    let identity = certificate(&cert)?;
    let bytes = fs::read(
        cfg.profile
            .as_ref()
            .ok_or_else(|| invalid("Missing release profile"))?,
    )
    .map_err(io_error)?;
    let verified =
        ProfileVerifier::verify(&bytes).map_err(|_| invalid("Invalid profile signature"))?;
    let doc: Value =
        serde_json::from_slice(&verified.content).map_err(|_| invalid("Invalid profile"))?;
    if doc["type"] != "release" || bundle.is_empty() || doc["bundle-info"]["bundle-name"] != bundle
    {
        return Err(invalid(
            "A signed release profile for this product bundle is required",
        ));
    }
    check_profile(&doc, &identity, true)?;
    Ok((identity, doc))
}

fn check_profile(doc: &Value, certificate: &CertificateInfo, signed: bool) -> CoreResult<()> {
    let debug = doc["type"] == "debug";
    let field = if debug {
        "development-certificate"
    } else {
        "distribution-certificate"
    };
    let leaf = doc["bundle-info"][field]
        .as_str()
        .ok_or_else(|| invalid("Missing profile certificate"))?;
    if self::certificate(leaf.as_bytes())?.sha256 != certificate.sha256 {
        return Err(invalid(
            "Profile certificate does not match the application signer",
        ));
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| invalid("Invalid system clock"))?
        .as_secs();
    let validity = &doc["validity"];
    if !certificate.valid_now
        || validity["not-before"].as_u64().is_none_or(|t| t > now)
        || validity["not-after"].as_u64().is_none_or(|t| t < now)
    {
        return Err(invalid(
            "Certificate or profile is outside its validity period",
        ));
    }
    if !debug && (!signed || doc["type"] != "release") {
        return Err(invalid("A signed release profile is required"));
    }
    Ok(())
}

// Stage files alongside their destination with owner-only permissions. Never
// overwrite an existing key or follow a symlink in the final path component.
pub(super) fn create(path: &Path, data: &[u8]) -> CoreResult<()> {
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().ok_or_else(|| invalid("Missing directory"))?)
            .map_err(io_error)?;
    tmp.write_all(data).map_err(io_error)?;
    tmp.persist_noclobber(path).map_err(|e| io_error(e.error))?;
    Ok(())
}

pub(super) fn store(
    alias: &str,
    password: &str,
    key_password: &str,
    key: &[u8],
    chain: &[Vec<u8>],
) -> CoreResult<Vec<u8>> {
    write_keystore(
        KeystoreFormat::Pkcs12,
        password,
        &KeystoreEntry {
            alias,
            key_password,
            private_key_der: key,
            certificate_chain: chain,
        },
    )
    .map_err(crypto)
}

pub(super) fn generate(req: &KeyRequest) -> CoreResult<()> {
    if req.alias.trim().is_empty()
        || req.store.extension().is_none_or(|e| e != "p12")
        || req.csr.extension().is_none_or(|e| e != "csr")
    {
        return Err(invalid("Specify an alias, a .p12 keystore and a .csr file"));
    }
    let key_password = if req.key_password.is_empty() {
        &req.store_password
    } else {
        &req.key_password
    };
    let subject =
        parse_distinguished_name(&req.subject).map_err(|_| invalid("Invalid CSR subject"))?;
    let private = if req.existing {
        SigningKey::from_pkcs12(
            &fs::read(&req.store).map_err(io_error)?,
            &req.store_password,
            &req.alias,
            key_password,
        )
        .map_err(crypto)?
        .private_key_der
        .clone()
    } else {
        for password in [&req.store_password, key_password] {
            let classes = [
                password.chars().any(|c| c.is_ascii_lowercase()),
                password.chars().any(|c| c.is_ascii_uppercase()),
                password.chars().any(|c| c.is_ascii_digit()),
                password.chars().any(|c| c.is_ascii_punctuation()),
            ];
            if password.chars().count() < 8
                || classes.into_iter().filter(|b| *b).count() < 2
                || !(1..=100).contains(&req.years)
            {
                return Err(invalid(
                    "Use 8+ characters from at least two classes and 1–100 years",
                ));
            }
        }
        generate_key_pair(KeySize::EccP256)
            .map_err(crypto)?
            .private_key_der()
            .to_vec()
    };
    let key = IssuingKey::from_pkcs8_der(&private).map_err(crypto)?;
    let public = public_key_from_der(&key.public_key_der().map_err(crypto)?).map_err(crypto)?;
    let algorithm = CertificateSignatureAlgorithm::EcdsaSha256.corrected_for(&key.kind());
    let csr = generate_csr(&CsrParameters {
        subject: subject.clone(),
        public_key: public.clone(),
        signing_key: &key,
        signature_algorithm: algorithm,
    })
    .map_err(crypto)?;
    let pem = certificate_request_pem(&csr).map_err(crypto)?;
    if !req.existing {
        let cert = generate_certificate(
            &IssuanceParameters {
                issuer: subject.clone(),
                subject,
                subject_public_key: public,
                issuer_key: &key,
                issuer_public_key: None,
                signature_algorithm: algorithm,
                validity_days: u64::from(req.years) * 365,
            },
            &CertificateOptions {
                key_usage: KeyUsage(KeyUsages::DigitalSignature.into()),
                basic_constraints_path_len: None,
                ..Default::default()
            },
        )
        .map_err(crypto)?;
        let bytes = store(
            &req.alias,
            &req.store_password,
            key_password,
            &private,
            &[cert],
        )?;
        create(&req.store, &bytes)?;
    }
    if let Err(error) = create(&req.csr, pem.as_bytes()) {
        if !req.existing {
            fs::remove_file(&req.store).map_err(io_error)?;
        }
        return Err(error);
    }
    Ok(())
}

pub(super) fn debug(base: &Path, name: &str, bundle: &str) -> CoreResult<SigningConfig> {
    if name.trim().is_empty() || bundle.trim().is_empty() {
        return Err(invalid("Specify a signing config name and bundle name"));
    }
    let dir = tempfile::Builder::new()
        .prefix("debug-")
        .tempdir_in(base)
        .map_err(io_error)?;
    let ca = generate_key_pair(KeySize::EccP256).map_err(crypto)?;
    let issuer = IssuingKey::from_pkcs8_der(ca.private_key_der()).map_err(crypto)?;
    let subject = parse_distinguished_name("O=OpenHarmony,CN=Local Debug CA").map_err(crypto)?;
    let public = public_key_from_der(ca.public_key_der()).map_err(crypto)?;
    let params = IssuanceParameters {
        subject: subject.clone(),
        issuer: subject,
        subject_public_key: public.clone(),
        issuer_key: &issuer,
        issuer_public_key: Some(public),
        signature_algorithm: CertificateSignatureAlgorithm::EcdsaSha256,
        validity_days: 3650,
    };
    let root = generate_root_ca(&params, None).map_err(crypto)?;
    let issue = |dn, capability| -> CoreResult<SigningKey> {
        let pair = generate_key_pair(KeySize::EccP256).map_err(crypto)?;
        let cert = generate_end_certificate(
            &IssuanceParameters {
                subject: parse_distinguished_name(dn).map_err(crypto)?,
                subject_public_key: public_key_from_der(pair.public_key_der()).map_err(crypto)?,
                issuer: params.issuer.clone(),
                issuer_public_key: params.issuer_public_key.clone(),
                validity_days: 365,
                ..params
            },
            capability,
        )
        .map_err(crypto)?;
        Ok(SigningKey {
            private_key_der: pair.private_key_der().to_vec(),
            cert_chain: vec![cert, root.clone()],
        })
    };
    let app = issue(
        "O=OpenHarmony,CN=Local Debug",
        SigningCapability::Application,
    )?;
    let profile_key = issue("O=OpenHarmony,CN=Local Profile", SigningCapability::Profile)?;
    let cert = Certificate::from_der(&app.cert_chain[0])
        .map_err(|_| invalid("Invalid debug certificate"))?;
    let pem = cert
        .to_pem(LineEnding::LF)
        .map_err(|_| invalid("Cannot encode certificate"))?;
    let validity = cert.tbs_certificate.validity;
    let doc = json!({
        "version-name":"1.0.0","version-code":1,"uuid":Uuid::new_v4().to_string(),"type":"debug",
        "validity":{"not-before":validity.not_before.to_unix_duration().as_secs(),"not-after":validity.not_after.to_unix_duration().as_secs()},
        "bundle-info":{"developer-id":"OpenHarmony","development-certificate":pem,"bundle-name":bundle,"apl":"normal","app-feature":"hos_normal_app"},
        "permissions":{"restricted-permissions":[]},"acls":{"allowed-acls":[]},
        "debug-info":{"device-id-type":"udid","device-ids":["*"]},"issuer":"OpenHarmony"
    });
    let profile = ProfileSigner::new(profile_key, SigningAlgorithm::EcdsaSha256)
        .sign(doc.to_string().as_bytes())
        .map_err(crypto)?;
    ProfileVerifier::verify(&profile).map_err(crypto)?;
    let password = Uuid::new_v4().simple().to_string();
    let bytes = store(
        "debugKey",
        &password,
        &password,
        &app.private_key_der,
        &app.cert_chain,
    )?;
    create(&dir.path().join("root.cer"), &root)?;
    create(&dir.path().join("debug.cer"), &app.cert_chain.concat())?;
    create(&dir.path().join("debug.p12"), &bytes)?;
    create(&dir.path().join("debug.p7b"), &profile)?;
    let dir = dir.keep();
    Ok(SigningConfig {
        name: name.into(),
        material_type: Some("OpenHarmony".into()),
        key_alias: Some("debugKey".into()),
        store_password: Some(password.clone()),
        key_password: Some(password),
        store_file: Some(dir.join("debug.p12")),
        certpath: Some(dir.join("debug.cer")),
        profile: Some(dir.join("debug.p7b")),
        sign_alg: Some("SHA256withECDSA".into()),
    })
}
