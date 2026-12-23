//! Parse the provisioning profile embedded in a package signing block.
use hapsigner::ProfileVerifier;
use open_deveco_core::{CoreError, CoreResult, PackageProfile};
use serde_json::Value;

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn string_of(value: &Value) -> String {
    text(value).unwrap_or_default()
}

fn timestamp(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn names(value: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for item in value.as_array().into_iter().flatten() {
        let name = text(item).or_else(|| text(&item["name"]));
        if let Some(name) = name
            && !out.contains(&name)
        {
            out.push(name);
        }
    }
    out
}

fn section_list(doc: &Value, section: &str, key: &str) -> Vec<String> {
    let value = &doc[section][key];
    if value.is_null() {
        names(&doc[section])
    } else {
        names(value)
    }
}

fn capabilities(value: &Value) -> Vec<String> {
    let mut out = match value {
        Value::Object(map) => map.keys().cloned().collect::<Vec<_>>(),
        Value::Array(_) => names(value),
        _ => Vec::new(),
    };
    out.sort();
    out.dedup();
    out
}

fn profile_certificate(bundle: &Value) -> Option<open_deveco_core::CertificateInfo> {
    ["distribution-certificate", "development-certificate"]
        .iter()
        .find_map(|key| bundle.get(*key).and_then(Value::as_str))
        .filter(|pem| !pem.trim().is_empty())
        .and_then(|pem| crate::signing::certificate(pem.as_bytes()).ok())
}

pub(super) fn parse(bytes: &[u8]) -> CoreResult<PackageProfile> {
    let (content, signed) = match ProfileVerifier::verify(bytes) {
        Ok(verified) => (verified.content, true),
        Err(_) => (bytes.to_vec(), false),
    };
    let doc: Value = serde_json::from_slice(&content).map_err(|error| {
        CoreError::InvalidInput(format!("Invalid provisioning profile: {error}"))
    })?;
    let bundle = &doc["bundle-info"];
    let debug = &doc["debug-info"];
    let validity = &doc["validity"];
    let distribution_type = text(&doc["app-distribution-type"])
        .or_else(|| text(&bundle["app-distribution-type"]))
        .unwrap_or_default();
    Ok(PackageProfile {
        signed,
        profile_type: string_of(&doc["type"]),
        distribution_type,
        bundle_name: text(&bundle["bundle-name"])
            .or_else(|| text(&doc["bundle-name"]))
            .unwrap_or_default(),
        developer_id: string_of(&bundle["developer-id"]),
        app_identifier: string_of(&bundle["app-identifier"]),
        apl: string_of(&bundle["apl"]),
        app_feature: string_of(&bundle["app-feature"]),
        issuer: string_of(&doc["issuer"]),
        uuid: string_of(&doc["uuid"]),
        version_name: string_of(&doc["version-name"]),
        version_code: timestamp(&doc["version-code"]),
        not_before: timestamp(&validity["not-before"]),
        not_after: timestamp(&validity["not-after"]),
        certificate: profile_certificate(bundle),
        allowed_acls: section_list(&doc, "acls", "allowed-acls"),
        restricted_permissions: section_list(&doc, "permissions", "restricted-permissions"),
        capabilities: capabilities(&doc["app-services-capabilities"]),
        device_id_type: string_of(&debug["device-id-type"]),
        device_ids: names(&debug["device-ids"]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_unsigned_profile_fields_and_filters_empty_legacy_entries() {
        let doc = json!({
            "type": "debug",
            "app-distribution-type": "os_integration",
            "uuid": "00000000-0000-0000-0000-000000000001",
            "issuer": "OpenHarmony",
            "version-name": "2.0.0",
            "version-code": 2,
            "validity": {"not-before": 100, "not-after": 4100000000_u64},
            "bundle-info": {
                "developer-id": "OpenHarmony",
                "bundle-name": "org.example.demo",
                "app-identifier": "app-1",
                "apl": "normal",
                "app-feature": "hos_normal_app"
            },
            "acls": {"allowed-acls": ["ohos.permission.SECURE", ""]},
            "permissions": {"restricted-permissions": ["ohos.permission.CAMERA"]},
            "app-services-capabilities": {
                "ohos.permission.kernel.SUPPORT_PLUGIN": {"pluginDistributionIDs": "demo"},
                "ohos.permission.INTERNET": {}
            },
            "debug-info": {
                "device-id-type": "udid",
                "device-ids": ["UDID-1", "UDID-2"]
            }
        });
        let profile = parse(doc.to_string().as_bytes()).unwrap();
        assert!(!profile.signed);
        assert_eq!(profile.profile_type, "debug");
        assert_eq!(profile.distribution_type, "os_integration");
        assert_eq!(profile.bundle_name, "org.example.demo");
        assert_eq!(profile.developer_id, "OpenHarmony");
        assert_eq!(profile.app_identifier, "app-1");
        assert_eq!(profile.apl, "normal");
        assert_eq!(profile.app_feature, "hos_normal_app");
        assert_eq!(profile.issuer, "OpenHarmony");
        assert_eq!(profile.version_code, Some(2));
        assert_eq!(profile.not_before, Some(100));
        assert_eq!(profile.not_after, Some(4_100_000_000));
        assert_eq!(profile.allowed_acls, ["ohos.permission.SECURE"]);
        assert_eq!(profile.restricted_permissions, ["ohos.permission.CAMERA"]);
        assert_eq!(
            profile.capabilities,
            [
                "ohos.permission.INTERNET",
                "ohos.permission.kernel.SUPPORT_PLUGIN"
            ]
        );
        assert_eq!(profile.device_id_type, "udid");
        assert_eq!(profile.device_ids, ["UDID-1", "UDID-2"]);
        assert!(profile.certificate.is_none());
    }

    #[test]
    fn rejects_invalid_profile_payloads() {
        assert!(parse(b"not a profile").is_err());
    }
}
