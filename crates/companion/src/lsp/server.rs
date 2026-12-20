use super::*;
use serde_json::Value;

pub(crate) fn handle(node: &crate::Node, args: Value) -> CoreResult<Value> {
    dispatch(
        &node.root,
        node.services.lsp.as_ref(),
        serde_json::from_value(args).map_err(invalid)?,
    )
}

fn encode<T: Serialize>(value: T) -> CoreResult<Value> {
    serde_json::to_value(value).map_err(invalid)
}

fn located<T: Serialize + Paths>(root: &Path, mut value: T) -> CoreResult<Value> {
    value.remap(&|path| {
        if !allowed(root, path) {
            return Err(invalid("LSP result outside the project mirror"));
        }
        Ok(PathBuf::from(crate::relative(root, path)?))
    })?;
    encode(value)
}

fn file(root: &Path, relative: &str) -> CoreResult<(PathBuf, LanguageId)> {
    let path = local_path(root, Path::new(relative))?;
    let language =
        LanguageId::builtin(&path).ok_or_else(|| invalid("Unsupported companion document"))?;
    Ok((path, language))
}

fn edits(edit: WorkspaceEdit) -> CoreResult<Vec<FileEdit>> {
    if edit.snapshot.is_some() {
        // A locally validated grant is bound to one host and one catalog.
        return Err(invalid("A plugin edit cannot leave its host"));
    }
    Ok(edit.file_edits)
}

fn action(item: CodeAction) -> CoreResult<Action> {
    Ok(Action {
        title: item.title,
        kind: item.kind,
        edits: item.edit.map(edits).transpose()?,
        preferred: item.is_preferred,
    })
}

pub(super) fn dispatch(
    root: &Path,
    service: &dyn LspService,
    request: Request,
) -> CoreResult<Value> {
    // Validate the complete batch before mutating even an in-memory document.
    let changes = request
        .changes
        .into_iter()
        .map(|c| {
            let (path, language) = file(root, &c.file)?;
            Ok((path, language, c.text))
        })
        .collect::<CoreResult<Vec<_>>>()?;
    let focus = match &request.query {
        Query::Document { file: name, .. } => Some(file(root, name)?),
        Query::WorkspaceSymbols(_) => None,
    };
    if let Some(product) = request.product {
        if product.len() > 256 || product.chars().any(char::is_control) {
            return Err(invalid("Invalid workspace product"));
        }
        service.set_workspace_product(root, &product);
    }
    if let Some(native) = request.native {
        service.prepare_native(root, &native.languages, native.reload);
    }
    for (path, lang, text) in changes {
        if let Some(text) = text {
            service.change_document(&path, lang, &text)?;
        } else {
            service.close_document(&path)?;
        }
    }
    match request.query {
        Query::WorkspaceSymbols(query) => {
            let mut symbols = service.workspace_symbols(&query)?;
            symbols.retain(|s| allowed(root, &s.file));
            located(root, symbols)
        }
        Query::Document {
            text,
            temporary,
            action,
            ..
        } => {
            let (path, language) = focus.ok_or_else(|| invalid("Missing document path"))?;
            service.open_document(&path, language, &text)?;
            let answer = document(root, service, &path, &text, action);
            if temporary {
                service.close_document(&path)?
            }
            answer
        }
    }
}

fn document(
    root: &Path,
    lsp: &dyn LspService,
    path: &Path,
    text: &str,
    method: Method,
) -> CoreResult<Value> {
    let cancel = AtomicBool::new(false);
    let links = |mut links: Vec<LocationLink>| {
        // The SDK on the server is not a browsable directory on the client.
        links.retain(|link| allowed(root, &link.file));
        located(root, links)
    };
    match method {
        Method::Complete(pos) => encode(lsp.complete(path, text, pos)?),
        Method::Hover(pos) => encode(lsp.hover(path, text, pos)?),
        Method::Definition(pos) => located(
            root,
            lsp.goto_definition(path, text, pos)?
                .filter(|link| allowed(root, &link.file)),
        ),
        Method::Implementations(pos) => links(lsp.implementations(path, text, pos)?),
        Method::References(pos, include) => links(lsp.references(path, text, pos, include)?),
        Method::Rename(pos, new_name) => located(
            root,
            lsp.rename(path, text, pos, &new_name)?
                .map(edits)
                .transpose()?,
        ),
        Method::CodeActions(range) => located(
            root,
            lsp.code_actions(path, text, range)?
                .into_iter()
                .map(action)
                .collect::<CoreResult<Vec<_>>>()?,
        ),
        Method::SignatureHelp(pos) => encode(lsp.signature_help(path, text, pos)?),
        Method::InlayHints(range) => encode(lsp.inlay_hints(path, text, range)?),
        Method::FoldingRanges => encode(lsp.folding_ranges(path, text)?),
        Method::DocumentSymbols => encode(lsp.document_symbols(path, text)?),
        Method::Highlights(pos) => encode(lsp.document_highlight(path, text, pos, &cancel)?),
        Method::LinkedEditing(pos) => encode(lsp.linked_editing_ranges(path, text, pos, &cancel)?),
        Method::Lenses => encode(lsp.code_lenses(path, text)?),
        Method::Format(options) => {
            let result = match options {
                Some(options) => lsp.format_document_with_options(path, text, &options),
                None => lsp.format_document(path, text),
            };
            encode(protocol::FormatReply::from_result(result)?)
        }
        Method::OrganizeImports => encode(lsp.organize_imports(path, text)?),
        Method::Lint => located(root, lsp.lint_document(path, text)?),
    }
}
