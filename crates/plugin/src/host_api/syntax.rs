//! Only the current host-supplied document is available to the syntax reader.
use super::{HostContext, encode, valid_id};
use crate::api::{Catalog, Request, host::SyntaxNode};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{RecvTimeoutError, sync_channel},
    },
    time::{Duration, Instant},
};

const REQUIRED: [&str; 4] = [
    "syntax.read",
    "editor.read-document",
    "editor.read-workspace",
    "editor.edit-workspace",
];

pub(super) struct Document {
    uri: String,
    syntax: String,
    text: Arc<str>,
    queried: bool,
}

/// Capture only the exact documents supplied by the trusted refactoring
/// coordinator. Other request kinds may have unrelated "documents" payloads.
pub(super) fn documents(
    request: &Request,
    catalog: &Catalog,
    id: &str,
) -> Result<Vec<Document>, String> {
    if request.kind != "refactor" || request.data.get("documents").is_none() {
        return Ok(vec![]);
    }
    let items = request.data["documents"]
        .as_array()
        .ok_or("Invalid refactor documents")?;
    if items.is_empty() {
        return Ok(vec![]);
    }
    if items.len() > 63 || request.text.len() > super::MAX_REQUEST {
        return Err("Too many documents or oversized refactoring input".into());
    }
    if let Some(missing) = REQUIRED
        .iter()
        .find(|permission| !catalog.has_permission(id, permission))
    {
        return Err(format!("Missing {missing} for workspace syntax"));
    }
    let mut total = request.text.len();
    let mut result = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let uri = item["uri"].as_str().ok_or("Missing document URI")?;
        let syntax = item["syntax"].as_str().ok_or("Missing document syntax")?;
        let text = item["text"].as_str().ok_or("Missing document text")?;
        total = total.saturating_add(text.len());
        if uri != format!("open-deveco:document-{index}")
            || syntax.len() > 135
            || text.len() > super::MAX_REQUEST
            || total > 1 << 20
        {
            return Err("Invalid or oversized workspace document".into());
        }
        result.push(Document {
            uri: uri.into(),
            syntax: syntax.into(),
            text: Arc::from(text),
            queried: false,
        });
    }
    Ok(result)
}

impl HostContext {
    pub(super) fn take_syntax_allowance(&mut self, language: &str, uri: &str) -> bool {
        if let Some(doc) = self
            .documents
            .iter_mut()
            .find(|d| d.uri == uri && d.syntax == language && !d.queried)
        {
            doc.queried = true;
            true
        } else {
            false
        }
    }

    fn allow_syntax(&self, workspace: bool, deadline: Instant) -> Result<(), String> {
        self.authorized(Some("syntax.read"), deadline, |registry| {
            let required = if workspace {
                &REQUIRED[1..]
            } else {
                &REQUIRED[1..2]
            };
            if let Some(permission) = required
                .iter()
                .find(|p| !registry.catalog.has_permission(&self.meta.plugin_id, p))
            {
                return Err(format!("Missing {permission}"));
            }
            Ok(())
        })
    }

    pub(super) fn syntax_tree(
        &self,
        language: String,
        uri: Option<&str>,
        deadline: Instant,
    ) -> Result<String, String> {
        self.allow_syntax(uri.is_some(), deadline)?;
        if !valid_id(language.strip_prefix("plugin:").unwrap_or(&language)) {
            return Err("Invalid syntax language ID".into());
        }
        let text = if let Some(uri) = uri {
            if self.meta.kind != "refactor" {
                return Err("Workspace syntax is available only for refactor requests".into());
            }
            self.documents
                .iter()
                .find(|doc| doc.uri == uri && doc.syntax == language)
                .ok_or("Unknown document URI or mismatched syntax")?
                .text
                .clone()
        } else {
            self.text
                .clone()
                .ok_or("Syntax requires current document text up to 512 KiB")?
        };
        let reader = self.syntax.clone().ok_or("Syntax reader unavailable")?;
        // An embedding application can call out to a grammar subprocess.
        // Do not hold the registry lock or rely on Wasm epochs during native work.
        let permit = Permit::acquire()?;
        let (sender, rx) = sync_channel(1);
        std::thread::Builder::new()
            .name("plugin-syntax".into())
            .spawn(move || {
                let _permit = permit;
                if Instant::now() < deadline {
                    let result =
                        reader(&language, &text).and_then(|tree| checked_tree(&text, &tree));
                    // A timeout or generation change drops the receiving end.
                    let _ = sender.send(result);
                }
            })
            .map_err(|e| format!("Cannot start syntax reader: {e}"))?;
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .ok_or("Syntax reader timed out")?;
            match rx.recv_timeout(remaining.min(Duration::from_millis(25))) {
                Ok(result) => {
                    self.allow_syntax(uri.is_some(), deadline)?;
                    return result;
                }
                Err(RecvTimeoutError::Disconnected) => return Err("Syntax reader stopped".into()),
                Err(RecvTimeoutError::Timeout) => self.allow_syntax(uri.is_some(), deadline)?,
            }
        }
    }
}

