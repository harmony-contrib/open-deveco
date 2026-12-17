//! URI conversion and server-initiated messages. Client and server JSON-RPC
//! IDs occupy separate namespaces and may be equal during initialization.
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(super) fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn path_to_uri(path: &Path) -> String {
    use std::fmt::Write;
    let path = absolute(path);
    #[cfg(windows)]
    let path = path
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    #[cfg(not(windows))]
    let path = path.to_string_lossy();
    let mut out = if path.starts_with('/') {
        "file://"
    } else {
        "file:///"
    }
    .to_owned();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/' | b':') {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

pub fn uri_to_path(uri: &str) -> PathBuf {
    let Some(raw) = uri.strip_prefix("file://") else {
        return PathBuf::from(uri);
    };
    let raw = raw.split(['?', '#']).next().unwrap_or_default();
    let mut bytes = Vec::with_capacity(raw.len());
    let mut cursor = 0;
    while cursor < raw.len() {
        if raw.as_bytes()[cursor] == b'%'
            && let Some(encoded) = raw.get(cursor + 1..cursor + 3)
            && let Ok(byte) = u8::from_str_radix(encoded, 16)
        {
            bytes.push(byte);
            cursor += 3;
        } else {
            bytes.push(raw.as_bytes()[cursor]);
            cursor += 1;
        }
    }
    let decoded = String::from_utf8_lossy(&bytes);
    let path = decoded.as_ref();
    #[cfg(windows)]
    let path = path.strip_prefix('/').unwrap_or(path);
    PathBuf::from(path)
}

pub(super) fn server_reply(request: &Value, options: &Value, folders: &Value) -> Value {
    let mut reply = json!({"jsonrpc":"2.0","id":request["id"]});
    reply["result"] = match request["method"].as_str().unwrap_or_default() {
        "workspace/configuration" => {
            let sections: Vec<_> = request["params"]["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| match item["section"].as_str() {
                    None | Some("") => options,
                    Some(section) => section.split('.').fold(options, |value, key| &value[key]),
                })
                .collect();
            json!(sections)
        }
        "workspace/workspaceFolders" => folders.clone(),
        // tsrs explicitly registers configuration changes after initialized.
        // The host restarts the affected process on an SDK configuration change.
        "client/registerCapability"
            if request["params"]["registrations"]
                .as_array()
                .is_some_and(|items| {
                    items
                        .iter()
                        .all(|item| item["method"] == "workspace/didChangeConfiguration")
                }) =>
        {
            Value::Null
        }
        "window/workDoneProgress/create"
        | "workspace/diagnostic/refresh"
        | "workspace/inlayHint/refresh"
        | "workspace/semanticTokens/refresh" => Value::Null,
        _ => {
            reply["error"] = json!({"code": -32601, "message":"Method not supported"});
            return reply;
        }
    };
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_preserves_reserved_characters_unicode_and_opaque_guest_ids() {
        let path = std::env::temp_dir().join("a #目录%2F.ets");
        let uri = path_to_uri(&path);
        assert!(
            uri.ends_with("/a%20%23%E7%9B%AE%E5%BD%95%252F.ets"),
            "{uri}"
        );
        assert_eq!(uri_to_path(&uri), path);
        assert_eq!(
            uri_to_path("open-deveco:current"),
            Path::new("open-deveco:current")
        );
    }

    #[test]
    fn nested_configuration_queries_return_one_value_per_section() {
        let response = server_reply(
            &json!({"id":"cfg","method":"workspace/configuration","params":{"items":[
                {"section":"ets.sdkPath"},{"section":"missing"},{}
            ]}}),
            &json!({"ets":{"sdkPath":"sdk"}}),
            &json!([]),
        );
        assert_eq!(response["id"], "cfg");
        assert_eq!(
            response["result"],
            json!(["sdk",null,{"ets":{"sdkPath":"sdk"}}])
        );
    }
}
