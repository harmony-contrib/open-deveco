//! JSON-RPC lifecycle and policy. Resources share the same checks as their tools.
use crate::{
    bridge::Bridge,
    catalog::{TOOLS, find},
};
use open_deveco_core::mcp::{Outcome, Settings};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

pub(crate) const VERSION: &str = "2025-06-18";
const FILE_URI: &str = "deveco://project/file/";
const PROMPTS: &[(&str, &str, &str)] = &[
    (
        "explain_diagnostics",
        "get_project_problems",
        "Use get_project_problems to explain the current workspace diagnostics and suggest focused fixes. Ask before making changes.",
    ),
    (
        "review_build",
        "get_build_log",
        "Inspect get_build_log and identify the first actionable build failure. Do not execute commands.",
    ),
];
const RESOURCES: &[(&str, &str, &str)] = &[
    (
        "deveco://project/modules",
        "Project modules",
        "get_project_modules",
    ),
    (
        "deveco://project/dependencies",
        "Project dependencies",
        "get_project_dependencies",
    ),
    (
        "deveco://project/editors",
        "Open editors",
        "get_all_open_file_paths",
    ),
    ("deveco://project/build", "Build log", "get_build_log"),
];

pub(crate) trait Backend: Send + Sync {
    fn invoke(&self, name: &str, args: &Value, cancel: &AtomicBool) -> Result<Value, String>;
}

pub(crate) struct Server {
    pub settings: Settings,
    pub backend: Arc<dyn Backend>,
    pub bridge: Arc<Bridge>,
    pub action: Mutex<()>,
}

#[derive(Default)]
pub(crate) struct Client {
    phase: Mutex<Phase>,
    calls: Mutex<HashMap<Value, Arc<AtomicBool>>>,
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    New,
    Negotiated,
    Ready,
}

pub(crate) fn error(id: &Value, code: i32, text: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":text}})
}

impl Server {
    /// Both callers resolve visibility and validate the tool's schema before
    /// entering this common authorization, cancellation and audit path.
    pub(crate) fn invoke_checked(
        &self,
        tool: open_deveco_core::mcp::Tool,
        args: &Value,
        cancel: &AtomicBool,
        start: Instant,
    ) -> Result<Value, String> {
        let mut outcome = Outcome::Failed;
        let result: Result<Value, String> = (|| {
            let _guard = if tool.requires_approval {
                let lock = self
                    .action
                    .try_lock()
                    .map_err(|_| "Another operation is pending".to_string())?;
                if !self.settings.allow.contains(tool.name)
                    && !self.bridge.ask(tool.name, args, cancel)
                {
                    outcome = Outcome::Denied;
                    return Err("Permission denied. This action requires explicit approval.".into());
                }
                Some(lock)
            } else {
                None
            };
            if cancel.load(Ordering::Acquire) || self.bridge.stopped.load(Ordering::Acquire) {
                return Err("Cancelled".into());
            }
            let value = self.backend.invoke(tool.name, args, cancel)?;
            if value.to_string().len() > 400_000 {
                return Err("Response too large. Narrow the request.".into());
            }
            if value["success"] != false {
                outcome = Outcome::Succeeded;
            }
            Ok(value)
        })();
        self.bridge.audit(tool.name, args, start.elapsed(), outcome);
        result
    }
}

impl Client {
    pub fn cancel(&self) {
        for flag in self.calls.lock().unwrap().values() {
            flag.store(true, Ordering::Release);
        }
    }

