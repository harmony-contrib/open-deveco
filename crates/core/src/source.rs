//! Portable editor commands and checked source transformations.
use crate::{
    FileEdit, LocationLink, ResourceEdit, TextEdit, TextPosition, TextRange, WorkspaceEdit,
};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArkAction {
    Builder,
    Component,
    Resource,
    Variable,
    Constant,
    Method,
    Interface,
    TypeAlias,
    Constructor,
    Getter,
    Setter,
    Accessors,
    Implement,
    Export,
    Override,
    Surround,
    Inline,
    SafeDelete,
    ChangeSignature,
    MoveSymbol,
    /// Wrap the selected ArkUI component or statement with a container.
    WrapWith,
    /// Remove the nearest ArkUI wrapper around the selected component.
    RemoveWrap,
    /// Insert an ArkTSDoc comment for the declaration at the caret.
    ArkTsDoc,
    /// Introduce a parameter object for the selected method parameters.
    IntroduceParameterObject,
    /// Apply the ArkTS Code Linter code style fixes to the whole buffer.
    ApplyCodeStyle,
    /// Extract a literal into a resource element file with explicit kind and qualifier.
    CreateResource,
}

/// Host-supplied signature or inherited member. The key is round-tripped
/// to ark_refactor, where the declaration is resolved and checked again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefactorOption {
    pub key: String,
    pub group: String,
    pub label: String,
    pub field: bool,
}

/// Request for Refactor -> Create Resource...
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceSpec {
    pub name: String,
    /// `string`, `color` or `float`; empty infers the kind from the literal.
    pub kind: String,
    /// Resource qualifier directory (`base`, `dark`, `en_US`, ...).
    pub qualifier: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceChange {
    pub path: PathBuf,
    /// None means a new file. An existing file must still match this text.
    pub before: Option<String>,
    pub after: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourcePlan {
    pub changes: Vec<SourceChange>,
    /// All change paths refer to the workspace before this rename.
    pub rename: Option<(PathBuf, PathBuf)>,
    /// Resolve this request via ProjectService before displaying the preview.
    pub resource: Option<ResourceEdit>,
}

impl SourcePlan {
    /// Whole-document replacements, including newly created destinations.
    pub fn workspace_edit(&self) -> WorkspaceEdit {
        let file_edits = self
            .changes
            .iter()
            .map(|change| {
                let text = change.before.as_deref().unwrap_or_default();
                let end = TextPosition {
                    line: text.bytes().filter(|b| *b == b'\n').count() as u32,
                    column: text
                        .rsplit('\n')
                        .next()
                        .unwrap_or_default()
                        .encode_utf16()
                        .count() as u32,
                };
                FileEdit {
                    file: change.path.clone(),
                    edits: vec![TextEdit {
                        range: TextRange {
                            start: TextPosition::default(),
                            end,
                        },
                        new_text: change.after.clone(),
                    }],
                }
            })
            .collect();
        WorkspaceEdit {
            file_edits,
            snapshot: None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hierarchy {
    Callers,
    Callees,
    Supertypes,
    Subtypes,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolSite {
    pub label: String,
    pub location: LocationLink,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiEntry {
    pub site: SymbolSite,
    pub module: String,
    pub signature: String,
    pub summary: String,
    pub since: String,
    pub permission: String,
    pub syscap: String,
    pub atomicservice: bool,
    pub form: bool,
    pub crossplatform: bool,
    /// Empty unless the declaration is marked `@deprecated`.
    pub deprecated: String,
    pub parameters: Vec<(String, String)>,
    pub example: String,
}

impl ApiEntry {
    /// 官方 HarmonyOS 参考文档链接。模块名先归一化为 `js-apis-*` 路径段。
    pub fn official_docs_url(&self) -> String {
        let module = self
            .module
            .rsplit_once(" / ")
            .map_or(self.module.as_str(), |(_, name)| name);
        let tail = module
            .strip_prefix("@ohos.")
            .or_else(|| module.strip_prefix("@kit."))
            .unwrap_or_else(|| module.trim_start_matches('@'));
        let slug: String = tail
            .chars()
            .map(|c| match c {
                '.' | '/' | ' ' => '-',
                c => c.to_ascii_lowercase(),
            })
            .collect();
        format!("https://developer.huawei.com/consumer/cn/doc/harmonyos-references/js-apis-{slug}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocFormat {
    ArkTsDoc,
    Markdown,
    Html,
}

#[derive(Clone, Debug)]
pub struct DocExport {
    pub input: PathBuf,
    pub output: PathBuf,
    pub excludes: Vec<PathBuf>,
    pub format: DocFormat,
}
