//! HTTP client for official AppGallery Connect Connect API (v2/v3).
//! Uses OAuth2 `client_credentials` mode and keeps tokens strictly in memory.

use crate::credentials::Credentials;
use base64::Engine as _;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    sync::Mutex,
    time::{Duration, Instant},
};

pub const DEFAULT_API_BASE: &str = "https://connect-api.cloud.huawei.com";
const MAX_JSON_BYTES: u64 = 2 * 1024 * 1024;
const MAX_CERT_BYTES: u64 = 256 * 1024;
const MAX_PROFILE_BYTES: u64 = 1024 * 1024;
const MAX_DEVICE_PAGES: u32 = 20;
const DEVICE_PAGE_SIZE: u32 = 100;

struct CachedToken {
    access_token: String,
    expires_at: Instant,
}

pub struct AgcClient {
    api_base: String,
    allow_loopback_http: bool,
    creds: Credentials,
    agent: ureq::Agent,
    token: Mutex<Option<CachedToken>>,
}

impl AgcClient {
    pub fn production(creds: Credentials) -> Self {
        Self::new(DEFAULT_API_BASE.to_owned(), false, creds)
    }

    #[cfg(test)]
    pub(crate) fn for_test(api_base: String, creds: Credentials) -> Self {
        Self::new(api_base, true, creds)
    }

