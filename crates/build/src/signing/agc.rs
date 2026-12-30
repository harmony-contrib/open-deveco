//! Client credentials and access tokens belong to the user-selected adapter.
//! Only the public CSR leaves this process. Bind its response to the local key,
//! requested bundle and device before the host can persist a signing profile.
use super::{
    BuildRunner, CoreResult, RemoteSigner, SigningConfig, certificates, invalid, io_error, vault,
};
use crate::runner::run_signing_adapter;
use hapsigner::{
    CertificateSignatureAlgorithm, CsrParameters, IssuingKey, KeySize, ProfileVerifier, SigningKey,
    certificate_request_pem, generate_csr, generate_key_pair, parse_distinguished_name,
    public_key_from_der,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
    time::{SystemTime, UNIX_EPOCH},
};
use x509_cert::{
    Certificate,
    der::{Decode, Encode},
};

struct AgcCli {
    path: PathBuf,
    base: PathBuf,
    cancel: Arc<AtomicBool>,
}

impl BuildRunner {
    pub(crate) fn agc_signer(&self, path: PathBuf) -> CoreResult<Arc<dyn RemoteSigner>> {
        Ok(Arc::new(AgcCli {
            path,
            base: self.signing_dir()?,
            cancel: self.cancel_flag.clone(),
        }))
    }
}

fn bad_reply() -> open_deveco_core::CoreError {
    invalid("AGC returned invalid or mismatched signing material")
}

fn verified_profile(bytes: &[u8], bundle: &str, udid: &str, cert: &str) -> CoreResult<()> {
    let profile = ProfileVerifier::verify(bytes).map_err(|_| bad_reply())?;
    let doc: Value = serde_json::from_slice(&profile.content).map_err(|_| bad_reply())?;
    let info = &doc["bundle-info"];
    let leaf = info["development-certificate"]
        .as_str()
        .ok_or_else(bad_reply)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| bad_reply())?
        .as_secs();
    if doc["type"] != "debug"
        || info["bundle-name"] != bundle
        || doc["debug-info"]["device-id-type"] != "udid"
        || !doc["debug-info"]["device-ids"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|v| v == udid))
        || doc["validity"]["not-before"]
            .as_u64()
            .is_none_or(|t| t > now)
        || doc["validity"]["not-after"]
            .as_u64()
            .is_none_or(|t| t < now)
        || certificates::certificate(leaf.as_bytes())?.sha256 != cert
    {
        return Err(bad_reply());
    }
    Ok(())
}

impl RemoteSigner for AgcCli {
    fn provision(&self, _: &str, _: &str, _: &str) -> CoreResult<SigningConfig> {
        // The CLI contract has no release CSR/profile operation. In particular,
        // never repurpose a debug request or fake a device identifier here.
        Err(open_deveco_core::CoreError::NotImplemented(
            "AGC CLI release provisioning (use a release signing configuration)",
        ))
    }
    fn provision_debug(
        &self,
        team: &str,
        bundle: &str,
        name: &str,
        udid: &str,
        cancel: &AtomicBool,
    ) -> CoreResult<SigningConfig> {
        request_debug(
            &self.base,
            team,
            bundle,
            name,
            udid,
            cancel,
            |operation, request| run_signing_adapter(&self.path, operation, request, cancel),
        )
    }

    fn certificates(&self, alias: &str) -> CoreResult<Vec<Vec<u8>>> {
        let result = run_signing_adapter(
            &self.path,
            "certificates",
            json!({"alias":alias}),
            &self.cancel,
        )?;
        SigningKey::cert_chain_from_bytes(
            result["certificate"]
                .as_str()
                .ok_or_else(bad_reply)?
                .as_bytes(),
        )
        .map_err(|_| bad_reply())
    }
    fn sign(&self, alias: &str, attributes_der: &[u8], algorithm: &str) -> CoreResult<Vec<u8>> {
        let result = run_signing_adapter(
            &self.path,
            "sign",
            json!({"alias":alias,"attributes":attributes_der,"algorithm":algorithm}),
            &self.cancel,
        )?;
        serde_json::from_value(result["signature"].clone()).map_err(|_| bad_reply())
    }
    fn distribute(&self, team: &str, app: &Path) -> CoreResult<()> {
        crate::paccheck::archive(app, None)?;
        distribute(&self.path, team, app, &self.cancel)
    }
    fn list_teams(&self) -> CoreResult<Vec<open_deveco_core::SigningTeam>> {
        let result = run_signing_adapter(&self.path, "list-teams", json!({}), &self.cancel)?;
        serde_json::from_value(result["teams"].clone()).map_err(|_| bad_reply())
    }
    fn list_apps(
        &self,
        team: &str,
        bundles: &[String],
    ) -> CoreResult<Vec<open_deveco_core::SigningApp>> {
        let result = run_signing_adapter(
            &self.path,
            "list-apps",
            json!({"team": team, "bundles": bundles}),
            &self.cancel,
        )?;
        serde_json::from_value(result["apps"].clone()).map_err(|_| bad_reply())
    }
}

