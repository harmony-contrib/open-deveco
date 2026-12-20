//! Typed, command-free document requests. No process arguments, local URIs,
//! plugin grants or document keys are part of the companion protocol.
use super::*;
use open_deveco_core::CoreError;

// Keep successful replies compatible with nodes returning plain text.
// Encode known availability errors separately from connection failures.
#[derive(Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum FormatReply {
    Text(String),
    Unsupported { unsupported: LanguageId },
    Missing { missing_formatter: String },
}

impl FormatReply {
    #[cfg(feature = "server")]
    pub(super) fn from_result(result: CoreResult<String>) -> CoreResult<Self> {
        match result {
            Ok(text) => Ok(Self::Text(text)),
            Err(CoreError::UnsupportedFormatting(unsupported)) => {
                Ok(Self::Unsupported { unsupported })
            }
            Err(CoreError::MissingFormatter(tool)) => Ok(Self::Missing {
                missing_formatter: tool.into(),
            }),
            Err(e) => Err(e),
        }
    }

    pub(super) fn result(self) -> CoreResult<String> {
        match self {
            Self::Text(text) => Ok(text),
            Self::Unsupported { unsupported } => Err(CoreError::UnsupportedFormatting(unsupported)),
            Self::Missing { missing_formatter } => {
                let tool = ["rustfmt", "cjfmt", "clang-format"]
                    .into_iter()
                    .find(|&name| name == missing_formatter)
                    .ok_or_else(|| invalid("Unknown companion formatter"))?;
                Err(CoreError::MissingFormatter(tool))
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    pub changes: Vec<Change>,
    pub product: Option<String>,
    pub native: Option<Native>,
    pub query: Query,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    pub file: String,
    // A missing buffer means didClose. The host derives the language from the path.
    pub text: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Native {
    pub languages: Vec<LanguageId>,
    pub reload: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) enum Query {
    WorkspaceSymbols(String),
    Document {
        file: String,
        text: String,
        temporary: bool,
        action: Method,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) enum Method {
    Complete(TextPosition),
    Hover(TextPosition),
    Definition(TextPosition),
    Implementations(TextPosition),
    References(TextPosition, bool),
    Rename(TextPosition, String),
    CodeActions(TextRange),
    SignatureHelp(TextPosition),
    InlayHints(TextRange),
    FoldingRanges,
    DocumentSymbols,
    Highlights(TextPosition),
    LinkedEditing(TextPosition),
    Lenses,
    Format(Option<EditorConfigOptions>),
    OrganizeImports,
    Lint,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Action {
    pub title: String,
    pub kind: Option<String>,
    pub edits: Option<Vec<FileEdit>>,
    pub preferred: bool,
}

pub(super) fn workspace_edit(file_edits: Vec<FileEdit>) -> WorkspaceEdit {
    WorkspaceEdit {
        file_edits,
        snapshot: None,
    }
}

impl From<Action> for CodeAction {
    fn from(action: Action) -> Self {
        Self {
            title: action.title,
            kind: action.kind,
            edit: action.edits.map(workspace_edit),
            is_preferred: action.preferred,
        }
    }
}

/// Every returned location is relative, even inside quick fixes. Fail the
/// entire edit when any one target falls outside the paired workspace.
pub(super) trait Paths {
    fn remap(&mut self, transform: &dyn Fn(&Path) -> CoreResult<PathBuf>) -> CoreResult<()>;
}

macro_rules! with_file {
    ($($ty:ty),*)=>{$(
        impl Paths for $ty {
            fn remap(&mut self,f:&dyn Fn(&Path)->CoreResult<PathBuf>)->CoreResult<()>{
                self.file=f(&self.file)?;
                Ok(())
            }
        }
    )*};
}
with_file!(FileEdit, LocationLink, Diagnostic, WorkspaceSymbol);

impl Paths for Action {
    fn remap(&mut self, f: &dyn Fn(&Path) -> CoreResult<PathBuf>) -> CoreResult<()> {
        self.edits.remap(f)
    }
}

impl<T: Paths> Paths for Option<T> {
    fn remap(&mut self, f: &dyn Fn(&Path) -> CoreResult<PathBuf>) -> CoreResult<()> {
        self.iter_mut().try_for_each(|v| v.remap(f))
    }
}

impl<T: Paths> Paths for Vec<T> {
    fn remap(&mut self, f: &dyn Fn(&Path) -> CoreResult<PathBuf>) -> CoreResult<()> {
        self.iter_mut().try_for_each(|v| v.remap(f))
    }
}

pub(super) fn local_path(root: &Path, path: &Path) -> CoreResult<PathBuf> {
    let relative = path
        .to_str()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| invalid("Invalid LSP target"))?;
    let file = crate::join(root, relative)?;
    if !allowed(root, &file) {
        return Err(invalid("LSP file excluded from synchronization"));
    }
    Ok(file)
}
