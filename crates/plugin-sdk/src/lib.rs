//! Rust guest SDK for Open-DevEco extensions.
//!
//! Build a `cdylib` with `cargo build --target wasm32-wasip2 --release`
//! and place its component next to `extension.toml`. Register the same
//! command ID and request `editor.read-selection` and
//! `editor.replace-selection` in the manifest.
//!
//! ```
//! use open_deveco_plugin_sdk::{Extension, Request, Response, register_extension};
//!
//! struct Uppercase;
//! impl Extension for Uppercase {
//!     fn command(request: Request) -> Result<Response, String> {
//!         match request.command.as_str() {
//!             "example.tools.uppercase" => Ok(Response {
//!                 replace_selection: Some(request.selection.to_uppercase()),
//!                 ..Response::default()
//!             }),
//!             _ => Err("Unknown command".into()),
//!         }
//!     }
//! }
//! register_extension!(Uppercase);
//! ```
//!
//! By default each invocation runs in a fresh instance. The host passes only the
//! authorized context and applies any returned edit after revalidation.
//! Use [`host`] for scoped services and [`Storage`] for durable state.

pub mod host;
pub mod mock;
pub mod psi;
pub use mock::{MockGuard, MockHost, MockHttpRequest, MockInvocation};
pub use open_deveco_core::plugin::{
    CoverageBranch, CoverageCount, CoverageFile, CoverageFunction, CoverageLine, CoverageSummary,
    refactor, ui, vcs, webview,
};
pub use psi::{PsiEdit, PsiEditor};
mod language;
mod panel;
mod storage;
pub use storage::{Secrets, Storage};

pub use language::{
    CURRENT_DOCUMENT, CodeAction, CodeActionCommand, Completion, Diagnostic, DocumentSymbol,
    FoldingRange, InlayHint, Location, Parameter, Position, Range, SemanticToken, Severity,
    Signature, SignatureHelp, TextEdit, WorkspaceDocument, WorkspaceEdit,
};
pub use open_deveco_core::plugin as api;
pub use open_deveco_core::plugin::host::{HttpMethod, HttpResponse, NotificationAction};
pub use open_deveco_core::plugin::point::code_insight;
pub use open_deveco_core::plugin::ui::{
    AnnotationLocation, BadgeTone, BannerSeverity, EditorBannerAction, EditorBannerConfig,
    EditorBannerInput, EditorBannerItem, EditorBannerOutput, PanelV2, RichAnnotation,
    StatusBarAlignment, StatusBarTone, StatusBarWidgetConfig, StatusBarWidgetInput,
    StatusBarWidgetOutput, ToolWindowAnchor, ToolWindowBadge, ToolWindowConfig,
    ToolWindowHeaderAction, ToolWindowInput, ToolWindowUpdate, UnderlineStyle,
    VirtualTextPlacement,
};
pub use open_deveco_core::plugin::{
    API_VERSION, Annotation, ChangeKind, Request, Response, TestCase, TestRequest, TestStatus,
    ToolReport, VcsChange,
};
pub use panel::Panel;
pub use serde_json::{Value, json};

/// Implement the hooks declared in the extension manifest. Language hook
/// positions use zero-based UTF-16 offsets, as in LSP. For additional
/// protocols implement [`Extension::provider`] with a custom JSON payload.
pub trait Extension {
    /// Override this hook to persist data across fresh Wasm instances.
    /// Delegate other requests to `Self::invoke(request)` for normal routing.
    ///
    /// ```
    /// use open_deveco_plugin_sdk::{Extension, Storage, Request, Response};
    /// struct Counter;
    /// impl Extension for Counter {
    ///     fn invoke_with_storage(request: Request, storage:&mut Storage) -> Result<Response,String> {
    ///         if request.kind == "command" && request.command == "demo.count" {
    ///             let n = storage.get::<u64>("count")?.unwrap_or_default() + 1;
    ///             storage.set("count", n)?;
    ///             Ok(Response { message:Some(n.to_string()), ..Default::default() })
    ///         } else {
    ///             Self::invoke(request)
    ///         }
    ///     }
    /// }
    /// ```
    fn invoke_with_storage(request: Request, _storage: &mut Storage) -> Result<Response, String> {
        Self::invoke(request)
    }