    fn new(api_base: String, allow_loopback_http: bool, creds: Credentials) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            api_base: api_base.trim_end_matches('/').to_owned(),
            allow_loopback_http,
            creds,
            agent,
            token: Mutex::new(None),
        }
    }

    /// Obtain and cache a short-lived OAuth2 `access_token` using `client_credentials`.
    pub fn ensure_token(&self) -> Result<String, String> {
        {
            let guard = self.token.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.as_ref()
                && cached.expires_at > Instant::now()
            {
                return Ok(cached.access_token.clone());
            }
        }
        let url = format!("{}/api/oauth2/v1/token", self.api_base);
        let body = json!({
            "grant_type": "client_credentials",
            "client_id": self.creds.client_id,
            "client_secret": self.creds.client_secret,
        });
        let doc = self.post_json_raw(&url, None, &body)?;
        check_ret(&doc, "token request")?;
        let token = doc["access_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "AGC token response missing access_token".to_owned())?
            .to_owned();
        let expires_in = doc["expires_in"].as_u64().unwrap_or(3600);
        // Refresh 60 seconds early to avoid boundary failures.
        let ttl = expires_in.saturating_sub(60).max(30);
        let mut guard = self.token.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(CachedToken {
            access_token: token.clone(),
            expires_at: Instant::now() + Duration::from_secs(ttl),
        });
        Ok(token)
    }

    /// Ensure the given device UDID is registered on the developer team account.
    pub fn register_device(&self, udid: &str) -> Result<(), String> {
        validate_field(udid, "UDID")?;
        let token = self.ensure_token()?;
        if self.find_device_id(&token, udid)?.is_some() {
            return Ok(());
        }
        let suffix: String = udid.chars().take(10).collect();
        let name = format!("open-deveco-{suffix}");
        let url = format!("{}/api/publish/v2/device", self.api_base);
        let body = json!({
            "deviceList": [{
                "deviceName": name,
                "udid": udid,
                "deviceType": self.creds.device_type,
            }]
        });
        let doc = self.post_json_raw(&url, Some(&token), &body)?;
        check_ret(&doc, "device registration")?;
        Ok(())
    }

    /// Request a HarmonyOS debug certificate for the supplied PEM CSR and download the `.cer`.
    /// Existing certificates on the account are never deleted automatically.
    pub fn issue_debug_certificate(&self, csr_pem: &str) -> Result<String, String> {
        if !csr_pem.contains("BEGIN CERTIFICATE REQUEST") || csr_pem.len() > 8192 {
            return Err("Invalid CSR PEM input".to_owned());
        }
        let token = self.ensure_token()?;
        let digest = Sha256::digest(csr_pem.as_bytes());
        let tag: String = digest.iter().take(4).map(|b| format!("{b:02x}")).collect();
        let cert_name = format!("open-deveco-debug-{tag}");
        let url = format!("{}/api/publish/v3/cert", self.api_base);
        let body = json!({
            "csr": csr_pem,
            "certName": cert_name,
            "certType": 1,
        });
        let doc = self.post_json_raw(&url, Some(&token), &body)?;
        check_ret(&doc, "debug certificate issuance")?;

        let download_url = extract_download_url(&doc, &["certDownloadUrl", "certObjectUrl"])
            .or_else(|| {
                let id = doc["certId"]
                    .as_str()
                    .or_else(|| doc["id"].as_str())
                    .or_else(|| doc["certInfo"]["id"].as_str())?;
                self.lookup_cert_download_url(&token, id).ok().flatten()
            })
            .ok_or_else(|| "AGC certificate response missing download URL".to_owned())?;

        let bytes = self.download_bytes(&download_url, MAX_CERT_BYTES)?;
        let pem = String::from_utf8(bytes)
            .map_err(|_| "Downloaded certificate is not valid UTF-8 PEM".to_owned())?;
        if !pem.contains("BEGIN CERTIFICATE") {
            return Err("Downloaded certificate payload is not a PEM certificate".to_owned());
        }
        Ok(pem)
    }

    /// Request a HarmonyOS debug provisioning profile (`.p7b`) binding the app,
    /// issued certificate, and registered device UDID.
    pub fn issue_debug_profile(
        &self,
        bundle: &str,
        profile_name: &str,
        udid: &str,
        certificate_pem: &str,
    ) -> Result<Vec<u8>, String> {
        validate_field(bundle, "bundle name")?;
        validate_field(profile_name, "profile name")?;
        validate_field(udid, "UDID")?;
        let token = self.ensure_token()?;
        let app_id = self.find_app_id(&token, bundle)?;
        let device_id = self
            .find_device_id(&token, udid)?
            .ok_or_else(|| "Device UDID is not registered in AGC".to_owned())?;
        let cert_id = self.find_cert_id_by_pem(&token, certificate_pem)?;

        let url = format!("{}/api/publish/v3/provision", self.api_base);
        let body = json!({
            "provisionName": profile_name,
            "provisionType": 1,
            "certId": cert_id,
            "appId": app_id,
            "deviceIdList": [device_id],
        });
        let doc = self.post_json_raw(&url, Some(&token), &body)?;
        check_ret(&doc, "debug profile issuance")?;
        let download_url = extract_download_url(
            &doc,
            &["provisionDownloadUrl", "provisionUrl", "downloadUrl"],
        )
        .ok_or_else(|| "AGC profile response missing download URL".to_owned())?;
        let bytes = self.download_bytes(&download_url, MAX_PROFILE_BYTES)?;
        if bytes.is_empty() {
            return Err("Downloaded provisioning profile is empty".to_owned());
        }
        Ok(bytes)
    }

    /// Look up registered AGC apps matching the supplied bundle names (up to 50 per call).
    pub fn lookup_registered_apps(&self, bundles: &[String]) -> Result<Vec<Value>, String> {
        let mut clean = Vec::new();
        for bundle in bundles {
            let trimmed = bundle.trim();
            if !trimmed.is_empty() && !clean.iter().any(|existing: &String| existing == trimmed) {
                validate_field(trimmed, "bundle name")?;
                clean.push(trimmed.to_owned());
            }
        }
        if clean.is_empty() {
            return Ok(Vec::new());
        }
        let token = self.ensure_token()?;
        let mut apps = Vec::new();
        for chunk in clean.chunks(50) {
            let joined = chunk.join(",");
            let encoded = encode_query_component(&joined);
            let url = format!(
                "{}/api/publish/v2/appid-list?packageName={encoded}",
                self.api_base
            );
            let doc = self.get_json(&url, &token)?;
            check_ret(&doc, "app ID lookup")?;
            if let Some(list) = doc["appids"].as_array() {
                for item in list {
                    let Some(id) = item["value"]
                        .as_str()
                        .or_else(|| item["appId"].as_str())
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let bundle = item["key"]
                        .as_str()
                        .or_else(|| item["packageName"].as_str())
                        .unwrap_or_else(|| chunk.first().map(String::as_str).unwrap_or_default());
                    let name = item["appName"].as_str().unwrap_or(bundle);
                    apps.push(json!({
                        "id": id,
                        "name": name,
                        "bundle": bundle,
                    }));
                }
            }
        }
        Ok(apps)
    }

    fn find_app_id(&self, token: &str, bundle: &str) -> Result<String, String> {
        let encoded = encode_query_component(bundle);
        let url = format!(
            "{}/api/publish/v2/appid-list?packageName={encoded}",
            self.api_base
        );
        let doc = self.get_json(&url, token)?;
        check_ret(&doc, "app ID lookup")?;
        doc["appids"]
            .as_array()
            .and_then(|list| list.first())
            .and_then(|item| item["value"].as_str().or_else(|| item["appId"].as_str()))
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .ok_or_else(|| "Bundle name is not registered in AGC".to_owned())
    }

    fn find_device_id(&self, token: &str, udid: &str) -> Result<Option<String>, String> {
        for page in 1..=MAX_DEVICE_PAGES {
            let url = format!(
                "{}/api/publish/v2/device/list?fromRecCount={page}&maxReqCount={DEVICE_PAGE_SIZE}",
                self.api_base
            );
            let doc = self.get_json(&url, token)?;
            check_ret(&doc, "device list query")?;
            let Some(list) = doc["deviceList"].as_array() else {
                return Ok(None);
            };
            for item in list {
                if item["udid"]
                    .as_str()
                    .is_some_and(|existing| existing.eq_ignore_ascii_case(udid))
                {
                    let id = item["id"]
                        .as_str()
                        .or_else(|| item["deviceId"].as_str())
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| "AGC device entry missing ID".to_owned())?;
                    return Ok(Some(id.to_owned()));
                }
            }
            if list.len() < DEVICE_PAGE_SIZE as usize {
                return Ok(None);
            }
        }
        Ok(None)
    }

    fn lookup_cert_download_url(
        &self,
        token: &str,
        cert_id: &str,
    ) -> Result<Option<String>, String> {
        let url = format!("{}/api/publish/v3/cert/list", self.api_base);
        let body = json!({ "certType": 1, "certIds": [cert_id] });
        let doc = self.post_json_raw(&url, Some(token), &body)?;
        check_ret(&doc, "certificate lookup")?;
        Ok(doc["certList"]
            .as_array()
            .and_then(|list| list.first())
            .and_then(|entry| extract_download_url(entry, &["certDownloadUrl", "certObjectUrl"])))
    }

    fn find_cert_id_by_pem(&self, token: &str, target_pem: &str) -> Result<String, String> {
        let target_sha = leaf_pem_sha256(target_pem)
            .ok_or_else(|| "Supplied certificate is not valid PEM".to_owned())?;
        let url = format!("{}/api/publish/v3/cert/list", self.api_base);
        let body = json!({ "certType": 1 });
        let doc = self.post_json_raw(&url, Some(token), &body)?;
        check_ret(&doc, "certificate list query")?;
        let Some(list) = doc["certList"].as_array() else {
            return Err("No debug certificates found in AGC".to_owned());
        };
        for entry in list {
            let Some(id) = entry["id"]
                .as_str()
                .or_else(|| entry["certId"].as_str())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if let Some(inline) = entry["certContent"].as_str()
                && leaf_pem_sha256(inline).as_ref() == Some(&target_sha)
            {
                return Ok(id.to_owned());
            }
            if let Some(dl) = extract_download_url(entry, &["certDownloadUrl", "certObjectUrl"])
                && let Ok(bytes) = self.download_bytes(&dl, MAX_CERT_BYTES)
                && let Ok(pem) = std::str::from_utf8(&bytes)
                && leaf_pem_sha256(pem).as_ref() == Some(&target_sha)
            {
                return Ok(id.to_owned());
            }
        }
        Err("Matching debug certificate was not found in AGC".to_owned())
    }

    fn get_json(&self, url: &str, token: &str) -> Result<Value, String> {
        self.validate_url(url)?;
        let resp = self
            .agent
            .get(url)
            .header("client_id", &self.creds.client_id)
            .header("Authorization", format!("Bearer {token}"))
            .call()
            .map_err(|_| "AGC HTTP GET request failed".to_owned())?;
        read_json_response(resp)
    }

    fn post_json_raw(&self, url: &str, token: Option<&str>, body: &Value) -> Result<Value, String> {
        self.validate_url(url)?;
        let payload =
            serde_json::to_vec(body).map_err(|_| "Cannot encode AGC request payload".to_owned())?;
        let mut req = self
            .agent
            .post(url)
            .header("Content-Type", "application/json");
        if let Some(token) = token {
            req = req
                .header("client_id", &self.creds.client_id)
                .header("Authorization", format!("Bearer {token}"));
        }
        let resp = req
            .send(&payload)
            .map_err(|_| "AGC HTTP POST request failed".to_owned())?;
        read_json_response(resp)
    }

    fn download_bytes(&self, url: &str, limit: u64) -> Result<Vec<u8>, String> {
        self.validate_url(url)?;
        let mut resp = self
            .agent
            .get(url)
            .call()
            .map_err(|_| "AGC artifact download failed".to_owned())?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(format!("AGC artifact download returned HTTP {status}"));
        }
        let mut buf = Vec::new();
        resp.body_mut()
            .as_reader()
            .take(limit + 1)
            .read_to_end(&mut buf)
            .map_err(|_| "Cannot read AGC artifact response".to_owned())?;
        if buf.len() as u64 > limit {
            return Err("AGC artifact exceeds maximum allowed size".to_owned());
        }
        Ok(buf)
    }

    fn validate_url(&self, url: &str) -> Result<(), String> {
        let lower = url.to_ascii_lowercase();
        if url.chars().any(char::is_control) || url.contains('@') {
            return Err("Refusing unsafe AGC URL".to_owned());
        }
        if lower.starts_with("https://") {
            return Ok(());
        }
        if self.allow_loopback_http
            && (lower.starts_with("http://127.0.0.1:") || lower.starts_with("http://[::1]:"))
        {
            return Ok(());
        }
        Err("AGC endpoints and downloads must use HTTPS".to_owned())
    }
}

