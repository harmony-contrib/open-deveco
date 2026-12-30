//! Standalone executable implementing Open-DevEco's external AGC adapter protocol
//! over the official AppGallery Connect Connect API (OAuth2 `client_credentials`).

mod client;
mod credentials;

use client::AgcClient;
use credentials::{
    CredentialStore, SystemKeyring, mask_client_id, prompt_credentials, resolve_credentials,
};
use serde_json::{Value, json};
use std::io::{self, Read};

const MAX_STDIN_BYTES: u64 = 256 * 1024;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = dispatch(&args, &SystemKeyring);
    if let Err(msg) = result {
        eprintln!("{msg}");
        std::process::exit(1);
    }
}

fn dispatch(args: &[String], store: &dyn CredentialStore) -> Result<(), String> {
    let op = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| {
            "Usage: open-deveco-agc-adapter <login|logout|status|register-device|issue-debug-certificate|issue-debug-profile|cloud-account|cloud-sign-out>"
                .to_owned()
        })?;
    if args.len() > 1 {
        return Err("Unexpected extra arguments".to_owned());
    }
    match op {
        "login" => {
            let stdin = io::stdin();
            let stdout = io::stdout();
            let mut reader = stdin.lock();
            let mut writer = stdout.lock();
            let creds = prompt_credentials(&mut reader, &mut writer)?;
            let client = AgcClient::production(creds.clone());
            client.ensure_token()?;
            store.save(&creds)?;
            println!(
                "{}",
                json!({
                    "configured": true,
                    "account": mask_client_id(&creds.client_id),
                    "deviceType": creds.device_type,
                })
            );
            Ok(())
        }
        "logout" => {
            store.clear()?;
            println!("{}", json!({"configured": false}));
            Ok(())
        }
        "status" => {
            let resolved = resolve_credentials(store)?;
            let output = match resolved {
                Some((creds, source)) => json!({
                    "configured": true,
                    "source": source.as_str(),
                    "account": mask_client_id(&creds.client_id),
                    "deviceType": creds.device_type,
                }),
                None => json!({
                    "configured": false,
                    "source": "none",
                }),
            };
            println!("{output}");
            Ok(())
        }
        "cloud-account" => {
            let resolved = resolve_credentials(store)?;
            let result = resolved
                .map(|(creds, _)| json!({"label": format!("AGC {}", mask_client_id(&creds.client_id))}))
                .unwrap_or(Value::Null);
            println!("{}", json!({"ok": true, "result": result}));
            Ok(())
        }
        "cloud-sign-out" => {
            store.clear()?;
            println!("{}", json!({"ok": true}));
            Ok(())
        }
        "register-device" => {
            let req = read_stdin_json()?;
            let udid = required_str(&req, "udid")?;
            let client = production_client(store)?;
            client.register_device(udid)?;
            println!("{}", json!({"registered": true}));
            Ok(())
        }
        "issue-debug-certificate" => {
            let req = read_stdin_json()?;
            let csr = required_str(&req, "csr")?;
            let client = production_client(store)?;
            let certificate = client.issue_debug_certificate(csr)?;
            println!("{}", json!({"certificate": certificate}));
            Ok(())
        }
        "issue-debug-profile" => {
            let req = read_stdin_json()?;
            let bundle = required_str(&req, "bundle")?;
            let name = required_str(&req, "name")?;
            let udid = required_str(&req, "udid")?;
            let cert = required_str(&req, "certificate")?;
            let client = production_client(store)?;
            let profile = client.issue_debug_profile(bundle, name, udid, cert)?;
            println!("{}", json!({"profile": profile}));
            Ok(())
        }
        _ => Err(format!("Unsupported operation: {op}")),
    }
}

fn production_client(store: &dyn CredentialStore) -> Result<AgcClient, String> {
    let (creds, _) = resolve_credentials(store)?.ok_or_else(|| {
        "AGC credentials not configured; run `open-deveco-agc-adapter login`".to_owned()
    })?;
    Ok(AgcClient::production(creds))
}

fn read_stdin_json() -> Result<Value, String> {
    let mut buf = Vec::new();
    io::stdin()
        .take(MAX_STDIN_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|_| "Cannot read adapter request".to_owned())?;
    if buf.len() as u64 > MAX_STDIN_BYTES {
        return Err("Adapter request exceeds size limit".to_owned());
    }
    serde_json::from_slice(&buf).map_err(|_| "Invalid adapter request JSON".to_owned())
}

fn required_str<'a>(doc: &'a Value, key: &str) -> Result<&'a str, String> {
    doc[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("Missing required field: {key}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use credentials::tests::MemoryStore;

    #[test]
    fn rejects_unknown_operation_and_extra_arguments() {
        let store = MemoryStore::default();
        assert!(dispatch(&[], &store).is_err());
        assert!(dispatch(&["status".into(), "extra".into()], &store).is_err());
        assert!(dispatch(&["unknown-op".into()], &store).is_err());
    }

    #[test]
    fn supports_status_logout_and_cloud_account_commands() {
        let store = MemoryStore::default();
        dispatch(&["status".into()], &store).unwrap();
        dispatch(&["cloud-account".into()], &store).unwrap();
        store
            .save(&credentials::Credentials {
                client_id: "client-9876".into(),
                client_secret: "secret".into(),
                device_type: 4,
            })
            .unwrap();
        dispatch(&["status".into()], &store).unwrap();
        dispatch(&["cloud-sign-out".into()], &store).unwrap();
        assert!(store.load().unwrap().is_none());
        dispatch(&["logout".into()], &store).unwrap();
    }
}