// Both callers preflight the selected APP. Upload Product can be cancelled
// independently from the build that created the package.
pub(crate) fn distribute(
    path: &Path,
    team: &str,
    app: &Path,
    cancel: &AtomicBool,
) -> CoreResult<()> {
    if run_signing_adapter(path, "distribute", json!({"team":team,"app":app}), cancel)?["accepted"]
        != true
    {
        return Err(invalid("AGC rejected APP"));
    }
    Ok(())
}

fn request_debug(
    base: &Path,
    team: &str,
    bundle: &str,
    name: &str,
    udid: &str,
    cancel: &AtomicBool,
    mut call: impl FnMut(&'static str, Value) -> CoreResult<Value>,
) -> CoreResult<SigningConfig> {
    if [team, bundle, name, udid]
        .iter()
        .any(|v| v.trim().is_empty() || v.len() > 256 || v.chars().any(char::is_control))
    {
        return Err(invalid(
            "Specify team, bundle, profile name and device UDID",
        ));
    }
    vault::directory(base)?;
    let pair =
        generate_key_pair(KeySize::EccP256).map_err(|_| invalid("Cannot generate local key"))?;
    let key = IssuingKey::from_pkcs8_der(pair.private_key_der())
        .map_err(|_| invalid("Cannot load local key"))?;
    let csr = generate_csr(&CsrParameters {
        subject: parse_distinguished_name("CN=Open-DevEco Debug")
            .map_err(|_| invalid("Invalid CSR subject"))?,
        public_key: public_key_from_der(pair.public_key_der())
            .map_err(|_| invalid("Invalid local public key"))?,
        signing_key: &key,
        signature_algorithm: CertificateSignatureAlgorithm::EcdsaSha256,
    })
    .and_then(|csr| certificate_request_pem(&csr))
    .map_err(|_| invalid("Cannot generate local CSR"))?;
    if call("register-device", json!({"team":team,"udid":udid}))?["registered"] != true {
        return Err(bad_reply());
    }
    let issued = call("issue-debug-certificate", json!({"team":team,"csr":csr}))?;
    let pem = issued["certificate"].as_str().ok_or_else(bad_reply)?;
    let chain = SigningKey::cert_chain_from_bytes(pem.as_bytes()).map_err(|_| bad_reply())?;
    let leaf = chain.first().ok_or_else(bad_reply)?;
    let certificate = certificates::certificate(leaf)?;
    let public = Certificate::from_der(leaf)
        .map_err(|_| bad_reply())?
        .tbs_certificate
        .subject_public_key_info;
    if !certificate.valid_now || public.to_der().map_err(|_| bad_reply())? != pair.public_key_der()
    {
        return Err(bad_reply());
    }
    let response = call(
        "issue-debug-profile",
        json!({"team":team,"bundle":bundle,"name":name,"udid":udid,"certificate":pem}),
    )?;
    let profile: Vec<u8> =
        serde_json::from_value(response["profile"].clone()).map_err(|_| bad_reply())?;
    verified_profile(&profile, bundle, udid, &certificate.sha256)?;
    let dir = tempfile::Builder::new()
        .prefix("agc-debug-")
        .tempdir_in(base)
        .map_err(io_error)?;
    let password = uuid::Uuid::new_v4().simple().to_string();
    let alias = "agcDebug";
    let store = certificates::store(alias, &password, &password, pair.private_key_der(), &chain)?;
    for (file, bytes) in [
        ("debug.p12", store.as_slice()),
        ("debug.cer", pem.as_bytes()),
        ("debug.p7b", profile.as_slice()),
        ("debug.csr", csr.as_bytes()),
    ] {
        certificates::create(&dir.path().join(file), bytes)?;
    }
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Err(invalid("AGC request cancelled"));
    }
    let dir = dir.keep();
    Ok(SigningConfig {
        name: name.into(),
        material_type: Some("HarmonyOS".into()),
        key_alias: Some(alias.into()),
        key_password: Some(password.clone()),
        store_password: Some(password),
        store_file: Some(dir.join("debug.p12")),
        certpath: Some(dir.join("debug.cer")),
        profile: Some(dir.join("debug.p7b")),
        sign_alg: Some("SHA256withECDSA".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hapsigner::{
        IssuanceParameters, ProfileSigner, SigningAlgorithm, SigningCapability,
        generate_end_certificate, generate_root_ca,
    };
    use open_deveco_core::SigningProvider;
    use std::fs;
    use x509_cert::der::{
        EncodePem,
        pem::{LineEnding, decode_vec},
    };

    #[test]
    fn csr_returns_a_device_bound_profile_and_only_public_fields_are_saved() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let base = root.join("private");
        let runner = BuildRunner {
            signing_dir: Some(base.clone()),
            ..Default::default()
        };
        fs::write(
            root.join("build-profile.json5"),
            "{app:{products:[{name:'phone',signingConfig:'managed'}]}}",
        )
        .unwrap();
        let ca = generate_key_pair(KeySize::EccP256).unwrap();
        let key = IssuingKey::from_pkcs8_der(ca.private_key_der()).unwrap();
        let dn = parse_distinguished_name("CN=Local Test CA").unwrap();
        let public = public_key_from_der(ca.public_key_der()).unwrap();
        let params = || IssuanceParameters {
            issuer: dn.clone(),
            subject: dn.clone(),
            subject_public_key: public.clone(),
            issuer_key: &key,
            issuer_public_key: Some(public.clone()),
            signature_algorithm: CertificateSignatureAlgorithm::EcdsaSha256,
            validity_days: 365,
        };
        let root_cert = generate_root_ca(&params(), None).unwrap();
        let profile = generate_key_pair(KeySize::EccP256).unwrap();
        let cert = generate_end_certificate(
            &IssuanceParameters {
                subject: parse_distinguished_name("CN=Profile").unwrap(),
                subject_public_key: public_key_from_der(profile.public_key_der()).unwrap(),
                ..params()
            },
            SigningCapability::Profile,
        )
        .unwrap();
        let signer = ProfileSigner::new(
            SigningKey {
                private_key_der: profile.private_key_der().to_vec(),
                cert_chain: vec![cert, root_cert],
            },
            SigningAlgorithm::EcdsaSha256,
        );
        let mut calls = Vec::new();
        let result=request_debug(&base,"team","org.demo","managed","synthetic-id",&AtomicBool::default(),|operation,payload|{
            calls.push(operation);
            assert!(!payload.to_string().contains("PRIVATE KEY"));
            match operation{
                "register-device"=>{assert_eq!(payload["udid"],"synthetic-id");Ok(json!({"registered":true}))},
                "issue-debug-certificate"=>{
                    let (_,der)=decode_vec(payload["csr"].as_str().unwrap().as_bytes()).unwrap();
                    let csr=x509_cert::request::CertReq::from_der(&der).unwrap();
                    let certificate=generate_end_certificate(&IssuanceParameters{subject:csr.info.subject,subject_public_key:csr.info.public_key,..params()},SigningCapability::Application).unwrap();
                    let pem=Certificate::from_der(&certificate).unwrap().to_pem(LineEnding::LF).unwrap();
                    Ok(json!({"certificate":pem}))
                }
                "issue-debug-profile"=>{
                    let doc=json!({"type":"debug","validity":{"not-before":1,"not-after":4_100_000_000_u64},"bundle-info":{"bundle-name":payload["bundle"],"development-certificate":payload["certificate"]},"debug-info":{"device-id-type":"udid","device-ids":[payload["udid"]]}});
                    let bytes=signer.sign(doc.to_string().as_bytes()).unwrap();
                    assert!(verified_profile(&bytes,"org.demo","another","").is_err());
                    Ok(json!({"profile":bytes}))
                }
                _=>unreachable!()
            }
        }).unwrap();
        assert_eq!(
            calls,
            [
                "register-device",
                "issue-debug-certificate",
                "issue-debug-profile"
            ]
        );
        let mut draft = runner.settings(root).unwrap();
        let password = result.store_password.clone().unwrap();
        draft.configs.push(result);
        let persisted = runner.save(root, &draft).unwrap();
        assert_eq!(
            persisted.configs[0].store_password.as_deref(),
            Some(password.as_str())
        );
        let text = fs::read_to_string(root.join("build-profile.json5")).unwrap();
        assert!(
            text.contains("debug.cer")
                && !text.contains(&password)
                && !text.contains("synthetic-id")
        );
    }

    #[cfg(unix)]
    #[test]
    fn external_adapter_errors_and_cancellation_never_echo_sensitive_data() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("adapter");
        fs::write(&path,"#!/bin/sh\ncat >/dev/null\necho invoked > marker\necho secret >&2\necho secret\nexit 1\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let runner = BuildRunner {
            signing_dir: Some(temp.path().join("private")),
            ..Default::default()
        }
        .with_agc_cli(path);
        let remote = runner.remote().unwrap();
        for cancel in [true, false] {
            let error = remote
                .provision_debug(
                    "team",
                    "org.demo",
                    "demo",
                    "synthetic-id",
                    &AtomicBool::new(cancel),
                )
                .unwrap_err();
            assert!(!error.to_string().contains("secret"));
            assert_eq!(temp.path().join("marker").exists(), !cancel);
        }
    }
}