fn read_json_response(mut resp: ureq::http::Response<ureq::Body>) -> Result<Value, String> {
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("AGC API returned HTTP {status}"));
    }
    let mut buf = Vec::new();
    resp.body_mut()
        .as_reader()
        .take(MAX_JSON_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|_| "Cannot read AGC API response".to_owned())?;
    if buf.len() as u64 > MAX_JSON_BYTES {
        return Err("AGC API response exceeds maximum allowed size".to_owned());
    }
    serde_json::from_slice(&buf).map_err(|_| "AGC API returned invalid JSON".to_owned())
}

fn check_ret(doc: &Value, context: &str) -> Result<(), String> {
    if let Some(code) = doc["ret"]["code"].as_i64()
        && code != 0
    {
        return Err(format!("AGC {context} failed with code {code}"));
    }
    Ok(())
}

fn extract_download_url(doc: &Value, keys: &[&str]) -> Option<String> {
    for scope in [doc, &doc["certInfo"], &doc["provisionInfo"]] {
        for key in keys {
            if let Some(url) = scope[*key].as_str().filter(|s| !s.is_empty()) {
                return Some(url.to_owned());
            }
        }
    }
    None
}

fn validate_field(value: &str, label: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        return Err(format!("Invalid {label}"));
    }
    Ok(())
}

