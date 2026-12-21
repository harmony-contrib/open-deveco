//! Keep the complete in-process language service alive across pairing.
//! Only native document queries from the paired project use the node's
//! sidecars. Plugin requests and host-owned snapshot checks stay local.
mod protocol;
#[cfg(feature = "server")]
mod server;
mod state;
#[cfg(feature = "server")]
pub(crate) use server::handle;
#[cfg(test)]
mod tests;

use crate::{Client, Connection, invalid};
use open_deveco_core::{
    ApiMigrationReport, ApiMigrationRequest, BreadcrumbSymbol, CodeAction, CodeLens,
    CompletionItem, CoreResult, Diagnostic, DocumentHighlight, EditorConfigOptions, FileEdit,
    FoldingRange, HoverInfo, InlayHint, LanguageBuildReport, LanguageBuildRequest, LanguageId,
    LinkedEditingRanges, LintChange, LintFormat, LocationLink, LspService, OutlineSymbol,
    ResourceEntry, SignatureHelp, StructureSymbol, TaskContext, TextEdit, TextPosition, TextRange,
    ToolchainSettings, WorkspaceEdit, WorkspaceSymbol, cpp, kit, source::*,
};
use protocol::{Action, Change, Method, Native, Paths, Query, Request, local_path, workspace_edit};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
pub(crate) use state::LspState;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

// Lexical only on the UI thread. The worker also validates each existing
// filesystem prefix with the same path checks as project synchronization.
fn allowed(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    !relative.as_os_str().is_empty()
        && relative.components().all(|part| {
            let std::path::Component::Normal(value) = part else {
                return false;
            };
            value
                .to_str()
                .is_some_and(|name| !crate::sync::excluded(&name.to_ascii_lowercase()))
        })
}

impl Client {
    fn lsp_peer(&self) -> Option<Arc<Connection>> {
        self.connection().ok().filter(|c| self.lsp.paired(&c.root))
    }

    fn document_peer(&self, file: &Path) -> Option<Arc<Connection>> {
        LanguageId::builtin(file)?;
        self.lsp_peer().filter(|c| allowed(&c.root, file))
    }

    fn query<T: DeserializeOwned>(
        &self,
        peer: &Arc<Connection>,
        path: &Path,
        content: &str,
        action: Method,
    ) -> CoreResult<T> {
        let query = Query::Document {
            file: peer.relative(path)?,
            text: content.to_owned(),
            temporary: false,
            action,
        };
        self.lsp.request(self, peer, Some(path), query)
    }

    fn formatted(
        &self,
        peer: &Arc<Connection>,
        path: &Path,
        content: &str,
        action: Method,
    ) -> CoreResult<String> {
        self.query::<protocol::FormatReply>(peer, path, content, action)?
            .result()
    }

    fn located<T: DeserializeOwned + Paths>(
        &self,
        peer: &Arc<Connection>,
        path: &Path,
        content: &str,
        action: Method,
    ) -> CoreResult<T> {
        let mut reply: T = self.query(peer, path, content, action)?;
        reply.remap(&|p| local_path(&peer.root, p))?;
        Ok(reply)
    }
}

// No wire representations for local AST, plugin, or project-file operations.
macro_rules! local {
    ($(fn $name:ident($($arg:ident:$ty:ty),*) $(-> $result:ty)?;)+)=>{
        $(fn $name(&self,$($arg:$ty),*) $(-> $result)? {
            self.local_lsp.$name($($arg),*)
        })+
    }
}

macro_rules! documents {
    ($(fn $name:ident($($arg:ident:$ty:ty),*) -> $result:ty => $route:ident($action:expr);)+)=>{
        $(fn $name(&self,path:&Path,content:&str,$($arg:$ty),*) -> CoreResult<$result> {
            if let Some(peer)=self.document_peer(path){
                self.$route(&peer,path,content,$action)
            }else{
                self.local_lsp.$name(path,content,$($arg),*)
            }
        })+
    }
}