    /// Return a declarative plan against immutable document snapshots.
    /// The host revalidates the plan before preview and again before apply.
    fn refactor(_request: Request, _input: refactor::Input) -> Result<refactor::Plan, String> {
        Err("No refactoring handler".into())
    }

    /// Delegate the original, user-selected action to the host by default.
    fn vcs(_request: Request, _input: vcs::Request) -> Result<vcs::Response, String> {
        Ok(vcs::Response::DelegateGit)
    }

    /// Dispatch a host request. Normally the default routing is sufficient.
    fn invoke(mut request: Request) -> Result<Response, String> {
        match request.kind.as_str() {
            "command" => Self::command(request),
            "refactor" => {
                let input =
                    serde_json::from_value(request.data.take()).map_err(|e| e.to_string())?;
                data(Self::refactor(request, input)?)
            }
            "extension" if request.data["point"] == "vcs.provider" => {
                let input = serde_json::from_value(request.data["input"].take())
                    .map_err(|e| e.to_string())?;
                data(Self::vcs(request, input)?)
            }
            "editor" => Self::editor(request),
            "serviceResult" => Self::service_result(request),
            "extension"
                if matches!(
                    request.data["point"].as_str(),
                    Some("ide.events" | "plugin.events")
                ) =>
            {
                Self::event(request)
            }
            "extension" if request.data["point"] == "ui.editorAnnotations" => {
                data(json!({ "annotations": Self::rich_annotations(request)? }))
            }
            "extension" if request.data["point"] == "ui.statusBarWidget" => {
                let input = serde_json::from_value(request.data.take())
                    .map_err(|e| format!("Invalid status bar widget input: {e}"))?;
                data(Self::status_bar_widget(request, input)?)
            }
            "extension" if request.data["point"] == "ui.editorBanner" => {
                let input = serde_json::from_value(request.data.take())
                    .map_err(|e| format!("Invalid editor banner input: {e}"))?;
                data(Self::editor_banner(request, input)?)
            }
            "extension" if request.data["point"] == "ui.toolWindow" => {
                let input = serde_json::from_value(request.data.take())
                    .map_err(|e| format!("Invalid tool window input: {e}"))?;
                data(Self::tool_window(request, input)?)
            }
            "completion" => data(Self::completion(request)?),
            "completionResolve" => {
                let item = serde_json::from_value(request.data.take())
                    .map_err(|e| format!("Invalid completion item: {e}"))?;
                data(Self::resolve_completion(request, item)?)
            }
            "diagnostics" => data(Self::diagnostics(request)?),
            "hover" => data(json!({ "contents": Self::hover(request)? })),
            "format" => data(Self::format(request)?),
            "definition" => {
                let docs = language::workspace_documents(&mut request)?;
                data(Self::workspace_definition(request, docs)?)
            }
            "references" => {
                let include = request.data["context"]["includeDeclaration"]
                    .as_bool()
                    .unwrap_or(false);
                let docs = language::workspace_documents(&mut request)?;
                data(Self::workspace_references(request, include, docs)?)
            }
            "rename" => {
                let name = request.data["newName"]
                    .as_str()
                    .ok_or("Missing newName")?
                    .to_owned();
                let docs = language::workspace_documents(&mut request)?;
                data(Self::workspace_rename(request, name, docs)?)
            }
            "codeAction" => {
                let range = language::request_range(&request)?;
                let docs = language::workspace_documents(&mut request)?;
                data(Self::workspace_code_actions(request, range, docs)?)
            }
            "codeActionResolve" => data(Self::resolve_code_action(request)?),
            "signatureHelp" => data(Self::signature_help(request)?),
            "inlayHint" => {
                let range = language::request_range(&request)?;
                data(Self::inlay_hints(request, range)?)
            }
            "foldingRange" => data(Self::folding_ranges(request)?),
            "semanticTokens" => data(Self::semantic_tokens(request)?),
            "documentSymbol" => data(Self::document_symbols(request)?),
            _ => Self::provider(request),
        }
    }

