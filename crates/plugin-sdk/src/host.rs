//! Synchronous calls back into the host. All calls are scoped to the current
//! invocation. No guest code receives a filesystem, socket or process handle.
//!
//! ```no_run
//! use open_deveco_plugin_sdk::host;
//!
//! fn report() -> Result<(), String> {
//!     let ctx = host::context()?;
//!     let files = host::list_dir("src")?;
//!     host::log(&format!("{} listed {} items", ctx.plugin_id, files.len()))?;
//!     host::emit("files.counted", &files.len())
//! }
//! ```
use crate::api::host::HostCall;
pub use crate::api::host::{Context, DirEntry, HostEvent, Project, ProjectModule, SyntaxNode};
use serde::{Serialize, de::DeserializeOwned};

fn call<T: DeserializeOwned>(request: HostCall) -> Result<T, String> {
    let json = serde_json::to_string(&request).map_err(|e| e.to_string())?;
    let result = invoke(&json)?;
    serde_json::from_str(&result).map_err(|e| format!("Invalid host response: {e}"))
}

#[cfg(all(target_arch = "wasm32", target_env = "p2"))]
fn invoke(json: &str) -> Result<String, String> {
    crate::bindings::host_call_v1(json)
}

#[cfg(not(all(target_arch = "wasm32", target_env = "p2")))]
fn invoke(_: &str) -> Result<String, String> {
    Err("Host calls require an active wasm32-wasip2 invocation".into())
}

/// Get this plugin's identity and the current invocation metadata.
pub fn context() -> Result<Context, String> {
    call(HostCall::Context {})
}

/// Get the loaded project model (`project.read`). This does not read files
/// or grant access to the module directories.
pub fn project() -> Result<Project, String> {
    call(HostCall::Project {})
}

/// Inspect the text of this invocation only. Requires `editor.read-document`
/// and `syntax.read`. Use a built-in language such as `arkts` or a registered
/// grammar such as `plugin:demots`. Nodes use UTF-8 byte offsets, unlike LSP.
///
/// ```no_run
/// use open_deveco_plugin_sdk::{Request, host};
/// fn names(request: &Request) -> Result<Vec<&str>, String> {
///     let tree = host::syntax_tree("arkts")?;
///     Ok(tree.iter().filter(|n| n.field.as_deref() == Some("name"))
///         .filter_map(|n| n.text(&request.text)).collect())
/// }
/// ```
pub fn syntax_tree(language: &str) -> Result<Vec<SyntaxNode>, String> {
    call(HostCall::SyntaxTree {
        language: language.into(),
    })
}

/// Read a second document in the current refactoring snapshot. Supply the
/// exact `syntax` and opaque `uri` from the same `request.data["documents"]`
/// entry. Requires both workspace read and edit approval, `syntax.read` and
/// `editor.read-document`. Paths and arbitrary guest text are never accepted.
pub fn document_syntax_tree(language: &str, uri: &str) -> Result<Vec<SyntaxNode>, String> {
    call(HostCall::DocumentSyntaxTree {
        language: language.into(),
        uri: uri.into(),
    })
}

/// Iterate direct children as (index, node) pairs in document order.
pub fn children(tree: &[SyntaxNode], parent: usize) -> impl Iterator<Item = (usize, &SyntaxNode)> {
    tree.iter()
        .enumerate()
        .skip(parent.saturating_add(1))
        .filter(move |(_, node)| node.parent.is_some_and(|id| id as usize == parent))
}

/// Walk from the immediate parent to the root. Invalid indices stop the walk.
pub fn ancestors(
    tree: &[SyntaxNode],
    mut index: usize,
) -> impl Iterator<Item = (usize, &SyntaxNode)> {
    std::iter::from_fn(move || {
        let parent = tree.get(index)?.parent? as usize;
        if parent >= index {
            return None;
        }
        index = parent;
        Some((index, tree.get(index)?))
    })
}

/// Write a short, single-line diagnostic to the host log. Avoid user data.
pub fn log(message: &str) -> Result<(), String> {
    call(HostCall::Log {
        message: message.into(),
    })
}

/// List the immediate children of an approved directory (`workspace.read`).
pub fn list_dir(path: &str) -> Result<Vec<DirEntry>, String> {
    call(HostCall::ListDir { path: path.into() })
}

/// Read a bounded UTF-8 file under an approved directory (`workspace.read`).
pub fn read_file(path: &str) -> Result<String, String> {
    call(HostCall::ReadFile { path: path.into() })
}

/// Create a new UTF-8 source or resource file (`workspace.write`). The parent
/// directory must exist. Existing files are never overwritten.
pub fn write_file(path: &str, text: &str) -> Result<(), String> {
    call(HostCall::WriteFile {
        path: path.into(),
        text: text.into(),
    })
}

/// Download bytes from an exact HTTPS host (`network.https`). No redirects,
/// credentials, filesystem writes or executable launches are performed.
pub fn download(url: &str) -> Result<Vec<u8>, String> {
    call(HostCall::Download { url: url.into() })
}

/// Fetch a UTF-8 response from an approved HTTPS host (`network.https`).
pub fn get(url: &str) -> Result<String, String> {
    String::from_utf8(download(url)?).map_err(|_| "Expected a UTF-8 response".into())
}

/// Queue a notification with a bounded JSON payload (`host.events`).
/// Success reports that the host accepted the event, not that a subscriber ran.
pub fn emit(topic: &str, data: &impl Serialize) -> Result<(), String> {
    call(HostCall::Emit {
        topic: topic.into(),
        data: serde_json::to_value(data).map_err(|e| e.to_string())?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_helpers_resolve_byte_ranges_and_follow_parent_ids() {
        let node = |parent, start, end| SyntaxNode {
            parent,
            start,
            end,
            field: None,
            kind: "identifier".into(),
        };
        let tree = [
            node(None, 0, 7),
            node(Some(0), 0, 6),
            node(Some(1), 0, 3),
            node(Some(0), 6, 7),
        ];
        assert_eq!(tree[2].text("你好!"), Some("你"));
        assert_eq!(
            children(&tree, 0).map(|(i, _)| i).collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(
            ancestors(&tree, 2).map(|(i, _)| i).collect::<Vec<_>>(),
            [1, 0]
        );
        assert_eq!(ancestors(&tree, usize::MAX).count(), 0);
        assert_eq!(node(None, 0, 2).text("你好!"), None);
    }
}