fn encode_query_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Extract the first PEM certificate block's DER bytes and compute its SHA-256 digest.
fn leaf_pem_sha256(pem: &str) -> Option<[u8; 32]> {
    let start_marker = "-----BEGIN CERTIFICATE-----";
    let end_marker = "-----END CERTIFICATE-----";
    let start = pem.find(start_marker)? + start_marker.len();
    let end = start + pem[start..].find(end_marker)?;
    let b64: String = pem[start..end]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let der = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    Some(Sha256::digest(&der).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
    };

    const SAMPLE_CSR: &str =
        "-----BEGIN CERTIFICATE REQUEST-----\nMIIB\n-----END CERTIFICATE REQUEST-----\n";
    const SAMPLE_CERT: &str = "-----BEGIN CERTIFICATE-----\nMIIBIjAN\n-----END CERTIFICATE-----\n";

    struct MockServer {
        base: String,
        token_hits: Arc<AtomicUsize>,
        device_add_hits: Arc<AtomicUsize>,
        cert_delete_hits: Arc<AtomicUsize>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            let _ = std::net::TcpStream::connect(self.base.trim_start_matches("http://"));
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn spawn_mock(max_requests: usize, has_device: bool) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let base_for_thread = base.clone();
        let token_hits = Arc::new(AtomicUsize::new(0));
        let device_add_hits = Arc::new(AtomicUsize::new(0));
        let cert_delete_hits = Arc::new(AtomicUsize::new(0));
        let th = token_hits.clone();
        let dah = device_add_hits.clone();
        let cdh = cert_delete_hits.clone();

        let handle = thread::spawn(move || {
            for _ in 0..max_requests {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                    continue;
                }
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(val) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_len = val.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_len];
                let _ = reader.read_exact(&mut body);

                let (ctype, resp_body): (&str, Vec<u8>) =
                    if req_line.starts_with("POST /api/oauth2/v1/token ") {
                        th.fetch_add(1, Ordering::SeqCst);
                        (
                            "application/json",
                            json!({"access_token": "tok-123", "expires_in": 3600})
                                .to_string()
                                .into_bytes(),
                        )
                    } else if req_line.starts_with("GET /api/publish/v2/device/list") {
                        let list = if has_device || dah.load(Ordering::SeqCst) > 0 {
                            json!([{"id": "dev-1", "udid": "UDID-ABC", "deviceType": 4}])
                        } else {
                            json!([])
                        };
                        (
                            "application/json",
                            json!({"ret": {"code": 0}, "deviceList": list})
                                .to_string()
                                .into_bytes(),
                        )
                    } else if req_line.starts_with("POST /api/publish/v2/device ") {
                        dah.fetch_add(1, Ordering::SeqCst);
                        (
                            "application/json",
                            json!({"ret": {"code": 0}}).to_string().into_bytes(),
                        )
                    } else if req_line.starts_with("DELETE /api/publish/v3/cert") {
                        cdh.fetch_add(1, Ordering::SeqCst);
                        (
                            "application/json",
                            json!({"ret": {"code": 0}}).to_string().into_bytes(),
                        )
                    } else if req_line.starts_with("POST /api/publish/v3/cert ") {
                        (
                            "application/json",
                            json!({
                                "ret": {"code": 0},
                                "certId": "cert-1",
                                "certDownloadUrl": format!("{base_for_thread}/dl/debug.cer")
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else if req_line.starts_with("POST /api/publish/v3/cert/list ") {
                        (
                            "application/json",
                            json!({
                                "ret": {"code": 0},
                                "certList": [{
                                    "id": "cert-1",
                                    "certDownloadUrl": format!("{base_for_thread}/dl/debug.cer")
                                }]
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else if req_line.starts_with("GET /api/publish/v2/appid-list") {
                        (
                            "application/json",
                            json!({"ret": {"code": 0}, "appids": [{"value": "app-99"}]})
                                .to_string()
                                .into_bytes(),
                        )
                    } else if req_line.starts_with("POST /api/publish/v3/provision ") {
                        let parsed: Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(parsed["provisionType"], 1);
                        assert_eq!(parsed["certId"], "cert-1");
                        assert_eq!(parsed["appId"], "app-99");
                        assert_eq!(parsed["deviceIdList"], json!(["dev-1"]));
                        (
                        "application/json",
                        json!({
                            "ret": {"code": 0},
                            "provisionInfo": {
                                "provisionDownloadUrl": format!("{base_for_thread}/dl/debug.p7b")
                            }
                        })
                        .to_string()
                        .into_bytes(),
                    )
                    } else if req_line.starts_with("GET /dl/debug.cer ") {
                        ("application/x-pem-file", SAMPLE_CERT.as_bytes().to_vec())
                    } else if req_line.starts_with("GET /dl/debug.p7b ") {
                        ("application/octet-stream", b"SIGNED-P7B-BYTES".to_vec())
                    } else {
                        ("application/json", b"{}".to_vec())
                    };

                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    resp_body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&resp_body);
            }
        });

        MockServer {
            base,
            token_hits,
            device_add_hits,
            cert_delete_hits,
            handle: Some(handle),
        }
    }

    fn test_creds() -> Credentials {
        Credentials {
            client_id: "test-client-1234".into(),
            client_secret: "test-secret".into(),
            device_type: 4,
            team_id: Some("team-1".into()),
            team_name: Some("Test Co".into()),
        }
    }

    #[test]
    fn looks_up_registered_apps_by_bundle_list() {
        let mock = spawn_mock(2, true);
        let client = AgcClient::for_test(mock.base.clone(), test_creds());
        let apps = client
            .lookup_registered_apps(&["org.example.app".into()])
            .unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0]["id"], "app-99");
        assert_eq!(apps[0]["bundle"], "org.example.app");
    }

    #[test]
    fn full_debug_provisioning_flow_caches_token_and_never_deletes_certs() {
        let mock = spawn_mock(12, false);
        let client = AgcClient::for_test(mock.base.clone(), test_creds());

        client.register_device("UDID-ABC").unwrap();
        let pem = client.issue_debug_certificate(SAMPLE_CSR).unwrap();
        assert!(pem.contains("BEGIN CERTIFICATE"));

        let profile = client
            .issue_debug_profile("org.example.app", "managed-debug", "UDID-ABC", &pem)
            .unwrap();
        assert_eq!(profile, b"SIGNED-P7B-BYTES");
        assert_eq!(mock.token_hits.load(Ordering::SeqCst), 1);
        assert_eq!(mock.device_add_hits.load(Ordering::SeqCst), 1);
        assert_eq!(mock.cert_delete_hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn existing_device_is_reused_without_re_registering() {
        let mock = spawn_mock(3, true);
        let client = AgcClient::for_test(mock.base.clone(), test_creds());
        client.register_device("udid-abc").unwrap();
        assert_eq!(mock.device_add_hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn production_client_rejects_insecure_http_and_embedded_credentials() {
        let client = AgcClient::production(test_creds());
        assert!(
            client
                .validate_url("http://connect-api.cloud.huawei.com/x")
                .is_err()
        );
        assert!(
            client
                .validate_url("https://user:pass@connect-api.cloud.huawei.com/x")
                .is_err()
        );
        assert!(
            client
                .validate_url("https://connect-api.cloud.huawei.com/api/publish/v3/cert")
                .is_ok()
        );
    }
}