    /// Render a ui.editor contribution. Replace text only on a writable submit.
    fn editor(request: Request) -> Result<Response, String> {
        Err(format!("Unknown editor: {}", request.command))
    }

    /// Return up to 256 lenses, gutter markers or decorations. Coordinates
    /// are zero-based UTF-16. A command must belong to this plugin.
    fn annotations(_request: Request) -> Result<Vec<Annotation>, String> {
        Ok(Vec::new())
    }

    /// Extended `ui.editorAnnotations` hook supporting custom SVG/Lucide gutter icons,
    /// Markdown hover tooltips, inline rich styles, and virtual ghost text.
    fn rich_annotations(request: Request) -> Result<Vec<RichAnnotation>, String> {
        Ok(Self::annotations(request)?
            .into_iter()
            .map(RichAnnotation::from)
            .collect())
    }

    /// Render or refresh a live `ui.statusBarWidget` contribution.
    fn status_bar_widget(
        request: Request,
        _input: StatusBarWidgetInput,
    ) -> Result<StatusBarWidgetOutput, String> {
        let _ = request;
        Ok(StatusBarWidgetOutput::default())
    }

    /// Contribute top-of-editor banners for matching files (`ui.editorBanner`).
    fn editor_banner(
        request: Request,
        _input: EditorBannerInput,
    ) -> Result<EditorBannerOutput, String> {
        let _ = request;
        Ok(EditorBannerOutput::default())
    }

    /// Refresh an executable `ui.toolWindow` contribution's title, badge or body.
    fn tool_window(_request: Request, _input: ToolWindowInput) -> Result<ToolWindowUpdate, String> {
        Ok(ToolWindowUpdate::default())
    }

    /// React to subscribed IDE or plugin events. Event replies cannot edit.
    fn event(_request: Request) -> Result<Response, String> {
        Ok(Response::default())
    }

    /// Resume a request after a single approved service call. The provider's
    /// return value is in request.data["result"].
    fn service_result(_request: Request) -> Result<Response, String> {
        Err("Unhandled plugin service response".into())
    }

    /// Execute a command identified by [`Request::command`].
    fn command(request: Request) -> Result<Response, String> {
        Err(format!("Unknown command: {}", request.command))
    }

    /// Propose completion items at the request position.
    fn completion(_request: Request) -> Result<Vec<Completion>, String> {
        Ok(Vec::new())
    }

    /// Resolve additional details/edits for a plugin-contributed completion item.
    fn resolve_completion(_request: Request, item: Completion) -> Result<Completion, String> {
        Ok(item)
    }

    /// Report diagnostics in the supplied document snapshot.
    fn diagnostics(_request: Request) -> Result<Vec<Diagnostic>, String> {
        Ok(Vec::new())
    }

    /// Return hover text for the supplied position.
    fn hover(_request: Request) -> Result<String, String> {
        Ok(String::new())
    }

    /// Return the entire formatted document.
    fn format(request: Request) -> Result<String, String> {
        Ok(request.text)
    }

    /// Locate the definition of a symbol within this document.
    fn definition(_request: Request) -> Result<Option<Range>, String> {
        Ok(None)
    }

    /// Locate uses of a symbol within this document.
    fn references(_request: Request, _include_declaration: bool) -> Result<Vec<Range>, String> {
        Ok(Vec::new())
    }

    /// Suggest replacements in this document for a symbol rename.
    fn rename(_request: Request, _new_name: String) -> Result<Vec<TextEdit>, String> {
        Ok(Vec::new())
    }

    /// Override to resolve symbols in other authorized, open documents.
    fn workspace_definition(
        request: Request,
        _docs: Vec<WorkspaceDocument>,
    ) -> Result<Option<Location>, String> {
        Ok(Self::definition(request)?.map(language::location))
    }

    /// Return locations keyed by the host-supplied document URIs.
    fn workspace_references(
        request: Request,
        include: bool,
        _docs: Vec<WorkspaceDocument>,
    ) -> Result<Vec<Location>, String> {
        Ok(Self::references(request, include)?
            .into_iter()
            .map(language::location)
            .collect())
    }

