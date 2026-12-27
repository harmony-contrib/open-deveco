//! URI conversion and server-initiated messages. Client and server JSON-RPC
//! IDs occupy separate namespaces and may be equal during initialization.
use super::events::Watchers;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub(super) fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn path_to_uri(path: &Path) -> String {
    open_deveco_core::path::path_to_file_uri(path)
}

pub fn uri_to_path(uri: &str) -> PathBuf {
    open_deveco_core::path::file_uri_to_path(uri).unwrap_or_else(|| PathBuf::from(uri))
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn server_reply(
    request: &Value,
    options: &Value,
    folders: &Value,
    watchers: &Mutex<Watchers>,
) -> Value {
    server_reply_with_config(request, options, None, folders, watchers)
}

pub(super) fn server_reply_with_config(
    request: &Value,
    options: &Value,
    dynamic_config: Option<&Value>,
    folders: &Value,
    watchers: &Mutex<Watchers>,
) -> Value {
    let mut reply = json!({"jsonrpc":"2.0","id":request["id"]});
    reply["result"] = match request["method"].as_str().unwrap_or_default() {
        "workspace/configuration" => {
            let source = dynamic_config.unwrap_or(options);
            let sections: Vec<_> = request["params"]["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| match item["section"].as_str() {
                    None | Some("") => source,
                    Some(section) => section.split('.').fold(source, |value, key| &value[key]),
                })
                .collect();
            json!(sections)
        }
        "workspace/workspaceFolders" => folders.clone(),
        method @ ("client/registerCapability" | "client/unregisterCapability") => {
            if watchers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .update(request, method == "client/registerCapability")
                .is_none()
            {
                reply["error"] =
                    json!({"code":-32602,"message":"Invalid or unsupported registration"});
                return reply;
            }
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
            &Mutex::new(Watchers::new(Path::new("."))),
        );
        assert_eq!(response["id"], "cfg");
        assert_eq!(
            response["result"],
            json!(["sdk",null,{"ets":{"sdkPath":"sdk"}}])
        );
    }
}