impl LspService for Client {
    fn name(&self) -> &'static str {
        if self.lsp_peer().is_some() {
            "companion-lsp"
        } else {
            self.local_lsp.name()
        }
    }

    fn configure_workspace(&self, root: &Path, tools: &ToolchainSettings) {
        self.local_lsp.configure_workspace(root, tools);
        self.lsp.update(|state| state.select(root));
    }

    fn set_workspace_product(&self, root: &Path, product: &str) {
        self.local_lsp.set_workspace_product(root, product);
        self.lsp.update(|state| {
            if state.current(root) {
                state.product = Some(product.to_owned())
            }
        });
    }

    fn prepare_native(&self, root: &Path, languages: &[LanguageId], reload_cpp: bool) {
        self.local_lsp.prepare_native(root, languages, reload_cpp);
        self.lsp.update(|state| {
            if state.current(root) {
                state.native = Some(Arc::new(Native {
                    languages: languages.to_vec(),
                    reload: reload_cpp,
                }));
            }
        });
    }

    fn open_document(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()> {
        self.local_lsp.open_document(path, language, content)?;
        self.lsp.update(|b| b.edit(path, content));
        Ok(())
    }

    fn change_document(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()> {
        self.local_lsp.change_document(path, language, content)?;
        self.lsp.update(|b| b.edit(path, content));
        Ok(())
    }

    fn close_document(&self, path: &Path) -> CoreResult<()> {
        self.local_lsp.close_document(path)?;
        self.lsp.update(|b| b.close(path));
        Ok(())
    }

    fn shutdown(&self) -> CoreResult<()> {
        self.lsp.update(|b| *b = Default::default());
        self.local_lsp.shutdown()
    }

    documents! {
        fn complete(pos: TextPosition) -> Vec<CompletionItem> => query(Method::Complete(pos));
        fn hover(pos: TextPosition) -> Option<HoverInfo> => query(Method::Hover(pos));
        fn goto_definition(pos: TextPosition) -> Option<LocationLink> => located(Method::Definition(pos));
        fn implementations(pos: TextPosition) -> Vec<LocationLink> => located(Method::Implementations(pos));
        fn references(pos: TextPosition, include: bool) -> Vec<LocationLink> => located(Method::References(pos, include));
        fn lint_document() -> Vec<Diagnostic> => located(Method::Lint);
        fn signature_help(pos: TextPosition) -> Option<SignatureHelp> => query(Method::SignatureHelp(pos));
        fn inlay_hints(range: TextRange) -> Vec<InlayHint> => query(Method::InlayHints(range));
        fn document_symbols() -> Vec<OutlineSymbol> => query(Method::DocumentSymbols);
        fn code_lenses() -> Vec<CodeLens> => query(Method::Lenses);
        fn folding_ranges() -> Vec<FoldingRange> => query(Method::FoldingRanges);
        fn format_document() -> String => formatted(Method::Format(None));
        fn format_document_with_options(options: &EditorConfigOptions) -> String => formatted(Method::Format(Some(options.clone())));
        fn organize_imports() -> String => query(Method::OrganizeImports);
    }

    fn rename(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
        new_name: &str,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        let Some(peer) = self.document_peer(path) else {
            return self.local_lsp.rename(path, text, pos, new_name);
        };
        let edits: Option<Vec<FileEdit>> =
            self.located(&peer, path, text, Method::Rename(pos, new_name.to_owned()))?;
        Ok(edits.map(workspace_edit))
    }

    fn code_actions(
        &self,
        path: &Path,
        text: &str,
        range: TextRange,
    ) -> CoreResult<Vec<CodeAction>> {
        let Some(peer) = self.document_peer(path) else {
            return self.local_lsp.code_actions(path, text, range);
        };
        let actions: Vec<Action> = self.located(&peer, path, text, Method::CodeActions(range))?;
        Ok(actions.into_iter().map(CodeAction::from).collect())
    }

    fn document_highlight(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
        cancel: &AtomicBool,
    ) -> CoreResult<Vec<DocumentHighlight>> {
        let Some(peer) = self.document_peer(path) else {
            return self.local_lsp.document_highlight(path, text, pos, cancel);
        };
        if cancel.load(Ordering::Acquire) {
            return Ok(vec![]);
        }
        let result = self.query(&peer, path, text, Method::Highlights(pos));
        if cancel.load(Ordering::Acquire) {
            Ok(vec![])
        } else {
            result
        }
    }

    fn linked_editing_ranges(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
        cancel: &AtomicBool,
    ) -> CoreResult<LinkedEditingRanges> {
        let Some(peer) = self.document_peer(path) else {
            return self
                .local_lsp
                .linked_editing_ranges(path, text, pos, cancel);
        };
        if cancel.load(Ordering::Acquire) {
            return Ok(Default::default());
        }
        let result = self.query(&peer, path, text, Method::LinkedEditing(pos));
        if cancel.load(Ordering::Acquire) {
            Ok(Default::default())
        } else {
            result
        }
    }

    fn workspace_symbols(&self, query: &str) -> CoreResult<Vec<WorkspaceSymbol>> {
        let mut local = self.local_lsp.workspace_symbols(query)?;
        if let Some(peer) = self.lsp_peer() {
            let mut remote: Vec<WorkspaceSymbol> =
                self.lsp
                    .request(self, &peer, None, Query::WorkspaceSymbols(query.to_owned()))?;
            remote.remap(&|p| local_path(&peer.root, p))?;
            let mut seen = local
                .iter()
                .map(|s| (s.file.clone(), s.name.clone(), s.range))
                .collect::<std::collections::HashSet<_>>();
            local.extend(
                remote
                    .into_iter()
                    .filter(|s| seen.insert((s.file.clone(), s.name.clone(), s.range))),
            );
        }
        Ok(local)
    }

    local! {
        fn preview_move(from: &Path, to: &Path) -> CoreResult<SourcePlan>;
        fn ark_refactor(file: &Path, text: &str, range: TextRange, action: ArkAction, name: &str) -> CoreResult<SourcePlan>;
        fn goto_implementation(path: &Path, text: &str, pos: TextPosition) -> CoreResult<Vec<SymbolSite>>;
        fn goto_type_definition(path: &Path, text: &str, pos: TextPosition) -> CoreResult<Vec<SymbolSite>>;
        fn goto_super_method(path: &Path, text: &str, pos: TextPosition) -> CoreResult<Vec<SymbolSite>>;
        fn prepare_type_hierarchy(path: &Path, text: &str, pos: TextPosition) -> CoreResult<Vec<SymbolSite>>;
        fn prepare_call_hierarchy(path: &Path, text: &str, pos: TextPosition) -> CoreResult<Vec<SymbolSite>>;
        fn incoming_calls(site: &SymbolSite) -> CoreResult<Vec<SymbolSite>>;
        fn outgoing_calls(site: &SymbolSite) -> CoreResult<Vec<SymbolSite>>;
        fn type_hierarchy(site: &SymbolSite, supertypes: bool) -> CoreResult<Vec<SymbolSite>>;
        fn api_reference(query: &str) -> CoreResult<Vec<ApiEntry>>;
        fn api_reference_for(query: &str, sdk: Option<&Path>, api: Option<u32>) -> CoreResult<Option<Vec<ApiEntry>>>;
        fn export_docs(req: &DocExport, job: &mut LanguageBuildRequest<'_>) -> CoreResult<LanguageBuildReport>;
        fn cpp_language() -> Option<&dyn cpp::CppLanguage>;
        fn selection_ranges(path: &Path, content: &str, pos: TextPosition) -> CoreResult<Vec<TextRange>>;
        fn breadcrumbs(path: &Path, content: &str) -> CoreResult<Vec<BreadcrumbSymbol>>;
        fn structure_symbols(path: &Path, content: &str) -> CoreResult<Vec<StructureSymbol>>;
        fn format_snapshot(path: &Path, content: &str) -> CoreResult<String>;
        fn generate_interfaces(file: &Path, job: &mut LanguageBuildRequest<'_>) -> CoreResult<LanguageBuildReport>;
        fn kit_metadata(items: &mut kit::KitCatalog);
        fn kit_code(target: &kit::KitTarget, snippet: &kit::KitSnippet, plan: &mut kit::KitPlan) -> CoreResult<()>;
        fn spell_check_document(path: &Path, content: &str, words: &[String]) -> CoreResult<Vec<Diagnostic>>;
        fn api_versions() -> Vec<(u32, String)>;
        fn api_migration(request: &ApiMigrationRequest, cancel: &AtomicBool) -> CoreResult<ApiMigrationReport>;
        fn lint_workspace(root: &Path) -> CoreResult<Vec<Diagnostic>>;
        fn lint_workspace_with_progress(root: &Path, task: &TaskContext) -> CoreResult<Vec<Diagnostic>>;
        fn lint_changes(root: &Path, changes: &[LintChange]) -> CoreResult<Vec<Diagnostic>>;
        fn lint_changes_with_progress(root: &Path, changes: &[LintChange], task: &TaskContext) -> CoreResult<Vec<Diagnostic>>;
        fn fix_document(path: &Path, content: &str) -> CoreResult<Vec<TextEdit>>;
        fn generate_lint_config(root: &Path) -> CoreResult<PathBuf>;
        fn export_lint(root: &Path, rows: &[Diagnostic], format: LintFormat) -> CoreResult<String>;
        fn import_sarif(root: &Path, text: &str) -> CoreResult<Vec<Diagnostic>>;
        fn set_workspace_files(root: &Path, paths: Vec<PathBuf>);
        fn index_workspace() -> CoreResult<usize>;
        fn index_workspace_with_progress(task: &TaskContext) -> CoreResult<usize>;
        fn refactor(path: &Path, content: &str, provider: &str, range: TextRange, parameter: &str) -> CoreResult<WorkspaceEdit>;
        fn validate_workspace_edit(edit: &WorkspaceEdit) -> CoreResult<()>;
        fn update_resource_index(entries: Vec<ResourceEntry>);
    }
}