    /// Edit the current document and other authorized, open documents.
    fn workspace_rename(
        request: Request,
        name: String,
        _docs: Vec<WorkspaceDocument>,
    ) -> Result<WorkspaceEdit, String> {
        Ok(WorkspaceEdit {
            changes: [(CURRENT_DOCUMENT.to_owned(), Self::rename(request, name)?)].into(),
        })
    }

    /// Offer code actions for the requested selection.
    fn code_actions(_request: Request, _range: Range) -> Result<Vec<CodeAction>, String> {
        Ok(Vec::new())
    }

    /// Offer cross-file code actions / intentions using authorized workspace documents.
    fn workspace_code_actions(
        request: Request,
        range: Range,
        _docs: Vec<WorkspaceDocument>,
    ) -> Result<Vec<CodeAction>, String> {
        Self::code_actions(request, range)
    }

    /// Resolve additional details or workspace edits for an unresolved code action.
    fn resolve_code_action(request: Request) -> Result<CodeAction, String> {
        Ok(CodeAction {
            title: request.data["title"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            kind: request.data["kind"].as_str().map(str::to_owned),
            is_preferred: request.data["isPreferred"].as_bool().unwrap_or(false),
            ..CodeAction::default()
        })
    }

    /// Report call signatures and the active parameter.
    fn signature_help(_request: Request) -> Result<Option<SignatureHelp>, String> {
        Ok(None)
    }

    /// Add explanatory labels within the indicated range.
    fn inlay_hints(_request: Request, _range: Range) -> Result<Vec<InlayHint>, String> {
        Ok(Vec::new())
    }

    /// Report foldable regions in this document.
    fn folding_ranges(_request: Request) -> Result<Vec<FoldingRange>, String> {
        Ok(Vec::new())
    }

    /// Return ordered, non-overlapping UTF-8 byte spans for syntax highlighting.
    fn semantic_tokens(_request: Request) -> Result<Vec<SemanticToken>, String> {
        Ok(Vec::new())
    }

    /// Return symbols in document order using LSP UTF-16 ranges.
    fn document_symbols(_request: Request) -> Result<Vec<DocumentSymbol>, String> {
        Ok(Vec::new())
    }

    /// Dispatch a custom extension point by [`Request::command`] (contribution
    /// ID). Use [`handle_provider`] to decode and encode its payload.
    fn provider(request: Request) -> Result<Response, String> {
        Err(format!("Unsupported provider: {}", request.kind))
    }
}

/// Handle a custom extension's typed request and response payloads. The
/// extension ID and schema version must also be declared in the manifest.
///
/// ```
/// use open_deveco_plugin_sdk::{Extension, Request, Response, handle_provider};
/// struct Stats;
/// impl Extension for Stats {
///     fn provider(request: Request) -> Result<Response, String> {
///         match request.command.as_str() {
///             "example.stats.word-count" => handle_provider(request, |text: String| {
///                 Ok(text.split_whitespace().count())
///             }),
///             _ => Err("Unsupported contribution".into()),
///         }
///     }
/// }
/// ```
pub fn handle_provider<I, O>(
    request: Request,
    handler: impl FnOnce(I) -> Result<O, String>,
) -> Result<Response, String>
where
    I: serde::de::DeserializeOwned,
    O: serde::Serialize,
{
    let input = serde_json::from_value(request.data).map_err(|error| error.to_string())?;
    data(handler(input)?)
}

/// Request a single explicitly approved service from a declared dependency.
/// Return this response directly and handle the result in Extension::service_result.
pub fn call_service(
    plugin: &str,
    id: &str,
    input: impl serde::Serialize,
) -> Result<Response, String> {
    let input = serde_json::to_value(input).map_err(|e| e.to_string())?;
    data(json!({"service":{"plugin":plugin,"id":id,"input":input}}))
}

/// Decode the operation for a test.runner provider with case support.
pub fn test_request(request: &Request) -> Result<TestRequest, String> {
    serde_json::from_value(request.data.clone()).map_err(|error| error.to_string())
}

/// Return a structured report from a test runner or version-control provider.
pub fn tool_report(report: ToolReport) -> Result<Response, String> {
    data(report)
}

fn data(value: impl serde::Serialize) -> Result<Response, String> {
    Ok(Response {
        data: serde_json::to_value(value).map_err(|error| error.to_string())?,
        ..Response::default()
    })
}

/// JSON bridge shared by generated guest exports and native SDK tests.
#[doc(hidden)]
pub fn dispatch<T: Extension>(request: &str) -> Result<String, String> {
    let call: api::storage::Call =
        serde_json::from_str(request).map_err(|error| error.to_string())?;
    let mut storage = Storage::new(call.storage);
    let response = T::invoke_with_storage(call.request, &mut storage)?;
    let reply = api::storage::Reply {
        response,
        storage: storage.finish()?,
    };
    serde_json::to_string(&reply).map_err(|error| error.to_string())
}

#[doc(hidden)]
#[cfg(all(target_arch = "wasm32", target_env = "p2"))]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit",
        world: "extension",
        pub_export_macro: true,
    });
}