// Do not accumulate unbounded detached callbacks if a reader is slow or
// unresponsive. Keep a slot until the callback exits, even after cancellation.
static OUTSTANDING: AtomicUsize = AtomicUsize::new(0);
struct Permit;
impl Permit {
    fn acquire() -> Result<Self, String> {
        OUTSTANDING
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 8).then_some(n + 1)
            })
            .map_err(|_| "Syntax readers are busy")?;
        Ok(Self)
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        OUTSTANDING.fetch_sub(1, Ordering::AcqRel);
    }
}

fn checked_tree(text: &str, tree: &[SyntaxNode]) -> Result<String, String> {
    if tree.len() > 4096 {
        return Err("Syntax tree exceeds 4096 nodes".into());
    }
    for (i, node) in tree.iter().enumerate() {
        let parent_valid = match node.parent {
            None => i == 0,
            Some(parent) => tree[..i]
                .get(parent as usize)
                .is_some_and(|p| p.start <= node.start && node.end <= p.end),
        };
        if !parent_valid
            || node.text(text).is_none()
            || node.kind.is_empty()
            || node.kind.len() > 256
            || node.field.as_ref().is_some_and(|f| f.len() > 256)
        {
            return Err("Invalid syntax tree node".into());
        }
    }
    encode(tree)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_bounds_reject_invalid_parent_links_and_utf8_offsets() {
        let root = SyntaxNode {
            kind: "program".into(),
            field: None,
            parent: None,
            start: 0,
            end: 6,
        };
        let mut child = SyntaxNode {
            kind: "identifier".into(),
            field: Some("name".into()),
            parent: Some(0),
            start: 0,
            end: 3,
        };
        let check = |node| checked_tree("你好", &[root.clone(), node]);
        assert!(check(child.clone()).is_ok());
        child.parent = Some(1);
        assert!(check(child.clone()).is_err());
        child.parent = Some(0);
        child.end = 2;
        assert!(check(child).is_err());
        assert!(
            checked_tree("你好", &vec![root; 4097])
                .unwrap_err()
                .contains("4096")
        );
    }
    #[test]
    fn syntax_checks_both_grants_and_revalidates_after_unlocked_callback() {
        use crate::{
            Registry,
            api::{Catalog, PluginInfo, host::Context},
        };
        use std::sync::{Arc, RwLock};

        let mut catalog = Catalog {
            generation: 1,
            plugins: vec![PluginInfo {
                id: "sample".into(),
                enabled: true,
                permissions: vec!["syntax.read".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        let registry = Arc::new(RwLock::new(Arc::new(Registry {
            catalog: Arc::new(catalog.clone()),
            ..Default::default()
        })));
        let shared = registry.clone();
        let mut host = HostContext {
            current: Arc::downgrade(&registry),
            options: Default::default(),
            events: None,
            meta: Context {
                plugin_id: "sample".into(),
                generation: 1,
                workspace: true,
                kind: "command".into(),
                command: "sample.run".into(),
            },
            text: Some(Arc::from("let id = 1")),
            documents: vec![],
            syntax: Some(Arc::new(move |language, text| {
                assert_eq!((language, text), ("plugin:demo", "let id = 1"));
                let mut writer = shared
                    .try_write()
                    .expect("syntax callback held registry lock");
                Arc::make_mut(&mut Arc::make_mut(&mut *writer).catalog).generation += 1;
                Ok(vec![])
            })),
            incoming: false,
            calls: 0,
            traffic: 0,
            https_requests: 0,
            tasks: Arc::default(),
            contexts: Arc::default(),
            secrets: Arc::new(crate::secrets::MemorySecretVault::new()),
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            task_ids: Vec::new(),
            background: false,
            promoted: false,
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        assert!(
            host.syntax_tree("plugin:demo".into(), None, deadline)
                .unwrap_err()
                .contains("editor.read-document")
        );
        catalog.plugins[0]
            .permissions
            .push("editor.read-document".into());
        Arc::make_mut(&mut *registry.write().unwrap()).catalog = Arc::new(catalog);
        host.incoming = true;
        assert!(
            host.syntax_tree("plugin:demo".into(), None, deadline)
                .is_err()
        );
        host.incoming = false;
        assert!(host.syntax_tree("../demo".into(), None, deadline).is_err());
        assert!(
            host.syntax_tree("plugin:demo".into(), None, deadline)
                .unwrap_err()
                .contains("expired")
        );
        assert_eq!(registry.read().unwrap().catalog.generation, 2);
    }
    #[test]
    fn workspace_syntax_is_scoped_to_an_authorized_document_and_language() {
        use crate::{
            Registry,
            api::{
                PluginInfo,
                host::{Context, HostCall},
            },
        };
        use serde_json::json;
        use std::sync::RwLock;
        let mut catalog = Catalog {
            generation: 7,
            workspace_active: true,
            plugins: vec![PluginInfo {
                id: "demo".into(),
                enabled: true,
                permissions: REQUIRED.iter().map(|p| p.to_string()).collect(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let uri = "open-deveco:document-0";
        let payload = json!({"uri":uri,"text":"other","syntax":"plugin:demo"});
        let mut request = Request {
            kind: "extension".into(),
            text: "primary".into(),
            data: json!({"documents":[payload]}),
            ..Default::default()
        };
        assert!(documents(&request, &catalog, "demo").unwrap().is_empty());
        request.kind = "refactor".into();
        request.data["documents"] = json!([payload, payload]);
        assert!(
            documents(&request, &catalog, "demo").is_err(),
            "duplicate URI"
        );
        request.data["documents"] = json!([payload]);
        let permission = catalog.plugins[0].permissions.pop().unwrap();
        assert!(
            documents(&request, &catalog, "demo").is_err(),
            "missing workspace edit grant"
        );
        catalog.plugins[0].permissions.push(permission);
        let docs = documents(&request, &catalog, "demo").unwrap();
        let registry = Arc::new(RwLock::new(Arc::new(Registry {
            catalog: Arc::new(catalog),
            ..Default::default()
        })));
        let mut host = HostContext {
            current: Arc::downgrade(&registry),
            options: Default::default(),
            events: None,
            meta: Context {
                plugin_id: "demo".into(),
                generation: 7,
                workspace: true,
                kind: "refactor".into(),
                command: "demo.update".into(),
            },
            text: Some(Arc::from("primary")),
            documents: docs,
            syntax: Some(Arc::new(|language, text| {
                assert_eq!((language, text), ("plugin:demo", "other"));
                Ok(vec![SyntaxNode {
                    parent: None,
                    start: 0,
                    end: text.len(),
                    kind: "root".into(),
                    field: None,
                }])
            })),
            incoming: false,
            calls: 0,
            traffic: 0,
            https_requests: 0,
            tasks: Arc::default(),
            contexts: Arc::default(),
            secrets: Arc::new(crate::secrets::MemorySecretVault::new()),
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            task_ids: Vec::new(),
            background: false,
            promoted: false,
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        for (language, target) in [
            ("arkts", uri),
            ("plugin:demo", "open-deveco:current"),
            ("plugin:demo", "file:///other"),
        ] {
            assert!(
                host.syntax_tree(language.into(), Some(target), deadline)
                    .is_err()
            );
        }
        host.meta.kind = "command".into();
        assert!(
            host.syntax_tree("plugin:demo".into(), Some(uri), deadline)
                .is_err()
        );
        host.meta.kind = "refactor".into();
        host.calls = super::super::MAX_CALLS;
        let call = || HostCall::DocumentSyntaxTree {
            language: "plugin:demo".into(),
            uri: uri.into(),
        };
        let result = host.call(call(), 64, deadline).unwrap();
        let tree: Vec<SyntaxNode> = serde_json::from_str(&result).unwrap();
        assert_eq!(tree[0].end, 5);
        assert!(
            host.call(call(), 64, deadline)
                .unwrap_err()
                .contains("quota")
        );
    }
}