    pub fn dispatch(&self, server: &Server, msg: &Value) -> Option<Value> {
        let id = &msg["id"];
        let method = msg["method"].as_str().unwrap_or("");
        let params = &msg["params"];
        let has_id = msg.get("id").is_some();
        let reply = |v: Value| Some(json!({"jsonrpc":"2.0","id":id,"result":v}));
        let invalid = || Some(error(id, -32602, "Invalid parameters"));
        if msg["jsonrpc"] != "2.0"
            || method.is_empty()
            || (has_id && !(id.is_string() || id.is_i64() || id.is_u64()))
        {
            return Some(error(&Value::Null, -32600, "Invalid request"));
        }
        if !has_id {
            match method {
                "notifications/initialized" => {
                    let mut phase = self.phase.lock().unwrap();
                    if *phase == Phase::Negotiated {
                        *phase = Phase::Ready;
                    }
                }
                "notifications/cancelled" => {
                    if let Some(flag) = self.calls.lock().unwrap().get(&params["requestId"]) {
                        flag.store(true, Ordering::Release);
                    }
                }
                _ => {}
            }
            return None;
        }
        if msg.get("params").is_some() && !params.is_object() {
            return invalid();
        }
        if method == "ping" {
            return reply(json!({}));
        }
        if method == "initialize" {
            if !params["protocolVersion"].is_string()
                || !params["capabilities"].is_object()
                || !params["clientInfo"].is_object()
            {
                return invalid();
            }
            let mut phase = self.phase.lock().unwrap();
            if *phase != Phase::New {
                return Some(error(id, -32600, "Already initialized"));
            }
            *phase = Phase::Negotiated;
            return reply(
                json!({"protocolVersion":VERSION,"capabilities":{"tools":{},"resources":{},"prompts":{}},
                "serverInfo":{"name":"open-deveco","version":env!("CARGO_PKG_VERSION")}}),
            );
        }
        if *self.phase.lock().unwrap() != Phase::Ready {
            return Some(error(id, -32002, "Not initialized"));
        }
        if server.bridge.stopped.load(Ordering::Acquire) {
            return Some(error(id, -32000, "Workspace closed"));
        }
        let exposed = |name: &str| !server.settings.hidden.contains(name);
        match method {
            "tools/list" => reply(
                json!({"tools":TOOLS.iter().filter(|s|exposed(s.tool.name)).map(|s|s.schema()).collect::<Vec<_>>()}),
            ),
            "resources/list" => reply(
                json!({"resources":RESOURCES.iter().filter(|(_,_,t)|exposed(t)).map(|(uri,name,_)|json!({"uri":uri,"name":name,"mimeType":"application/json"})).collect::<Vec<_>>()}),
            ),
            "prompts/list" => reply(
                json!({"prompts":PROMPTS.iter().filter(|(_,tool,_)|exposed(tool)).map(|(name,_,description)|json!({"name":name,"description":description,"arguments":[]})).collect::<Vec<_>>()}),
            ),
            "prompts/get" => {
                let Some((_, _, prompt)) = PROMPTS
                    .iter()
                    .find(|(name, tool, _)| params["name"] == *name && exposed(tool))
                else {
                    return invalid();
                };
                if params
                    .get("arguments")
                    .is_some_and(|args| args.as_object().is_none_or(|obj| !obj.is_empty()))
                {
                    return invalid();
                }
                reply(json!({"messages":[{"role":"user","content":{"type":"text","text":prompt}}]}))
            }
            "resources/templates/list" => {
                let templates = exposed("read_file").then(||json!({"name":"Project source","uriTemplate":"deveco://project/file/{+path}","mimeType":"application/json"}));
                reply(json!({"resourceTemplates":templates.into_iter().collect::<Vec<_>>()}))
            }
            "tools/call" | "resources/read" => {
                let start = Instant::now();
                let is_resource = method == "resources/read";
                let empty = json!({});
                let file;
                let (name, args) = if is_resource
                    && let Some(path) = params["uri"]
                        .as_str()
                        .and_then(|uri| uri.strip_prefix(FILE_URI))
                {
                    if !crate::files::allowed(path) {
                        return invalid();
                    }
                    file = json!({"path":path});
                    ("read_file", &file)
                } else if is_resource {
                    let Some((_, _, tool)) =
                        RESOURCES.iter().find(|(uri, _, _)| params["uri"] == *uri)
                    else {
                        server.bridge.audit(
                            "resources/read",
                            &empty,
                            start.elapsed(),
                            Outcome::Denied,
                        );
                        return Some(error(id, -32002, "Unknown resource"));
                    };
                    (*tool, &empty)
                } else {
                    (
                        params["name"].as_str().unwrap_or(""),
                        params.get("arguments").unwrap_or(&empty),
                    )
                };
                let Some(spec) = find(name).filter(|_| exposed(name)) else {
                    server.bridge.audit(
                        find(name).map_or("unknown", |s| s.tool.name),
                        args,
                        start.elapsed(),
                        Outcome::Denied,
                    );
                    return invalid();
                };
                let tool = spec.tool;
                if !spec.valid(args) {
                    server
                        .bridge
                        .audit(tool.name, args, start.elapsed(), Outcome::Failed);
                    return invalid();
                }
                let cancel = Arc::new(AtomicBool::new(false));
                {
                    let mut calls = self.calls.lock().unwrap();
                    if calls.contains_key(id) || calls.len() >= 8 {
                        return Some(error(id, -32000, "Duplicate or excessive requests"));
                    }
                    calls.insert(id.clone(), cancel.clone());
                }
                let result = server.invoke_checked(tool, args, &cancel, start);
                self.calls.lock().unwrap().remove(id);
                if cancel.load(Ordering::Acquire) {
                    return None;
                }
                match result {
                    Ok(v) if is_resource => reply(
                        json!({"contents":[{"uri":params["uri"],"mimeType":"application/json","text":v.to_string()}]}),
                    ),
                    Ok(v) => reply(
                        json!({"structuredContent":v,"content":[{"type":"text","text":v.to_string()}],"isError":v["success"]==false}),
                    ),
                    Err(e) if is_resource => Some(error(id, -32000, &e)),
                    Err(e) => reply(json!({"isError":true,"content":[{"type":"text","text":e}]})),
                }
            }
            _ => Some(error(id, -32601, "Unknown method")),
        }
    }
}