/// Export the extension entry point once in a plugin's `cdylib`. Native
/// builds still type-check the implementation for normal Rust unit tests.
#[macro_export]
macro_rules! register_extension {
    ($plugin:ident) => {
        const _: fn(&str) -> ::std::result::Result<String, String> = $crate::dispatch::<$plugin>;

        #[cfg(all(target_arch = "wasm32", target_env = "p2"))]
        impl $crate::bindings::Guest for $plugin {
            fn invoke_v1(request: String) -> ::std::result::Result<String, String> {
                $crate::dispatch::<Self>(&request)
            }
        }

        #[cfg(all(target_arch = "wasm32", target_env = "p2"))]
        $crate::bindings::export!($plugin with_types_in $crate::bindings);
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Example;

    impl Extension for Example {
        fn completion(_request: Request) -> Result<Vec<Completion>, String> {
            Ok(vec![Completion::new("Hello", "hello()")])
        }

        fn code_actions(_request: Request, range: Range) -> Result<Vec<CodeAction>, String> {
            Ok(vec![CodeAction {
                title: "Expand".into(),
                edits: vec![TextEdit {
                    range,
                    new_text: "hello()".into(),
                }],
                ..CodeAction::default()
            }])
        }
    }

    register_extension!(Example);

    #[test]
    fn code_actions_are_bound_to_the_current_document() {
        let mut request = Request {
            kind: "codeAction".into(),
            ..Request::default()
        };
        assert!(Example::invoke(request.clone()).is_err());
        let range = json!({"start":{"line":1,"character":0}, "end":{"line":1,"character":2}});
        request.data = json!({"range": range});
        let output = Example::invoke(request).unwrap();
        assert_eq!(
            output.data[0]["edit"]["changes"],
            json!({"open-deveco:current":[{"range":range,"newText":"hello()"}]})
        );
    }

    #[test]
    fn typed_custom_providers_reject_invalid_payloads() {
        let count = |text: String| Ok(text.split_whitespace().count());
        assert!(handle_provider(Request::default(), count).is_err());
        let request = Request {
            data: json!("two words"),
            ..Request::default()
        };
        assert_eq!(handle_provider(request, count).unwrap().data, 2);
    }

    #[test]
    fn guest_bridge_serializes_protocol_fields_and_preserves_errors() {
        let request = Request {
            kind: "completion".into(),
            ..Request::default()
        };
        let response = dispatch::<Example>(&serde_json::to_string(&request).unwrap()).unwrap();
        let parsed: Response = serde_json::from_str(&response).unwrap();
        assert_eq!(
            parsed.data,
            json!([{"label": "Hello", "insertText": "hello()"}])
        );
        assert!(dispatch::<Example>("{").is_err());
        let unknown = Request {
            kind: "command".into(),
            command: "example.missing".into(),
            ..Request::default()
        };
        assert_eq!(
            dispatch::<Example>(&serde_json::to_string(&unknown).unwrap()).unwrap_err(),
            "Unknown command: example.missing"
        );
    }
}
