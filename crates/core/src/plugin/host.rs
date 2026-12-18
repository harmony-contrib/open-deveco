//! Versioned host-call messages shared by a guest SDK and its embedding host.
//! Authorization, plugin identity and the workspace root always come from the host.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Additional scopes declared by an extension. Paths use forward slashes and
/// name directories relative to the current workspace. Hosts are exact DNS names.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HostOptions {
    pub persistent: bool,
    pub read: Vec<String>,
    pub write: Vec<String>,
    pub hosts: Vec<String>,
}

/// Metadata for the current invocation. Contains no absolute paths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub plugin_id: String,
    pub generation: u64,
    pub workspace: bool,
    pub kind: String,
    pub command: String,
}

/// One visible child of a directory. The name is relative to its parent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
}

/// A notification for the embedding application. The host fills in the sender
/// and generation. Receivers should drop notifications from retired generations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostEvent {
    pub plugin_id: String,
    pub generation: u64,
    pub topic: String,
    pub data: Value,
}

/// Wire payload of the optional `host-call-v1` import. Successful replies
/// encode the method's return type as JSON. Errors use the WIT error arm.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum HostCall {
    Context {},
    Project {},
    SyntaxTree { language: String },
    DocumentSyntaxTree { language: String, uri: String },
    Log { message: String },
    ListDir { path: String },
    ReadFile { path: String },
    WriteFile { path: String, text: String },
    Download { url: String },
    Emit { topic: String, data: Value },
}

/// A named syntax node in the current document. The root has no parent.
/// Every other parent indexes an earlier element in the same snapshot.
/// Ranges are UTF-8 byte offsets with an exclusive end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxNode {
    pub parent: Option<u32>,
    pub kind: String,
    pub field: Option<String>,
    pub start: usize,
    pub end: usize,
}

impl SyntaxNode {
    /// Slice the original request's text, without copying it into every node.
    pub fn text<'a>(&self, source: &'a str) -> Option<&'a str> {
        source.get(self.start..self.end)
    }
}

/// An in-memory project summary. Roots, paths, toolchain settings and signing
/// configuration are deliberately absent from the cross-boundary type.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub bundle_name: Option<String>,
    pub modules: Vec<ProjectModule>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectModule {
    pub name: String,
    pub kind: String,
    pub targets: Vec<String>,
    pub abilities: Vec<String>,
    pub device_types: Vec<String>,
    pub compile_sdk_version: Option<String>,
    pub compatible_sdk_version: Option<String>,
}

#[cfg(feature = "ide")]
impl From<&crate::ProjectInfo> for Project {
    fn from(project: &crate::ProjectInfo) -> Self {
        use crate::ModuleKind;
        Self {
            name: project.name.clone(),
            bundle_name: project.bundle_name.clone(),
            modules: project
                .modules
                .iter()
                .map(|m| {
                    // The plugin ABI exposes one SDK pair per module.
                    let product = project
                        .products
                        .iter()
                        .find(|p| m.targets.iter().any(|t| t.applies_to(&p.name)));
                    ProjectModule {
                        name: m.name.clone(),
                        kind: match m.kind {
                            ModuleKind::Entry => "entry",
                            ModuleKind::Feature => "feature",
                            ModuleKind::Har => "har",
                            ModuleKind::Hsp => "hsp",
                        }
                        .into(),
                        targets: m.targets.iter().map(|t| t.name.clone()).collect(),
                        abilities: m.abilities.clone(),
                        device_types: m.device_types.clone(),
                        compile_sdk_version: product.and_then(|p| p.compile_sdk_version.clone()),
                        compatible_sdk_version: product
                            .and_then(|p| p.compatible_sdk_version.clone()),
                    }
                })
                .collect(),
        }
    }
}
