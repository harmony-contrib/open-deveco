use std::path::{Path, PathBuf};

use open_deveco_core::{plugin::Catalog, *};

use crate::services::app_services;

use super::*;

use super::requests::{Query, Ticket};
mod semantic;
pub(crate) use semantic::{semantic_decorations, watch_semantics};
mod auto_import;
pub(crate) use auto_import::request_auto_import;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct AnalysisPending {
    focused: bool,
    companion: bool,
}

fn analysis_pending_state() -> Signal<AnalysisPending> {
    crate::projects::local::<AnalysisPending>()
}

/// Whether the editor pane's document analysis request is still running.
/// The Inspection Widget shows its analyzing indicator while this is true.
pub(crate) fn analysis_pending(split: impl Into<GroupId>) -> bool {
    let group = split.into();
    analysis_pending_state().with(|pending| {
        if group == super::focused_group() {
            pending.focused
        } else {
            pending.companion
        }
    })
}

fn set_analysis_pending(focused: bool, pending: bool) {
    let slot = analysis_pending_state();
    let current = slot.with_untracked(|state| {
        if focused {
            state.focused
        } else {
            state.companion
        }
    });
    if current != pending {
        slot.update(|state| {
            if focused {
                state.focused = pending;
            } else {
                state.companion = pending;
            }
        });
    }
}

fn defer_analysis_pending(focused: bool, pending: bool) {
    crate::projects::after_render(move || set_analysis_pending(focused, pending));
}

#[derive(Default, Clone)]
struct WorkspaceSymbolLabels(Vec<Option<open_deveco_core::CodeLabel>>);

#[derive(Default, Clone)]
struct DocumentOutlineLabels {
    path: Option<PathBuf>,
    entries: Vec<((u32, usize, String), open_deveco_core::CodeLabel)>,
}

fn set_workspace_symbol_labels(labels: Vec<Option<open_deveco_core::CodeLabel>>) {
    if nsh_core::element::try_os().is_some() {
        crate::projects::local::<WorkspaceSymbolLabels>().set(WorkspaceSymbolLabels(labels));
    }
}

fn set_document_outline_labels(
    path: Option<PathBuf>,
    entries: Vec<((u32, usize, String), open_deveco_core::CodeLabel)>,
) {
    if nsh_core::element::try_os().is_some() {
        crate::projects::local::<DocumentOutlineLabels>()
            .set(DocumentOutlineLabels { path, entries });
    }
}

pub(crate) fn workspace_symbol_code_label(index: usize) -> Option<open_deveco_core::CodeLabel> {
    nsh_core::element::try_os()?;
    crate::projects::local::<WorkspaceSymbolLabels>().with(|labels| labels.0.get(index)?.clone())
}

pub(crate) fn document_symbol_code_label(
    symbol: &OutlineSymbol,
) -> Option<open_deveco_core::CodeLabel> {
    nsh_core::element::try_os()?;
    let active_path = pane_path(focused_group());
    crate::projects::local::<DocumentOutlineLabels>().with(|labels| {
        if labels.path.as_ref() != active_path.as_ref() {
            return None;
        }
        labels
            .entries
            .iter()
            .find(|((line, depth, name), _)| {
                *line == symbol.line && *depth == symbol.depth && name == &symbol.name
            })
            .map(|(_, label)| label.clone())
    })
}

pub(crate) fn code_label_highlight_role(highlight_name: &str) -> Option<&'static str> {
    let base = highlight_name.split('.').next().unwrap_or(highlight_name);
    match base {
        "keyword" => Some("syntax-keyword"),
        "type" | "constructor" | "namespace" | "module" | "enum" | "struct" | "interface" => {
            Some("syntax-type")
        }
        "function" | "method" | "title" | "macro" => Some("syntax-title"),
        "string" | "character" => Some("syntax-string"),
        "number" | "float" | "boolean" | "constant" => Some("syntax-number"),
        "attribute" | "property" | "field" | "label" | "tag" => Some("syntax-attribute"),
        "comment" => Some("syntax-comment"),
        "operator" | "punctuation" => Some("syntax-operator"),
        _ => None,
    }
}

pub(crate) fn code_label_highlight_color(
    highlight_name: Option<&str>,
    selected: bool,
    fallback: AdaptiveColor,
) -> AdaptiveColor {
    if selected {
        return fallback;
    }
    let Some(name) = highlight_name.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback;
    };
    if let Some(role_key) = code_label_highlight_role(name) {
        return crate::theme::role(role_key);
    }
    let candidate = format!("syntax-{name}");
    nsh_core::element::try_os()
        .and_then(|_| tokens().color(&candidate))
        .unwrap_or(fallback)
}

#[cfg(test)]
pub(crate) fn seed_document_symbol_code_labels(
    path: PathBuf,
    entries: Vec<((u32, usize, String), open_deveco_core::CodeLabel)>,
) {
    set_document_outline_labels(Some(path), entries);
}

#[derive(Default, Clone)]
struct Hints(std::collections::HashMap<GroupId, Vec<InlayHint>>);
pub(crate) fn inlay_hints(split: impl Into<GroupId>) -> Vec<InlayHint> {
    let split = split.into();
    crate::projects::local::<Hints>().with(|h| h.0.get(&split).cloned().unwrap_or_default())
}
pub(crate) fn watch_inlay_hints(split: impl Into<GroupId>) {
    let split = split.into();
    let lane = if split.is_primary() {
        Query::InlayPrimary
    } else {
        Query::InlaySplit
    };
    let doc = computed(move || {
        if !editor_pref(|p| p.inlay_hints) {
            return None;
        }
        let i = pane_file_index(split)?;
        let f = plugin_file(i)?;
        let content = f
            .content
            .filter(|v| !v.is_empty() && v.len() <= 1024 * 1024)?;
        // A resource may be renamed or translated on disk after the buffer
        // changed. Re-query the same text when that new index is published.
        let resources = state().with(|s| s.resource_revision);
        Some((f.full_path, f.language, content, resources))
    });
    effect(move || {
        let snapshot = doc.get();
        untracked(|| {
            lane.cancel();
            let publish = move |items| {
                crate::projects::local::<Hints>().update(|h| {
                    h.0.insert(split, items);
                })
            };
            publish(Vec::new());
            let Some((path, language, content, _)) = snapshot else {
                return;
            };
            let lsp = app_services().lsp;
            lane.schedule(
                move |_, _| {
                    let line = content.bytes().filter(|b| *b == b'\n').count() as u32;
                    let column = content
                        .rsplit('\n')
                        .next()
                        .unwrap_or_default()
                        .encode_utf16()
                        .count() as u32;
                    let range = TextRange {
                        start: TextPosition::default(),
                        end: TextPosition { line, column },
                    };
                    lsp.inlay_hints(&path, &content, range)
                        .map_err(|e| e.to_string())
                },
                move |result| match result {
                    Ok(items) => publish(
                        items
                            .into_iter()
                            .filter(|item| inlay_hint_visible(language, item.kind.as_deref()))
                            .collect(),
                    ),
                    Err(e) => log::debug!("Inlay hints: {e}"),
                },
            );
        });
    });
}

pub(super) mod history;
mod preview;
mod references;
pub use preview::*;
pub use references::export_references;
pub use references::*;
pub(crate) mod refactor;
#[cfg(test)]
mod request_tests;
pub(crate) mod save;

/// SharedString is an immutable snapshot. Copy its handle, never a document's
/// bytes, while the user is typing. A new edit (including undoing back to the
/// same text) invalidates the prior revision before any UI write.
fn request<T: Send + 'static>(
    kind: Query,
    services: AppServices,
    path: &Path,
    text: &SharedString,
    query: impl FnOnce(&AppServices, &Path, &str, Ticket) -> CoreResult<T> + Send + 'static,
    finish: impl FnOnce(CoreResult<T>) + 'static,
) {
    let generation = services.plugins.catalog().generation;
    let path = path.to_owned();
    let text = text.clone();
    let worker_path = path.clone();
    let worker_text = text.clone();
    let plugins = services.plugins.clone();
    kind.schedule(
        move |_, ticket| {
            if services.plugins.catalog().generation != generation {
                return Err("registry changed".into());
            }
            Ok(query(&services, &worker_path, &worker_text, ticket))
        },
        move |result| {
            if plugins.catalog().generation == generation
                && state().with_untracked(|s| same_revision(s, &path, &text))
            {
                finish(result.unwrap_or_else(|e| Err(CoreError::ProcessFailed(e))));
            }
        },
    );
}

fn same_revision(s: &IdeState, path: &Path, text: &SharedString) -> bool {
    s.screen == AppScreen::Workspace
        && s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .is_some_and(|file| {
                file.full_path == path
                    && file
                        .content
                        .as_deref()
                        .is_some_and(|current| std::ptr::eq(current, text.as_str()))
            })
}

fn query_document<T: Send + 'static>(
    kind: Query,
    path: &Path,
    content: &SharedString,
    query: impl FnOnce(&dyn LspService, &Path, &str) -> CoreResult<T> + Send + 'static,
    finish: impl FnOnce(CoreResult<T>) + 'static,
) {
    request(
        kind,
        app_services(),
        path,
        content,
        move |services, path, text, _| query(services.lsp.as_ref(), path, text),
        finish,
    );
}

#[derive(Clone, Default)]
struct Dictionary {
    root: PathBuf,
    words: std::sync::Arc<std::sync::OnceLock<Vec<String>>>,
}

#[derive(Clone, Default)]
struct InspectionRevision(u64);

// The UI captures only a handle. Both panes share the lazy, project-local
// dictionary, loaded by the first analysis worker after opening or saving.
fn dictionary(s: &IdeState) -> Option<Dictionary> {
    if !s.preferences.spell_enabled || s.screen != AppScreen::Workspace {
        return None;
    }
    let cache = crate::projects::local::<Dictionary>();
    if cache.with_untracked(|d| d.root != s.project.root) {
        cache.set(Dictionary {
            root: s.project.root.clone(),
            ..Default::default()
        });
    }
    Some(cache.get_untracked())
}

fn inspect(
    services: &AppServices,
    dictionary: Option<Dictionary>,
    path: &Path,
    text: &str,
    ticket: &Ticket,
) -> CoreResult<Vec<Diagnostic>> {
    let mut diagnostics = services.lsp.lint_document(path, text)?;
    if let Some(dictionary) = dictionary
        && !ticket.cancelled()
    {
        let words = dictionary.words.get_or_init(|| {
            services
                .project
                .load_spell_dictionary(&dictionary.root)
                .unwrap_or_else(|error| {
                    log::warn!("Failed to load spell dictionary: {error}");
                    Vec::new()
                })
        });
        match services.lsp.spell_check_document(path, text, words) {
            Ok(spelling) => diagnostics.extend(spelling),
            Err(error) => log::warn!("Spell check: {error}"),
        }
    }
    Ok(diagnostics)
}

pub(super) fn refresh_inspections() {
    Query::Lint.cancel();
    crate::projects::local::<Dictionary>().set(Dictionary::default());
    crate::projects::local::<InspectionRevision>().update(|r| r.0 = r.0.wrapping_add(1));
    state().with_untracked(|s| {
        if s.screen == AppScreen::Workspace {
            schedule_active_analysis(&app_services(), s);
        }
    });
}

pub fn trigger_lint() {
    super::inspection::show_current();
    state().update(|s| s.open_tool(BottomTab::Problems));
    let Some(file) = state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .cloned()
    }) else {
        return;
    };
    let FileEntry {
        full_path,
        path,
        display_name,
        content,
        ..
    } = file;
    let words = state().with_untracked(dictionary);
    request(
        Query::Lint,
        app_services(),
        &full_path,
        &content.unwrap_or_default(),
        move |services, path, text, ticket| inspect(services, words, path, text, &ticket),
        move |result| {
            state().update(|s| match result {
                Ok(diags) => {
                    s.status_message = StatusText::Custom(
                        format!(
                            "{}: {} ({})",
                            nsh_core::t!("status.lint_done"),
                            display_name,
                            diags.len()
                        )
                        .into(),
                    );
                    push_log(
                        s,
                        format!(
                            "[lsp] {}: {path} ({})",
                            nsh_core::t!("status.lint_done"),
                            diags.len()
                        ),
                    );
                    s.diagnostics = diags;
                }
                Err(err) => {
                    s.status_message = StatusText::Custom(
                        format!(
                            "{}: {}",
                            nsh_core::t!("status.lint_prefix"),
                            format_err_detail(&err)
                        )
                        .into(),
                    );
                    push_log(
                        s,
                        format!("[lsp] {}: {err}", nsh_core::t!("activity.lint_failure")),
                    );
                }
            })
        },
    );
}

fn format_problem(path: &Path, error: &CoreError) -> String {
    use super::notices::{Action, Level, post};

    let (message, action) = match error {
        CoreError::MissingFormatter(tool) => {
            let remote = app_services()
                .build
                .companion()
                .and_then(|peer| peer.connected_root())
                .is_some_and(|root| path.starts_with(root));
            if remote {
                (
                    format!("{tool} · {}", nsh_core::t!("format_tool.remote")),
                    None,
                )
            } else {
                (
                    format!("{tool} · {}", nsh_core::t!("format_tool.missing")),
                    Some(Action::LanguageToolchain),
                )
            }
        }
        CoreError::UnsupportedFormatting(_) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            (
                format!("{name} · {}", nsh_core::t!("format_tool.unsupported")),
                None,
            )
        }
        _ => {
            return format!(
                "{}: {}",
                nsh_core::t!("status.format_failed"),
                format_err_detail(error)
            );
        }
    };
    post(Level::Warning, message.clone(), action);
    message
}

pub(crate) fn formatting_style(path: &Path) -> Option<open_deveco_core::model::LanguageStyle> {
    let language = LanguageId::builtin(path)?;
    editor_pref(|p| p.editor_options.code_style.get(language))
}

pub(crate) fn formatting_options(path: &Path) -> EditorConfigOptions {
    let root = current_project_root();
    if root.as_os_str().is_empty() || !editor_pref(|p| p.editor_options.editorconfig) {
        EditorConfigOptions::default()
    } else {
        app_services().project.editorconfig_for_file(&root, path)
    }
}

pub(crate) fn inlay_hint_language_key(language: LanguageId) -> &'static str {
    match language {
        LanguageId::ArkTs => "arkts",
        LanguageId::TypeScript => "typescript",
        LanguageId::Cpp => "cpp",
        LanguageId::Rust => "rust",
        LanguageId::Cangjie => "cangjie",
        LanguageId::Json5 => "json5",
        LanguageId::Css => "css",
        LanguageId::Hml => "xml",
        _ => "other",
    }
}

pub(crate) fn inlay_hint_visible(language: LanguageId, kind: Option<&str>) -> bool {
    if !editor_pref(|p| p.inlay_hints) {
        return false;
    }
    let key = inlay_hint_language_key(language);
    let options = editor_pref(|p| {
        p.editor_options
            .inlay_hint_languages
            .get(key)
            .cloned()
            .unwrap_or_default()
    });
    if !options.enabled {
        return false;
    }
    match kind.unwrap_or("type").to_ascii_lowercase().as_str() {
        "parameter" | "parameter_name" | "param" => options.parameters,
        "return" | "return_type" => options.return_types,
        _ => options.types,
    }
}

/// 使用 LSP / oxc_formatter 格式化当前打开的源码文件。
pub fn format_active_file() {
    if super::format::locked(super::focused_group()) {
        return;
    }
    let Some((path, text)) = active_file_snapshot() else {
        return;
    };
    if open_deveco_core::MediaKind::from_path(&path).is_some() {
        return;
    }
    let ec = formatting_options(&path);
    let style = formatting_style(&path);
    let source = path.clone();
    query_document(
        Query::Format,
        &path,
        &text,
        move |lsp, path, content| lsp.format_with_style(path, content, &ec, style, true),
        move |result| {
            // Publish only after the query guard has checked the revision.
            let result = result.map_err(|error| format_problem(&source, &error));
            let mut bp_sync = None;
            state().update(|s| {
                let Some(idx) = s.active_file_index else {
                    return;
                };
                let Some(file) = s.files.get(idx) else {
                    return;
                };
                let (full_path, rel_path, display_name, language, content) = (
                    file.full_path.clone(),
                    file.path.clone(),
                    file.display_name.clone(),
                    file.language,
                    file.content.clone().unwrap_or_default(),
                );
                let services = app_services();
                match result {
                    Ok(formatted) => {
                        let formatted = super::format::encode(&s.formats, file, formatted.into());
                        if formatted != content {
                            let prev_content = if let Some(file) = s.files.get_mut(idx) {
                                super::navigation::edited(
                                    &mut s.navigation,
                                    &full_path,
                                    &content,
                                    &formatted,
                                );
                                let prev = file.content.clone();
                                file.content = Some(formatted.clone());
                                file.dirty = true;
                                prev
                            } else {
                                None
                            };
                            bp_sync = super::debug::migrate_breakpoints_on_edit(
                                s,
                                &full_path,
                                prev_content.as_deref().unwrap_or(&content),
                                &formatted,
                                true,
                            );
                            let _ = services
                                .lsp
                                .change_document(&full_path, language, &formatted);
                            refresh_active_lsp_analysis(&services, s);
                            s.status_message = StatusText::Custom(
                                format!(
                                    "{}{}",
                                    nsh_core::t!("status.formatted_file"),
                                    display_name
                                )
                                .into(),
                            );
                            push_log(
                                s,
                                format!(
                                    "[lsp] {}{rel_path}",
                                    nsh_core::t!("status.formatted_file")
                                ),
                            );
                        } else {
                            let message = nsh_core::t!("format_tool.unchanged");
                            s.status_message =
                                StatusText::Custom(format!("{display_name} · {message}").into());
                            push_log(s, format!("[lsp] {rel_path} · {message}"));
                        }
                    }
                    Err(message) => {
                        push_log(s, format!("[lsp] {rel_path} · {message}"));
                        s.status_message = StatusText::Custom(message.into());
                    }
                }
            });
            super::debug::apply_breakpoint_edit_sync(bp_sync);
            super::navigation::flush();
        },
    );
}

pub(crate) fn request_completions_labeled_async(
    line: u32,
    column: u32,
    present: impl FnOnce(Vec<(CompletionItem, Option<open_deveco_core::CodeLabel>)>) + 'static,
) {
    let Some((path, text)) = active_file_snapshot() else {
        present(Vec::new());
        return;
    };
    query_document(
        Query::Completion,
        &path,
        &text,
        move |lsp, path, text| {
            lsp.complete_labeled(
                path,
                &super::format::display(text.to_owned().into()),
                TextPosition { line, column },
            )
        },
        move |result| present(result.unwrap_or_default()),
    );
}

pub(crate) fn resolve_candidate(
    item: CompletionItem,
    finish: impl FnOnce(CompletionItem) + 'static,
) {
    Query::AutoImport.cancel();
    Query::ResolveCompletion.cancel();
    if item.resolve_id.is_none() {
        finish(item);
        return;
    }
    let Some((path, text)) = active_file_snapshot() else {
        return;
    };
    query_document(
        Query::ResolveCompletion,
        &path,
        &text,
        move |lsp, path, raw| {
            let content = super::format::display(raw.to_owned().into());
            lsp.resolve_completion(path, &content, &item)
        },
        move |result| match result {
            Ok(resolved) => finish(resolved),
            Err(e) => set_status_custom(e.to_string()),
        },
    );
}

mod hover;
pub(crate) use hover::*;
mod quick_info;
pub(crate) use quick_info::*;

/// Command-hover follows the pointer, including over the other group.
pub(crate) fn pane_definition(
    split: impl Into<GroupId>,
    line: u32,
    column: u32,
    jump: bool,
    present: impl FnOnce(Option<LocationLink>) + 'static,
) {
    let split = split.into();
    if jump || focused_group() == split {
        lookup_definition_async(line, column, jump, present);
        return;
    }
    let Some(file) = pane_file_index(split).and_then(plugin_file) else {
        return;
    };
    let Some(content) = file.content else {
        return;
    };
    let path = file.full_path;
    let revision = content.clone();
    let expected = path.clone();
    let lsp = app_services().lsp.clone();
    Query::DefinitionHover.schedule(
        move |_, _| {
            lsp.goto_definition(&path, &content, TextPosition { line, column })
                .map_err(|e| e.to_string())
        },
        move |result| {
            if pane_path(split).as_ref() == Some(&expected) && pane_content(split) == revision {
                present(result.ok().flatten());
            }
        },
    );
}

pub fn lookup_definition_async(
    line: u32,
    column: u32,
    jump: bool,
    present: impl FnOnce(Option<LocationLink>) + 'static,
) {
    let Some((path, text)) = active_file_snapshot() else {
        present(None);
        return;
    };
    query_document(
        if jump {
            Query::Definition
        } else {
            Query::DefinitionHover
        },
        &path,
        &text,
        move |lsp, path, text| lsp.goto_definition(path, text, TextPosition { line, column }),
        move |result| {
            let found = result.ok().flatten();
            if jump {
                if let Some(ref loc) = found {
                    open_diagnostic_location(
                        loc.file.clone(),
                        loc.range.start.line.saturating_add(1),
                        loc.range.start.column.saturating_add(1),
                    );
                } else {
                    state().update(|s| {
                        s.status_message = StatusText::Key("status.goto_def_not_found")
                    });
                }
            }
            present(found);
        },
    );
}

fn is_symbol_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Both NSH and LSP use UTF-16 columns. A position in the middle of a
/// surrogate pair cannot be used to address the Rust buffer.
fn cursor_parts(content: &str, line: u32, column: u32) -> Option<(&str, &str)> {
    let text = content.lines().nth(line as usize)?;
    let mut units = 0;
    for (offset, ch) in text.char_indices() {
        if units == column {
            return Some(text.split_at(offset));
        }
        units += ch.len_utf16() as u32;
        if units > column {
            return None;
        }
    }
    (units == column).then_some((text, ""))
}

// Resource keys can contain a dash. Include it only inside a quoted
// name or reference, never across an arithmetic expression such as a-b.
fn symbol_parts_at(content: &str, line: u32, column: u32) -> Option<(&str, &str)> {
    let (left, right) = cursor_parts(content, line, column)?;
    let split = |c: char| !is_symbol_char(c) && c != '-';
    let mut head = left.rsplit(split).next()?;
    let mut tail = right.split(split).next()?;
    if !left[..left.len() - head.len()].ends_with(['.', ':', '\'', '"', '`'])
        || !right[tail.len()..].starts_with(['\'', '"', '`'])
    {
        head = head.rsplit('-').next()?;
        tail = tail.split('-').next()?;
    }
    (!head.is_empty() || !tail.is_empty()).then_some((head, tail))
}

fn symbol_word_at(content: &str, line: u32, column: u32) -> Option<String> {
    let (head, tail) = symbol_parts_at(content, line, column)?;
    Some(format!("{head}{tail}"))
}

fn char_before_cursor(content: &str, line: u32, column: u32) -> Option<char> {
    let (prefix, _) = cursor_parts(content, line, column)?;
    prefix.trim_end().chars().next_back()
}

/// A built-in adapter describes native routing. Only auxiliary plugin
/// providers can opt native files into restricted plugin workspace edits.
pub(super) fn plugin_target(file: &FileEntry, catalog: &Catalog) -> bool {
    file.language == LanguageId::Plugin
        || catalog
            .providers_for_path(&file.full_path)
            .into_iter()
            .any(|l| l.adapter.is_empty())
}

fn has_symbols(language: &open_deveco_core::plugin::Language) -> bool {
    language.server
        || !language.queries.outline.is_empty()
        || language.providers.iter().any(|p| p == "documentSymbol")
}

/// The document notifications have already been delivered in order. Coalesce
/// native and plugin analysis alike, keeping even the fallback project outline
/// on the worker. A slow server can finish at most one superseded operation.
pub(super) fn refresh_active_lsp_analysis(services: &AppServices, s: &mut IdeState) {
    s.diagnostics.clear();
    s.folding_ranges.clear();
    s.outline.clear();
    s.code_actions.clear();
    s.binding_edit = None;
    s.showing_actions = false;
    schedule_active_analysis(services, s);
}

// A disk event can change the inspection policy without changing the buffer.
// Keep the current outline and editor interactions until new results arrive.
pub(super) fn schedule_active_analysis(services: &AppServices, s: &IdeState) {
    // Pure model tests exercise group switches without an NSH runtime; the
    // analysis signals and background query lanes belong to the UI runtime.
    if nsh_core::prelude::try_global::<()>().is_none() {
        return;
    }
    let Some(file) = s.active_file_index.and_then(|idx| s.files.get(idx)) else {
        Query::Analysis.cancel();
        defer_analysis_pending(true, false);
        return;
    };
    if open_deveco_core::MediaKind::from_path(&file.full_path).is_some() {
        Query::Analysis.cancel();
        defer_analysis_pending(true, false);
        return;
    }
    let Some(content) = file.content.as_ref() else {
        Query::Analysis.cancel();
        defer_analysis_pending(true, false);
        return;
    };
    let plugin = file.language == LanguageId::Plugin;
    let native = !plugin && file.language != LanguageId::PlainText;
    let symbols = native
        || services
            .plugins
            .catalog()
            .providers_for_path(&file.full_path)
            .iter()
            .any(|p| has_symbols(p))
        || (plugin
            && services
                .plugins
                .catalog()
                .language_for_path(&file.full_path)
                .is_some_and(has_symbols));
    let words = dictionary(s);
    defer_analysis_pending(true, !super::power_save::enabled());
    request(
        Query::Analysis,
        services.clone(),
        &file.full_path,
        content,
        move |services, path, text, ticket| {
            let lsp = &services.lsp;
            let diagnostics = inspect(services, words, path, text, &ticket);
            if ticket.cancelled() {
                return Err(CoreError::ProcessFailed("superseded diagnostics".into()));
            }
            let ranges = lsp.folding_ranges(path, text);
            if ticket.cancelled() {
                return Err(CoreError::ProcessFailed("superseded folding".into()));
            }
            let outline = if symbols {
                match lsp.document_symbols_labeled(path, text) {
                    Ok(items) if native && items.is_empty() => services
                        .project
                        .extract_outline(path, text)
                        .map(|list| list.into_iter().map(|s| (s, None)).collect()),
                    Err(error) if native => {
                        log::warn!("LSP document symbols: {error}");
                        services
                            .project
                            .extract_outline(path, text)
                            .map(|list| list.into_iter().map(|s| (s, None)).collect())
                    }
                    reply => reply,
                }
            } else {
                services
                    .project
                    .extract_outline(path, text)
                    .map(|list| list.into_iter().map(|s| (s, None)).collect())
            };
            Ok((path.to_path_buf(), diagnostics, ranges, outline))
        },
        |result| {
            set_analysis_pending(true, false);
            match result {
                Ok((analyzed_path, diagnostics, ranges, symbols)) => {
                    let outline_labels = match &symbols {
                        Ok(pairs) => Some(
                            pairs
                                .iter()
                                .filter_map(|(sym, label)| {
                                    label.as_ref().map(|l| {
                                        ((sym.line, sym.depth, sym.name.clone()), l.clone())
                                    })
                                })
                                .collect::<Vec<_>>(),
                        ),
                        Err(_) => None,
                    };
                    if let Some(entries) = outline_labels {
                        set_document_outline_labels(Some(analyzed_path), entries);
                    }
                    state().update(|s| {
                        match diagnostics {
                            Ok(items) => s.diagnostics = items,
                            Err(err) => push_log(
                                s,
                                format!("[lsp] {}: {err}", nsh_core::t!("activity.diagnostics")),
                            ),
                        }
                        match ranges {
                            Ok(items) => s.folding_ranges = items,
                            Err(err) => push_log(
                                s,
                                format!("[lsp] {}: {err}", nsh_core::t!("activity.folding")),
                            ),
                        }
                        match symbols {
                            Ok(pairs) => {
                                s.outline = pairs.into_iter().map(|(sym, _)| sym).collect()
                            }
                            Err(err) => push_log(
                                s,
                                format!("[lsp] {}: {err}", nsh_core::t!("activity.outline")),
                            ),
                        }
                    });
                }
                Err(err) => log::warn!("Document analysis failed: {err}"),
            }
        },
    );
}

/// The nonfocused pane can mount without ever receiving keyboard focus.
/// Its own cancellation lane keeps its folds and diagnostics current even
/// when focus moves before the active request completes.
pub(crate) fn watch_companion() {
    let snapshot = computed(|| {
        state().with(|s| {
            let group = s
                .groups
                .group_ids()
                .into_iter()
                .filter(|&id| id != s.groups.focused)
                .find(|&id| {
                    s.groups
                        .group(id)
                        .and_then(|g| g.active)
                        .is_some_and(|i| Some(i) != s.active_file_index)
                })?;
            let index = s.groups.group(group)?.active?;
            let file = s.files.get(index)?;
            if !super::format::is_text(&file.full_path) {
                return None;
            }
            Some((
                group,
                file.full_path.clone(),
                file.content.clone()?,
                s.preferences.spell_enabled,
            ))
        })
    });
    effect(move || {
        let doc = snapshot.get();
        let _ = crate::projects::local::<InspectionRevision>().with(|r| r.0);
        untracked(move || {
            Query::CompanionAnalysis.cancel();
            let Some((group, path, content, _)) = doc else {
                set_analysis_pending(false, false);
                return;
            };
            set_analysis_pending(false, !super::power_save::enabled());
            state().update(|s| {
                if let Some(g) = s.groups.group_mut(group) {
                    g.diagnostics.clear();
                    g.folds.clear();
                }
            });
            let services = app_services();
            let words = state().with_untracked(dictionary);
            let expected = path.clone();
            let revision = content.clone();
            Query::CompanionAnalysis.schedule(
                move |_, ticket| {
                    let diagnostics = inspect(&services, words, &path, &content, &ticket)
                        .map_err(|e| e.to_string())?;
                    if ticket.cancelled() {
                        return Err("superseded analysis".into());
                    }
                    let folds = services
                        .lsp
                        .folding_ranges(&path, &content)
                        .map_err(|e| e.to_string())?;
                    Ok((diagnostics, folds))
                },
                move |result| {
                    set_analysis_pending(false, false);
                    match result {
                        Ok((diagnostics, folds)) => state().update(|s| {
                            let current = s
                                .groups
                                .group(group)
                                .and_then(|g| g.active)
                                .and_then(|i| s.files.get(i));
                            if current.is_some_and(|f| {
                                f.full_path == expected && f.content.as_ref() == Some(&revision)
                            }) && let Some(g) = s.groups.group_mut(group)
                            {
                                g.diagnostics = diagnostics;
                                g.folds = folds;
                            }
                        }),
                        Err(error) => log::warn!("Companion analysis: {error}"),
                    }
                },
            );
        });
    });
}

pub fn set_editor_cursor(line: u32, column: u32) {
    if state().with_untracked(|s| s.cursor_line == line && s.cursor_column == column) {
        return;
    }
    state().update(|s| {
        s.cursor_line = line;
        s.cursor_column = column;
    });
}

pub fn cursor_position() -> (u32, u32) {
    state().with(|s| (s.cursor_line, s.cursor_column))
}

/// 光标位于函数调用 `(` / `,` 后时请求签名帮助，否则清除浮层。
pub fn refresh_signature_help() {
    request_signature_help(false);
}

/// 手动触发 Parameter Info：光标位于已有函数调用括号内时也重新查询签名。
pub(crate) fn show_parameter_info_request() {
    request_signature_help(true);
}

fn request_signature_help(force: bool) {
    enum SignatureDecision {
        Query {
            full_path: PathBuf,
            content: SharedString,
            line: u32,
            column: u32,
        },
        Clear {
            has_sig: bool,
        },
    }
    let Some(decision) = state().with_untracked(|s| {
        let file = s.active_file_index.and_then(|idx| s.files.get(idx))?;
        let line = s.cursor_line;
        let column = s.cursor_column;
        let has_sig = s.signature_help.is_some();
        let ch = char_before_cursor(file.content.as_deref().unwrap_or(""), line, column);
        if force || matches!(ch, Some('(') | Some(',')) || has_sig {
            Some(SignatureDecision::Query {
                full_path: file.full_path.clone(),
                content: file.content.clone().unwrap_or_default(),
                line,
                column,
            })
        } else {
            Some(SignatureDecision::Clear { has_sig })
        }
    }) else {
        return;
    };
    match decision {
        SignatureDecision::Query {
            full_path,
            content,
            line,
            column,
        } => {
            query_document(
                Query::Signature,
                &full_path,
                &content,
                move |lsp, path, text| {
                    lsp.signature_help(path, text, TextPosition { line, column })
                },
                move |result| {
                    state().update(|s| {
                        if (s.cursor_line, s.cursor_column) == (line, column) {
                            let mut next = result
                                .ok()
                                .flatten()
                                .filter(|help| !help.signatures.is_empty());
                            if let (Some(current), Some(help)) = (&s.signature_help, &mut next)
                                && current.signatures == help.signatures
                            {
                                help.active_signature = current.active_signature;
                            }
                            s.signature_help = next;
                        }
                    })
                },
            );
        }
        SignatureDecision::Clear { has_sig } => {
            Query::Signature.cancel();
            if has_sig {
                state().update(|s| s.signature_help = None);
            }
        }
    }
}

pub(crate) fn hide_signature() {
    Query::Signature.cancel();
    if state().with_untracked(|s| s.signature_help.is_some()) {
        state().update(|s| s.signature_help = None);
    }
}

pub(crate) fn step_signature(forward: bool) {
    state().update(|s| {
        if let Some(help) = &mut s.signature_help {
            let n = help.signatures.len() as u32;
            if n > 1 {
                help.active_signature =
                    (help.active_signature + if forward { 1 } else { n - 1 }) % n;
            }
        }
    });
}

pub fn signature_help() -> Option<SignatureHelp> {
    state().with(|s| s.signature_help.clone())
}

/// 查找当前光标处符号的全部引用并展示在底部 References 面板。
pub fn find_references(line: u32, column: u32) {
    references::find_references_at(line, column);
}

pub(super) fn open_lens(lens: &CodeLens) {
    let Some((path, content)) = active_file_snapshot() else {
        return;
    };
    references::open_lens_at(lens, path, content, lens.range.start);
}

pub fn find_references_at_cursor() {
    let (line, column) = cursor_position();
    find_references(line, column);
}

pub fn editing_symbol() -> bool {
    state().with(|s| s.editing_symbol)
}

pub fn rename_symbol_old_name() -> String {
    state().with(|s| s.rename_symbol_old_name.clone())
}

pub fn rename_symbol_new_name() -> String {
    state().with(|s| s.rename_symbol_new_name.clone())
}

pub fn set_rename_symbol_new_name(name: String) {
    state().update(|s| {
        if s.rename_symbol_new_name != name {
            s.plugin_preview = None;
            s.rename_symbol_error = None;
            s.rename_symbol_new_name = name;
        }
    });
}

pub fn rename_search_comments() -> bool {
    state().with(|s| s.rename_search_comments)
}

pub fn set_rename_search_comments(value: bool) {
    state().update(|s| s.rename_search_comments = value);
}

pub fn rename_search_text() -> bool {
    state().with(|s| s.rename_search_text)
}

pub fn set_rename_search_text(value: bool) {
    state().update(|s| s.rename_search_text = value);
}

#[derive(Clone)]
pub(super) struct PluginPreview {
    edit: WorkspaceEdit,
    text: SharedString,
}

impl PluginPreview {
    fn new(edit: WorkspaceEdit) -> Result<Self, String> {
        use std::fmt::Write;
        let snapshot = edit
            .snapshot
            .as_ref()
            .ok_or_else(|| nsh_core::t!("failures.plugin_snapshot"))?;
        let root = snapshot
            .root
            .as_ref()
            .ok_or_else(|| nsh_core::t!("failures.workspace_root"))?;
        let mut display = String::new();
        for file in &edit.file_edits {
            if file.edits.is_empty() {
                continue;
            }
            let rel = file.file.strip_prefix(root).map_err(|e| e.to_string())?;
            let (_, source) = snapshot
                .documents
                .get(&file.file)
                .ok_or_else(|| nsh_core::t!("failures.preview_source", file = rel.display()))?;
            let mut edits: Vec<_> = file.edits.iter().collect();
            edits.sort_by_key(|e| (e.range.start.line, e.range.start.column));
            let ranges = TextRange::byte_ranges(source, edits.iter().map(|e| e.range))
                .map_err(|e| e.to_string())?;
            writeln!(display, "{}  ({})", rel.display(), edits.len()).unwrap();
            for (e, span) in edits.iter().zip(ranges) {
                let start = e.range.start;
                writeln!(
                    display,
                    "  {}:{}   {:?} → {:?}",
                    start.line + 1,
                    start.column + 1,
                    &source[span],
                    e.new_text
                )
                .unwrap();
            }
        }
        Ok(Self {
            edit,
            text: display.into(),
        })
    }
}

#[allow(dead_code)]
pub fn plugin_rename_preview() -> Option<SharedString> {
    state().with(|s| s.plugin_preview.as_ref().map(|p| p.text.clone()))
}

pub fn plugin_rename_request() -> bool {
    let catalog = app_services().plugins.catalog();
    state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .is_some_and(|f| {
                f.language == LanguageId::Plugin
                    || catalog.providers_for_path(&f.full_path).iter().any(|p| {
                        p.adapter.is_empty()
                            && (p.server || p.providers.iter().any(|name| name == "rename"))
                    })
            })
    })
}

fn apply_rename(services: &AppServices, edit: WorkspaceEdit, old_name: &str, new_name: &str) {
    // Element renames replace exact name tokens only. Another locale can
    // have changed since the reference query, even with an unchanged editor.
    let resource = edit.file_edits.iter().any(|part| {
        part.file.parent().is_some_and(|p| p.ends_with("element"))
            && part.file.iter().any(|p| p == "resources")
    });
    let result = apply_checked_edit(
        services,
        edit,
        &nsh_core::t!("status.renamed_symbol"),
        resource.then_some(old_name),
    );
    if result.is_ok() {
        Query::References.cancel();
        crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
    }
    state().update(|s| {
        s.plugin_preview = None;
        match result {
            Ok(count) => {
                s.editing_symbol = false;
                s.rename_symbol_error = None;
                s.status_message = StatusText::Custom(
                    format!(
                        "{}: {old_name} -> {new_name} ({count})",
                        nsh_core::t!("status.renamed_symbol")
                    )
                    .into(),
                );
            }
            Err(err) => {
                s.rename_symbol_error =
                    Some(format!("{}: {err}", nsh_core::t!("status.rename_failed")).into())
            }
        }
    });
}

pub fn rename_symbol_error() -> Option<SharedString> {
    state().with(|s| s.rename_symbol_error.clone())
}

pub(crate) fn rename_start() -> Option<(u32, u32)> {
    let (line, at) = state().with(|s| s.rename_symbol_position)?;
    let (_, content) = active_file_snapshot()?;
    let (left, _) = symbol_parts_at(&content, line, at)?;
    let units = left.encode_utf16().count();
    Some((line, at.saturating_sub(units as u32)))
}

pub(crate) fn rename_ranges() -> Vec<TextRange> {
    state().with(|s| {
        if !s.editing_symbol {
            return vec![];
        }
        if let Some(preview) = &s.plugin_preview {
            return preview
                .edit
                .file_edits
                .iter()
                .filter(|edit| Some(&edit.file) == s.rename_symbol_file.as_ref())
                .flat_map(|edit| edit.edits.iter().map(|e| e.range))
                .collect();
        }
        s.rename_ranges.clone()
    })
}

pub fn begin_rename_symbol(line: u32, column: u32) {
    hide_signature();
    close_code_actions();
    let Some((full_path, content)) = active_file_snapshot() else {
        return;
    };
    let Some(word) = symbol_word_at(content.as_str(), line, column) else {
        state().update(|s| {
            s.status_message = StatusText::Key("status.rename_no_symbol");
        });
        return;
    };
    state().update(|s| {
        s.plugin_preview = None;
        s.editing_symbol = true;
        s.rename_symbol_old_name = word.clone();
        s.rename_symbol_new_name = word;
        s.rename_symbol_file = Some(full_path.clone());
        s.rename_symbol_position = Some((line, column));
        s.rename_ranges.clear();
        s.rename_symbol_error = None;
    });
    query_document(
        Query::References,
        &full_path,
        &content,
        move |lsp, path, source| lsp.references(path, source, TextPosition { line, column }, true),
        move |result| {
            if let Ok(refs) = result {
                state().update(|s| {
                    if s.editing_symbol && s.rename_symbol_position == Some((line, column)) {
                        s.rename_ranges = refs
                            .into_iter()
                            .filter(|r| Some(&r.file) == s.rename_symbol_file.as_ref())
                            .map(|r| r.range)
                            .collect()
                    }
                });
            }
        },
    );
}

pub fn begin_rename_symbol_at_cursor() {
    let (line, column) = cursor_position();
    begin_rename_symbol(line, column);
}

pub fn cancel_rename_symbol() {
    Query::References.cancel();
    Query::Rename.cancel();
    state().update(|s| {
        s.plugin_preview = None;
        s.editing_symbol = false;
        s.rename_symbol_error = None;
    });
}

#[allow(dead_code)]
pub fn commit_rename_symbol() {
    let services = app_services();
    let Some((file, position, old_name, new_name)) = state().with(|s| {
        s.rename_symbol_file
            .clone()
            .zip(s.rename_symbol_position)
            .map(|(file, pos)| {
                (
                    file,
                    pos,
                    s.rename_symbol_old_name.clone(),
                    s.rename_symbol_new_name.clone(),
                )
            })
    }) else {
        return;
    };
    let new_name = new_name.trim().to_owned();
    if new_name.is_empty() {
        state().update(|s| {
            s.rename_symbol_error = Some(nsh_core::t!("status.rename_empty_name").into());
        });
        return;
    }
    if new_name == old_name {
        cancel_rename_symbol();
        return;
    }
    if let Some(preview) = state().with(|s| s.plugin_preview.clone()) {
        apply_rename(&services, preview.edit, &old_name, &new_name);
        return;
    }
    let Some((_, content)) = active_file_snapshot().filter(|(active, _)| *active == file) else {
        state()
            .update(|s| s.rename_symbol_error = Some(nsh_core::t!("status.rename_failed").into()));
        return;
    };
    let proposed = new_name.clone();
    let position = TextPosition {
        line: position.0,
        column: position.1,
    };
    query_document(
        Query::Rename,
        &file,
        &content,
        move |lsp, path, text| lsp.rename(path, text, position, &proposed),
        move |result| {
            if !editing_symbol() || rename_symbol_new_name().trim() != new_name {
                return;
            }
            match result {
                Ok(Some(edit)) if edit.snapshot.is_some() && !edit.is_empty() => {
                    let preview = PluginPreview::new(edit);
                    state().update(|s| match preview {
                        Ok(preview) => {
                            s.plugin_preview = Some(preview);
                            s.rename_symbol_error = None;
                        }
                        Err(e) => s.rename_symbol_error = Some(e.into()),
                    });
                }
                Ok(Some(edit)) => apply_rename(&services, edit, &old_name, &new_name),
                Ok(None) => {
                    state().update(|s| {
                        s.rename_symbol_error =
                            Some(nsh_core::t!("status.rename_no_symbol").into());
                    });
                }
                Err(err) => {
                    state().update(|s| {
                        s.rename_symbol_error = Some(format!("{err}").into());
                    });
                }
            }
        },
    );
}

/// Query a rename with the selected scopes and open the Refactoring Preview
/// workbench before any file changes.
pub fn preview_rename_symbol() {
    let Some((file, position, old_name, new_name)) = state().with(|s| {
        s.rename_symbol_file
            .clone()
            .zip(s.rename_symbol_position)
            .map(|(file, pos)| {
                (
                    file,
                    pos,
                    s.rename_symbol_old_name.clone(),
                    s.rename_symbol_new_name.clone(),
                )
            })
    }) else {
        return;
    };
    let new_name = new_name.trim().to_owned();
    if new_name.is_empty() {
        state().update(|s| {
            s.rename_symbol_error = Some(nsh_core::t!("status.rename_empty_name").into());
        });
        return;
    }
    if new_name == old_name {
        cancel_rename_symbol();
        return;
    }
    let Some((_, content)) = active_file_snapshot().filter(|(active, _)| *active == file) else {
        state()
            .update(|s| s.rename_symbol_error = Some(nsh_core::t!("status.rename_failed").into()));
        return;
    };
    let options = RenameOptions {
        search_comments_and_strings: rename_search_comments(),
        search_text_occurrences: rename_search_text(),
    };
    let open_docs: std::collections::BTreeMap<PathBuf, String> = state().with_untracked(|s| {
        s.files
            .iter()
            .filter_map(|entry| {
                entry
                    .content
                    .as_ref()
                    .map(|text| (entry.full_path.clone(), text.to_string()))
            })
            .collect()
    });
    let proposed = new_name.clone();
    let position = TextPosition {
        line: position.0,
        column: position.1,
    };
    let services = app_services();
    request(
        Query::Rename,
        services,
        &file,
        &content,
        move |services, path, text, _| {
            let Some(edit) = services
                .lsp
                .rename_with_options(path, text, position, &proposed, options)?
            else {
                return Ok(None);
            };
            let mut sources = std::collections::BTreeMap::new();
            if let Some(snapshot) = &edit.snapshot {
                for (path, (_, source)) in &snapshot.documents {
                    sources.insert(path.clone(), source.clone());
                }
            } else {
                for item in &edit.file_edits {
                    if let Some(source) = open_docs.get(&item.file) {
                        sources.insert(item.file.clone(), source.clone());
                    } else if let Ok(source) = services.project.read_project_file(&item.file) {
                        sources.insert(item.file.clone(), source);
                    }
                }
            }
            Ok(Some((edit, sources)))
        },
        move |result| {
            if !editing_symbol() || rename_symbol_new_name().trim() != new_name {
                return;
            }
            match result {
                Ok(Some((edit, sources))) if !edit.is_empty() => {
                    let title = nsh_core::t!(
                        "refactor.rename_label",
                        old = old_name.clone(),
                        new = new_name.clone()
                    )
                    .to_string();
                    preview::open_refactor_preview_workspace(
                        title,
                        old_name.clone(),
                        new_name.clone(),
                        edit,
                        sources,
                    );
                }
                Ok(Some(_)) | Ok(None) => {
                    state().update(|s| {
                        s.rename_symbol_error =
                            Some(nsh_core::t!("status.rename_no_symbol").into());
                    });
                }
                Err(err) => {
                    state().update(|s| {
                        s.rename_symbol_error = Some(format!("{err}").into());
                    });
                }
            }
        },
    );
}

pub fn request_code_actions(range: TextRange) {
    hide_signature();
    let Some((full_path, content)) = active_file_snapshot() else {
        return;
    };
    let root = super::current_project_root();
    let resource = full_path.components().any(|c| c.as_os_str() == "resources")
        && !super::has_dirty_path(|p| p.starts_with(&root));
    let native = full_path.ends_with("index.d.ts");
    let candidate = native
        || matches!(
            full_path.extension().and_then(|e| e.to_str()),
            Some("cpp" | "cc" | "cxx")
        );
    let buffers = candidate.then(|| {
        state().with_untracked(|s| {
            s.files
                .iter()
                .filter(|f| f.dirty)
                .filter_map(|f| Some((f.full_path.clone(), f.content.as_ref()?.to_string())))
                .collect()
        })
    });
    let cpp = matches!(LanguageId::builtin(&full_path), Some(LanguageId::Cpp)).then(|| {
        state().with_untracked(|s| {
            let mut files = Vec::new();
            let mut open = Vec::new();
            for f in &s.files {
                if f.language == LanguageId::Cpp && f.full_path.starts_with(&root) {
                    files.push(f.full_path.clone());
                    if let Some(text) = &f.content {
                        open.push((f.full_path.clone(), text.to_string()));
                    }
                }
            }
            (files, open)
        })
    });
    request(
        Query::Actions,
        app_services(),
        &full_path,
        &content,
        move |services, path, text, _| {
            let mut edit = None;
            if let Some(buffers) = buffers {
                match services.cpp.binding_edit(path, text, range.start, &buffers) {
                    Ok(value) => edit = value,
                    Err(err) => log::warn!("NAPI action unavailable: {err}"),
                }
            }
            let mut actions = match services.lsp.code_actions(path, text, range) {
                Err(err) if edit.is_some() => {
                    log::warn!("Language server actions unavailable: {err}");
                    Vec::new()
                }
                other => other?,
            };
            if let Some((files, buffers)) = &cpp
                && let Some(language) = services.lsp.cpp_language()
            {
                let docs = buffers
                    .iter()
                    .map(|(file, content)| open_deveco_core::cpp::Document {
                        path: file.as_path(),
                        text: content.as_str(),
                    })
                    .collect::<Vec<_>>();
                for kind in [
                    open_deveco_core::cpp::RefactorKind::DefineInline,
                    open_deveco_core::cpp::RefactorKind::DefineOutline,
                    open_deveco_core::cpp::RefactorKind::ExpandAuto,
                    open_deveco_core::cpp::RefactorKind::Inline,
                    open_deveco_core::cpp::RefactorKind::SwapIfBranches,
                    open_deveco_core::cpp::RefactorKind::ConvertRawString,
                    open_deveco_core::cpp::RefactorKind::AddUsing,
                    open_deveco_core::cpp::RefactorKind::RemoveUsing,
                ] {
                    if let Ok(edit) = language.refactor(&root, path, files, &docs, range, kind, "")
                        && !edit.is_empty()
                    {
                        actions.push(CodeAction {
                            title: crate::i18n::tr(super::cpp::refactor_key(kind))().to_string(),
                            kind: Some("refactor.cpp".into()),
                            edit: Some(edit),
                            is_preferred: matches!(
                                kind,
                                open_deveco_core::cpp::RefactorKind::ExpandAuto
                                    | open_deveco_core::cpp::RefactorKind::SwapIfBranches
                            ),
                        });
                    }
                }
            }
            let unused = if resource {
                services
                    .project
                    .unused_resources(&root)?
                    .into_iter()
                    .filter(|r| {
                        r.file == path
                            && (range.start.line..=range.end.line)
                                .contains(&r.line.saturating_sub(1))
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            Ok((actions, edit, unused))
        },
        move |result| match result {
            Ok((actions, edit, unused)) => publish_actions(actions, edit, unused, native),
            Err(e) => super::set_status_custom(e.to_string()),
        },
    );
}

fn publish_actions(
    mut actions: Vec<CodeAction>,
    edit: Option<BindingEdit>,
    unused: Vec<UnusedResource>,
    native: bool,
) {
    for action in &mut actions {
        crate::i18n::localize_resource_action(action);
        if action.kind.as_deref() == Some("quickfix.ohos.canIUse")
            && let Some(test) = action.title.strip_prefix("Wrap with ")
        {
            action.title = format!("{} {test}", nsh_core::t!("migration.wrap"));
        }
        if action.kind.as_deref() == Some("quickfix.ohos.replace")
            && let Some((old, new)) = action
                .title
                .strip_prefix("Replace ")
                .and_then(|s| s.split_once(" with "))
        {
            action.title = format!("{} · {old} → {new}", nsh_core::t!("migration.replace"));
        }
        if action.kind.as_deref() == Some("quickfix.ohos.permission")
            && let Some(permission) = action
                .title
                .strip_prefix("Complete reason and usedScene for ")
        {
            action.title = format!("{} · {permission}", nsh_core::t!("inspection.permission"));
        }
    }
    // Insert before assigning resource indices. The shared popup preserves
    // preferred quick-fix order, so Return can apply the binding directly.
    if edit.is_some() {
        let key = if native {
            "menu.native_implementation"
        } else {
            "menu.native_declaration"
        };
        actions.insert(
            0,
            CodeAction {
                title: nsh_core::t!(key).to_string(),
                kind: Some("quickfix.napi".into()),
                edit: None,
                is_preferred: true,
            },
        );
    }
    let mut entries = Vec::new();
    for row in unused {
        entries.push((actions.len(), row.clone()));
        actions.push(CodeAction {
            title: format!(
                "{} · {}.{}",
                nsh_core::t!("inspection.remove_unused"),
                row.kind,
                row.name
            ),
            kind: Some("quickfix.ohos.unused".into()),
            edit: None,
            is_preferred: false,
        });
    }
    super::inspection::report().update(|s| s.editor_actions = entries);
    state().update(|s| {
        s.binding_edit = edit;
        if actions.is_empty() {
            s.status_message = StatusText::Key("status.no_code_actions");
            s.showing_actions = false;
            s.code_actions.clear();
        } else {
            s.status_message = StatusText::Custom(
                format!("{}: {}", nsh_core::t!("status.code_actions"), actions.len()).into(),
            );
            s.code_actions = actions;
            s.showing_actions = true;
        }
    })
}

pub(crate) fn editor_history_available(redo: bool) -> bool {
    history::editor_history_available(redo)
}

pub fn showing_actions() -> bool {
    state().with(|s| s.showing_actions)
}

pub fn request_code_actions_at_cursor() {
    let (line, column) = cursor_position();
    let pos = TextPosition { line, column };
    request_code_actions(TextRange {
        start: pos,
        end: pos,
    });
}

pub fn code_actions() -> Vec<CodeAction> {
    state().with(|s| s.code_actions.clone())
}

/// Display the edits the server resolved. Never run a command or read an
/// unopened document just because the user moved to a different proposal.
pub(crate) fn action_preview(index: usize) -> String {
    state().with(|s| {
        if index == 0
            && let Some(binding) = &s.binding_edit
        {
            return format!(
                "{}\n{}",
                binding.file.display(),
                binding.after.chars().take(1600).collect::<String>()
            );
        }
        let Some(action) = s.code_actions.get(index) else {
            return String::new();
        };
        let Some(workspace) = action.edit.as_ref().filter(|edit| !edit.is_empty()) else {
            return action.title.clone();
        };
        let mut lines = Vec::new();
        for file in &workspace.file_edits {
            let name = file.file.file_name().unwrap_or_default().to_string_lossy();
            for edit in &file.edits {
                let p = edit.range.start;
                let insert = edit.new_text.chars().take(200).collect::<String>();
                lines.push(format!(
                    "{}:{}:{} → {}",
                    name,
                    p.line.saturating_add(1),
                    p.column.saturating_add(1),
                    insert
                ));
                if lines.len() >= 8 {
                    lines.push("…".into());
                    return lines.join("\n");
                }
            }
        }
        lines.join("\n")
    })
}

pub fn close_code_actions() {
    Query::Actions.cancel();
    super::inspection::report().update(|s| s.editor_actions.clear());
    state().update(|s| {
        s.showing_actions = false;
        s.code_actions.clear();
        s.binding_edit = None;
    });
}

fn apply_binding(edit: open_deveco_core::BindingEdit) -> bool {
    super::open_tab_by_path(&edit.file);
    let change = state().with_untracked(|s| {
        let index = s.active_file_index?;
        let f = s.files.get(index)?;
        let before = f.content.as_ref()?;
        if f.full_path != edit.file || before.as_str() != edit.before {
            return None;
        }
        Some(PluginBuffer {
            index,
            path: f.full_path.clone(),
            before: before.clone(),
            after: edit.after.into(),
            was_dirty: f.dirty,
            after_dirty: true,
            was_open: true,
            disk: false,
        })
    });
    if !change.is_some_and(|buffer| apply_buffers(vec![buffer], EditOrigin::Binding(edit.cursor))) {
        return false;
    }
    super::open_diagnostic_location(edit.file, edit.cursor.line + 1, edit.cursor.column + 1);
    true
}

pub fn apply_code_action(index: usize) {
    let Some(action) = state().with(|s| s.code_actions.get(index).cloned()) else {
        return;
    };
    if index == 0
        && let Some(binding) = state().with_untracked(|s| s.binding_edit.clone())
    {
        close_code_actions();
        if !apply_binding(binding) {
            state().update(|s| s.status_message = StatusText::Key("status.binding_changed"));
        }
        return;
    }
    let row = super::inspection::report().with_untracked(|s| {
        s.editor_actions
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, r)| r.clone())
    });
    close_code_actions();
    if let Some(row) = row {
        super::inspection::prepare_cleanup(vec![row]);
        return;
    }
    let Some(edit) = action.edit else {
        state().update(|s| {
            s.status_message = StatusText::Custom(
                format!("{}: {}", nsh_core::t!("status.code_actions"), action.title).into(),
            );
        });
        return;
    };
    if edit.snapshot.is_some() {
        refactor::preview_code_action(action.title, edit);
        return;
    }
    if action.kind.as_deref() == Some("quickfix.i18n") {
        match apply_resource_fix(&edit) {
            Ok(()) => set_status_custom(format!(
                "{} · {}",
                nsh_core::t!("status.code_action_applied"),
                action.title
            )),
            Err(error) => set_status_custom(format!(
                "{} · {error}",
                nsh_core::t!("status.code_action_failed")
            )),
        }
        return;
    }
    let services = app_services();
    if action.kind.as_deref() == Some("quickfix.i18n.create") {
        if let Err(error) = check_workspace_edit(&edit) {
            set_status_custom(error);
            return;
        }
        if let [file] = edit.file_edits.as_slice()
            && let [change] = file.edits.as_slice()
            && change.range == TextRange::default()
            && let Some(folder) = file.file.parent()
            && !has_dirty_path(|p| p.starts_with(folder))
        {
            let root = current_project_root();
            let source = change.new_text.clone();
            let path = file.file.clone();
            let target = root.clone();
            crate::plugins::background_task(
                move |_| {
                    services
                        .project
                        .create_translation_file(&target, &path, &source)
                        .map(|_| path)
                        .map_err(|e| e.to_string())
                },
                move |result| {
                    if current_project_root() != root {
                        return;
                    }
                    match result {
                        Ok(path) => {
                            files_written(std::slice::from_ref(&path));
                            open_tab_by_path(&path);
                            inspection::changed();
                        }
                        Err(error) => set_status_custom(error),
                    }
                },
            );
        } else {
            set_status_custom(nsh_core::t!("inspection.changed").to_string());
        }
        return;
    }
    match apply_workspace_edit(&services, edit, &nsh_core::t!("status.code_action_applied")) {
        Ok(_) => {
            state().update(|s| {
                s.status_message = StatusText::Custom(
                    format!(
                        "{}: {}",
                        nsh_core::t!("status.code_action_applied"),
                        action.title
                    )
                    .into(),
                );
            });
        }
        Err(err) => {
            state().update(|s| {
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.code_action_failed")).into(),
                );
                push_log(s, format!("[lsp] {}", s.status_message.resolve()));
            });
        }
    }
}

// Resource edits replace the current buffer. Use the inspection undo stack so
// Problems refreshes immediately and a tab switch cannot write a closed file.
fn apply_resource_fix(edit: &WorkspaceEdit) -> Result<(), String> {
    let stale = || nsh_core::t!("inspection.changed").to_string();
    let [change] = edit.file_edits.as_slice() else {
        return Err(stale());
    };
    let input = state().with_untracked(|s| {
        let index = s.active_file_index?;
        let file = s.files.get(index)?;
        if file.full_path != change.file || !s.open_tabs.contains(&index) {
            return None;
        }
        Some((index, file.content.clone()?, file.dirty))
    });
    let (index, before, was_dirty) = input.ok_or_else(stale)?;
    let after = TextEdit::apply_all(&before, &change.edits).map_err(|err| err.to_string())?;
    if !apply_inspection(vec![PluginBuffer {
        disk: false,
        path: change.file.clone(),
        index,
        before,
        after: after.into(),
        was_dirty,
        after_dirty: true,
        was_open: true,
    }]) {
        return Err(stale());
    }
    Ok(())
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub enum WorkspaceSymbolStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Failed(SharedString),
}

pub fn show_workspace_symbol_modal() -> bool {
    state().with(|s| s.show_workspace_symbol_modal)
}

pub fn workspace_symbol_query() -> String {
    state().with(|s| s.workspace_symbol_query.clone())
}

pub fn workspace_symbol_results() -> Vec<WorkspaceSymbol> {
    state().with(|s| s.workspace_symbol_results.clone())
}

pub fn workspace_symbol_status() -> WorkspaceSymbolStatus {
    state().with(|s| s.workspace_symbol_status.clone())
}

fn normalize_symbol_error(error: &str) -> String {
    error.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorkspaceSymbolLocation {
    pub prefix: String,
    pub file_line: String,
    pub full: String,
}

fn normalize_slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn module_rel_path<'a>(
    file: &Path,
    root: &Path,
    modules: &'a [open_deveco_core::ModuleInfo],
) -> Option<(&'a open_deveco_core::ModuleInfo, String)> {
    let mut best: Option<(&open_deveco_core::ModuleInfo, usize, String)> = None;
    for module in modules {
        if module.root.as_os_str().is_empty() {
            continue;
        }
        let candidate_root = if module.root.is_absolute() || root.as_os_str().is_empty() {
            module.root.clone()
        } else {
            root.join(&module.root)
        };
        if let Some(rel) = open_deveco_core::path::to_posix_rel_path(&candidate_root, file) {
            let depth = normalize_slashes(&candidate_root)
                .split('/')
                .filter(|s| !s.is_empty())
                .count();
            if best
                .as_ref()
                .is_none_or(|(_, best_depth, _)| depth > *best_depth)
            {
                best = Some((module, depth, rel));
            }
        }
    }
    best.map(|(m, _, rel)| (m, rel))
}

pub(crate) fn workspace_symbol_location(
    symbol: &WorkspaceSymbol,
    root: &Path,
    modules: &[open_deveco_core::ModuleInfo],
) -> WorkspaceSymbolLocation {
    let line = symbol.range.start.line + 1;
    let file_name = symbol
        .file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let file_line = format!("{file_name}:{line}");
    let full = format!("{}:{line}", normalize_slashes(&symbol.file));

    let prefix = if let Some((module, mod_rel)) = module_rel_path(&symbol.file, root, modules) {
        let dir = mod_rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        match (module.name.is_empty(), dir.is_empty()) {
            (false, true) => format!("{}/", module.name),
            (false, false) => format!("{}/{dir}/", module.name),
            (true, true) => String::new(),
            (true, false) => format!("{dir}/"),
        }
    } else if !root.as_os_str().is_empty()
        && let Some(rel) = open_deveco_core::path::to_posix_rel_path(root, &symbol.file)
    {
        let dir = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        }
    } else {
        let parent = symbol
            .file
            .parent()
            .map(normalize_slashes)
            .unwrap_or_default();
        if parent.is_empty() {
            String::new()
        } else if parent.ends_with('/') {
            parent
        } else {
            format!("{parent}/")
        }
    };

    WorkspaceSymbolLocation {
        prefix,
        file_line,
        full,
    }
}

#[cfg(test)]
pub(crate) fn seed_workspace_symbol_fixture(
    root: PathBuf,
    modules: Vec<open_deveco_core::ModuleInfo>,
    files: Vec<PathBuf>,
) {
    let content: SharedString = "struct HomePage {}\n".repeat(12).into();
    state().update(|s| {
        s.screen = AppScreen::Workspace;
        s.project.root = root.clone();
        s.project.modules = modules;
        s.files = files
            .iter()
            .map(|full_path| {
                let rel = open_deveco_core::path::to_posix_rel_path(&root, full_path)
                    .unwrap_or_else(|| normalize_slashes(full_path));
                let display_name = full_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_owned();
                FileEntry {
                    full_path: full_path.clone(),
                    path: rel.into(),
                    display_name: display_name.into(),
                    language: LanguageId::ArkTs,
                    content: Some(content.clone()),
                    dirty: false,
                    pinned: false,
                }
            })
            .collect();
        s.open_tabs = (0..s.files.len()).collect();
        s.active_file_index = None;
        s.workspace_symbol_query.clear();
        s.workspace_symbol_results.clear();
        set_workspace_symbol_labels(Vec::new());
        s.workspace_symbol_status = WorkspaceSymbolStatus::Idle;
        s.show_workspace_symbol_modal = false;
    });
}

/// Refresh only the currently visible documents and inventory after Power
/// Save Mode exits; coalesced pending lanes run through the query scheduler.
pub(super) fn resume_after_power_save() {
    if super::requests::Query::CompanionAnalysis.has_pending() {
        set_analysis_pending(false, true);
    }
    let services = app_services();
    state().with_untracked(|s| schedule_active_analysis(&services, s));
    update_plugin_inventory();
}

/// Revoke old index entries immediately and schedule parsing off the UI thread.
pub(super) fn update_plugin_inventory() {
    Query::Index.cancel();
    if super::power_save::enabled() {
        return;
    }
    let services = app_services();
    let catalog = services.plugins.catalog();
    let index = catalog.languages.iter().any(|l| l.index_workspace);
    let Some((root, paths)) = state().with(|s| {
        (s.screen == AppScreen::Workspace).then(|| {
            (
                s.project.root.clone(),
                if index {
                    s.files
                        .iter()
                        .filter(|f| plugin_target(f, &catalog))
                        .map(|f| f.full_path.clone())
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                },
            )
        })
    }) else {
        return;
    };
    let enabled = !paths.is_empty();
    services.lsp.set_workspace_files(&root, paths);
    if enabled {
        let generation = catalog.generation;
        Query::Index.schedule(
            move |plugins, ticket| {
                if plugins.catalog().generation != generation {
                    return Ok(0);
                }
                services
                    .lsp
                    .index_workspace_with_progress(&ticket)
                    .map_err(|e| e.to_string())
            },
            move |result| {
                if app_services().plugins.catalog().generation != generation {
                    return;
                }
                if let Err(error) = result {
                    log::warn!("Plugin indexing: {error}");
                    return;
                }
                if state().with(|s| {
                    s.screen == AppScreen::Workspace
                        && s.project.root == root
                        && (s.show_workspace_symbol_modal || crate::plugins::everywhere_open())
                }) {
                    set_workspace_symbol_query(workspace_symbol_query());
                }
            },
        );
    }
}

pub fn open_workspace_symbol_modal() {
    set_workspace_symbol_labels(Vec::new());
    state().update(|s| {
        s.show_workspace_symbol_modal = true;
        s.workspace_symbol_results.clear();
        s.workspace_symbol_status = WorkspaceSymbolStatus::Loading;
    });
    set_workspace_symbol_query(String::new());
}

pub fn close_workspace_symbol_modal() {
    Query::Workspace.cancel();
    state().update(|s| {
        s.show_workspace_symbol_modal = false;
        s.workspace_symbol_status = WorkspaceSymbolStatus::Idle;
    });
}

pub fn retry_workspace_symbol_search() {
    let (open, query) = state().with_untracked(|s| {
        (
            s.show_workspace_symbol_modal,
            s.workspace_symbol_query.clone(),
        )
    });
    if open {
        set_workspace_symbol_query(query);
    }
}

pub fn set_workspace_symbol_query(query: String) {
    let services = app_services();
    let generation = services.plugins.catalog().generation;
    let root = state().with_untracked(|s| s.project.root.clone());
    state().update(|s| {
        if s.workspace_symbol_query != query {
            s.workspace_symbol_results.clear();
            set_workspace_symbol_labels(Vec::new());
        }
        s.workspace_symbol_query = query.clone();
        s.workspace_symbol_status = WorkspaceSymbolStatus::Loading;
    });
    let worker_query = query.clone();
    let fuzzy = crate::plugins::everywhere_open();
    Query::Workspace.schedule(
        move |_, _| {
            let symbols = services
                .lsp
                .workspace_symbols_labeled(&worker_query)
                .map_err(|e| e.to_string())?;
            // A provider may implement only substring matching. Its full inventory
            // lets Search Everywhere match initials without changing Go to Symbol.
            if fuzzy && symbols.is_empty() && !worker_query.is_empty() {
                services
                    .lsp
                    .workspace_symbols_labeled("")
                    .map_err(|e| e.to_string())
            } else {
                Ok(symbols)
            }
        },
        move |result| {
            if app_services().plugins.catalog().generation != generation {
                return;
            }
            let mut matched = false;
            let mut pending_labels: Option<Vec<Option<open_deveco_core::CodeLabel>>> = None;
            state().update(|s| {
                if s.screen != AppScreen::Workspace
                    || !(s.show_workspace_symbol_modal || crate::plugins::everywhere_open())
                    || s.project.root != root
                    || s.workspace_symbol_query != query
                {
                    return;
                }
                matched = true;
                match result {
                    Ok(pairs) => {
                        let (items, labels): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
                        s.workspace_symbol_results = items;
                        pending_labels = Some(labels);
                        s.workspace_symbol_status = WorkspaceSymbolStatus::Ready;
                    }
                    Err(error) => {
                        s.workspace_symbol_results.clear();
                        pending_labels = Some(Vec::new());
                        let detail = normalize_symbol_error(&error);
                        let message = if detail.is_empty() {
                            nsh_core::t!("modals.workspace_symbol_failed_unknown")
                        } else {
                            nsh_core::t!("modals.workspace_symbol_failed", error = detail)
                        };
                        s.workspace_symbol_status = WorkspaceSymbolStatus::Failed(message.into());
                        push_log(
                            s,
                            format!("[lsp] {}: {error}", nsh_core::t!("activity.symbols")),
                        );
                    }
                }
            });
            if matched && let Some(labels) = pending_labels {
                set_workspace_symbol_labels(labels);
            }
        },
    );
}

pub fn jump_to_workspace_symbol(index: usize) {
    let Some(symbol) = state().with(|s| s.workspace_symbol_results.get(index).cloned()) else {
        return;
    };
    close_workspace_symbol_modal();
    open_diagnostic_location(
        symbol.file,
        symbol.range.start.line + 1,
        symbol.range.start.column + 1,
    );
}

#[derive(Clone)]
pub(super) struct PluginBuffer {
    pub(super) index: usize,
    pub(super) path: PathBuf,
    pub(super) before: SharedString,
    pub(super) after: SharedString,
    pub(super) was_dirty: bool,
    pub(super) after_dirty: bool,
    pub(super) was_open: bool,
    /// Native edits to files that were not open are written to disk and have
    /// no buffer transition to replay locally.
    pub(super) disk: bool,
}

#[derive(Clone, Copy)]
enum EditOrigin {
    Workspace,
    Binding(TextPosition),
    Kit,
}

#[derive(Clone)]
pub(super) struct PluginUndo {
    origin: EditOrigin,
    generation: u64,
    inventory: Option<i64>,
    root: PathBuf,
    pub(super) label: String,
    pub(super) changes: Vec<PluginBuffer>,
}

#[derive(Debug)]
enum PluginEditIssue {
    Stale,
    Invalid(String),
}

impl PluginUndo {
    pub(super) fn rebind(&mut self, files: &[FileEntry]) -> bool {
        for change in &mut self.changes {
            if let Some(index) = files.iter().position(|f| f.full_path == change.path) {
                change.index = index;
            } else if change.disk {
                change.index = usize::MAX;
            } else {
                return false;
            }
        }
        true
    }

    pub(super) fn contains(&self, path: &Path) -> bool {
        self.changes.iter().any(|b| b.path == path)
    }

    fn available(&self, s: &IdeState) -> bool {
        s.screen == AppScreen::Workspace
            && self.root == s.project.root
            && self.changes.iter().all(|b| {
                !super::source::blocked(s, &b.path)
                    && s.open_tabs.contains(&b.index)
                    && s.files.get(b.index).is_some_and(|file| {
                        file.full_path == b.path && file.content.as_ref() == Some(&b.after)
                    })
            })
    }

    /// Stage every replacement from the immutable pre-edit snapshot. Reject
    /// a stale input even if the provider chose not to edit that input.
    fn prepare(
        s: &IdeState,
        edit: &WorkspaceEdit,
        catalog: &Catalog,
    ) -> Result<Self, PluginEditIssue> {
        use PluginEditIssue::Stale;
        let snapshot = edit.snapshot.as_ref().ok_or(Stale)?;
        if s.screen != AppScreen::Workspace || snapshot.root.as_ref() != Some(&s.project.root) {
            return Err(Stale);
        }
        let mut opened = std::collections::BTreeMap::new();
        for (path, (version, text)) in &snapshot.documents {
            if !path.starts_with(&s.project.root)
                || path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(Stale);
            }
            let (idx, file) = s
                .files
                .iter()
                .enumerate()
                .find(|(_, f)| f.full_path == *path && plugin_target(f, catalog))
                .ok_or(Stale)?;
            let was_open = s.open_tabs.contains(&idx);
            let before = if *version < 0 {
                if was_open || file.dirty || snapshot.inventory_revision != version.checked_neg() {
                    return Err(Stale);
                }
                SharedString::from(text.clone())
            } else {
                if !was_open {
                    return Err(Stale);
                }
                file.content
                    .as_ref()
                    .filter(|c| c.as_str() == text)
                    .ok_or(Stale)?
                    .clone()
            };
            opened.insert(path, (idx, before, file.dirty, was_open));
        }
        let mut changes = Vec::new();
        for item in &edit.file_edits {
            let (index, before, was_dirty, was_open) = opened.remove(&item.file).ok_or(Stale)?;
            let after = TextEdit::apply_all(before.as_str(), &item.edits)
                .map_err(|e| PluginEditIssue::Invalid(e.to_string()))?;
            if after != before.as_str() {
                changes.push(PluginBuffer {
                    index,
                    path: item.file.clone(),
                    before,
                    after: after.into(),
                    was_dirty,
                    after_dirty: true,
                    was_open,
                    disk: false,
                });
            }
        }
        Ok(Self {
            root: s.project.root.clone(),
            generation: snapshot.generation,
            inventory: snapshot.inventory_revision,
            origin: EditOrigin::Workspace,
            label: String::new(),
            changes,
        })
    }

    /// No fallible work or external side effects between buffer assignments.
    fn commit(&self, s: &mut IdeState, undo: bool) -> Vec<super::debug::BreakpointEditSync> {
        let mut bp_syncs = Vec::new();
        if matches!(self.origin, EditOrigin::Kit) {
            s.status_message = StatusText::Key(if undo {
                "inspection.undone"
            } else {
                "kit.applied"
            });
        }
        if matches!(self.origin, EditOrigin::Kit)
            && self
                .changes
                .iter()
                .any(|b| Some(b.index) == s.active_file_index)
        {
            // Recreate the controlled editor so the same replacement cannot
            // be undone a second time by its single-file undo history.
            s.binding_revision = s.binding_revision.wrapping_add(1);
        }
        if let EditOrigin::Binding(cursor) = self.origin
            && s.active_file_index == Some(self.changes[0].index)
        {
            // The controlled editor records replacements as local edits. A binding
            // transaction already owns this replacement, including its undo/redo.
            s.binding_revision = s.binding_revision.wrapping_add(1);
            let line = if undo {
                cursor
                    .line
                    .min(self.changes[0].before.lines().count().saturating_sub(1) as u32)
            } else {
                cursor.line
            };
            s.pending_jump = Some((line, if undo { 0 } else { cursor.column }));
        }
        for change in &self.changes {
            if change.disk {
                let mut updated_pair = None;
                let open = s.open_tabs.contains(&change.index);
                if let Some(file) = s.files.get_mut(change.index)
                    && open
                {
                    if undo && file.content.as_deref() == Some(change.after.as_str()) {
                        file.content = Some(change.before.clone());
                        file.dirty = change.was_dirty;
                        updated_pair = Some((change.after.as_str(), change.before.as_str()));
                    } else if !undo && file.content.as_deref() == Some(change.before.as_str()) {
                        file.content = Some(change.after.clone());
                        file.dirty = change.after_dirty;
                        updated_pair = Some((change.before.as_str(), change.after.as_str()));
                    }
                } else {
                    updated_pair = Some(if undo {
                        (change.after.as_str(), change.before.as_str())
                    } else {
                        (change.before.as_str(), change.after.as_str())
                    });
                }
                if let Some((old_text, new_text)) = updated_pair
                    && let Some(sync) = super::debug::migrate_breakpoints_on_edit(
                        s,
                        &change.path,
                        old_text,
                        new_text,
                        true,
                    )
                {
                    bp_syncs.push(sync);
                }
                continue;
            }
            let kept_elsewhere = s
                .groups
                .group_ids()
                .into_iter()
                .any(|id| s.pane_index(id) == Some(change.index));
            let (path, prev_content) = {
                let file = &mut s.files[change.index];
                let path = file.full_path.clone();
                let prev = file.content.clone();
                if undo {
                    // A save after the refactor made the new text the disk copy.
                    file.dirty = change.was_dirty || !file.dirty;
                    file.content = Some(change.before.clone());
                    if !change.was_open
                        && !file.dirty
                        && !file.pinned
                        && s.active_file_index != Some(change.index)
                        && !kept_elsewhere
                    {
                        s.open_tabs.retain(|idx| *idx != change.index);
                        file.content = None;
                    }
                } else {
                    if !s.open_tabs.contains(&change.index) {
                        s.open_tabs.push(change.index);
                    }
                    file.dirty = change.after_dirty;
                    file.content = Some(change.after.clone());
                }
                (path, prev)
            };
            let (old_text, new_text) = if undo {
                (
                    prev_content.as_deref().unwrap_or(change.after.as_str()),
                    change.before.as_str(),
                )
            } else {
                (
                    prev_content.as_deref().unwrap_or(change.before.as_str()),
                    change.after.as_str(),
                )
            };
            if let Some(sync) =
                super::debug::migrate_breakpoints_on_edit(s, &path, old_text, new_text, true)
            {
                bp_syncs.push(sync);
            }
        }
        bp_syncs
    }

    fn notify(&self, services: &AppServices, s: &mut IdeState) {
        s.reference_workspace.clear();
        s.reference_results.clear();
        s.workspace_symbol_results.clear();
        set_workspace_symbol_labels(Vec::new());
        s.workspace_symbol_status = WorkspaceSymbolStatus::Idle;
        s.code_actions.clear();
        s.binding_edit = None;
        s.showing_actions = false;
        let catalog = services.plugins.catalog();
        let mut secondary = Vec::new();
        for change in &self.changes {
            let Some(file) = s.files.get(change.index) else {
                continue;
            };
            if change.disk && !s.open_tabs.contains(&change.index) {
                continue;
            }
            let Some(text) = file.content.as_deref() else {
                if let Err(err) = services.lsp.close_document(&change.path) {
                    log::warn!("LSP undo close: {err}");
                }
                continue;
            };
            if let Err(err) = services
                .lsp
                .change_document(&change.path, file.language, text)
            {
                log::warn!("LSP update after refactoring: {err}");
            }
            if s.active_file_index != Some(change.index)
                && (catalog
                    .language_for_path(&change.path)
                    .is_some_and(has_symbols)
                    || catalog
                        .providers_for_path(&change.path)
                        .into_iter()
                        .any(|p| p.adapter.is_empty() && has_symbols(p)))
            {
                secondary.push((change.path.clone(), text.to_owned()));
            }
        }
        if !secondary.is_empty() {
            let generation = catalog.generation;
            let lsp = services.lsp.clone();
            // Reindexing the edited buffers is independent of the disk index.
            let (id, task) = super::tasks::start_reindex();
            crate::plugins::background_task(
                move |plugins| {
                    let count = secondary.len();
                    for (index, (path, text)) in secondary.into_iter().enumerate() {
                        if task.report(index, count).is_err()
                            || plugins.catalog().generation != generation
                        {
                            break;
                        }
                        if let Err(err) = lsp.document_symbols(&path, &text) {
                            log::warn!("LSP reindex after refactoring: {err}");
                        }
                    }
                    Ok(())
                },
                move |result| {
                    super::tasks::finish(id);
                    if let Err(err) = result {
                        log::warn!("LSP reindex task: {err}");
                    }
                },
            );
        }
        refresh_active_lsp_analysis(services, s);
    }
}

/// Publish local fixes as a single undo step. Leave unopened files in
/// editor buffers for review without ever writing to disk.
pub(super) fn apply_inspection(changes: Vec<PluginBuffer>) -> bool {
    apply_buffers(changes, EditOrigin::Workspace)
}

pub(super) fn apply_kit(changes: Vec<PluginBuffer>) -> bool {
    apply_buffers(changes, EditOrigin::Kit)
}

fn apply_buffers(changes: Vec<PluginBuffer>, origin: EditOrigin) -> bool {
    let services = app_services();
    let generation = services.plugins.catalog().generation;
    let mut applied = false;
    let mut bp_syncs = Vec::new();
    state().update(|s| {
        if s.screen != AppScreen::Workspace
            || changes.iter().any(|c| {
                !s.files.get(c.index).is_some_and(|f| {
                    !super::format::read_only(s, f)
                        && f.full_path == c.path
                        && f.dirty == c.was_dirty
                        && s.open_tabs.contains(&c.index) == c.was_open
                        && match &f.content {
                            Some(text) => std::ptr::eq(c.before.as_str(), text.as_str()),
                            None => !c.was_open && !f.dirty,
                        }
                })
            })
        {
            return;
        }
        let batch = PluginUndo {
            origin,
            generation,
            root: s.project.root.clone(),
            inventory: None,
            label: String::new(),
            changes,
        };
        bp_syncs = batch.commit(s, false);
        batch.notify(&services, s);
        s.plugin_undo
            .get_or_insert_with(Default::default)
            .record(batch);
        applied = true;
    });
    super::debug::apply_breakpoint_edit_syncs(bp_syncs);
    if applied {
        super::inspection::changed();
    }
    applied
}

pub(crate) use history::can_undo_kit;
pub use history::{
    can_redo_plugin_workspace_edit, can_undo_plugin_workspace_edit, cancel_undo_prompt,
    confirm_undo_prompt, redo_plugin_workspace_edit, request_undo_plugin_workspace_edit,
    undo_plugin_workspace_edit, undo_prompt, undo_prompt_visible,
};

fn apply_plugin_edit(services: &AppServices, edit: &WorkspaceEdit) -> Result<usize, String> {
    apply_plugin_edit_labeled(services, edit, "")
}

fn apply_plugin_edit_labeled(
    services: &AppServices,
    edit: &WorkspaceEdit,
    label: &str,
) -> Result<usize, String> {
    // Validate the whole request at the UI boundary, including closed targets.
    // Snapshot validation below must also run without a reactive runtime.
    check_workspace_edit(edit)?;
    let mut prepared = state()
        .with(|s| PluginUndo::prepare(s, edit, &services.plugins.catalog()))
        .map_err(|issue| match issue {
            PluginEditIssue::Stale => nsh_core::t!("refactor.stale"),
            PluginEditIssue::Invalid(detail) => detail,
        })?;
    prepared.label = label.to_owned();
    let count = prepared.changes.len();
    if count == 0 {
        return Ok(0);
    }
    // The UI is serialized on this thread. Check LSP revisions, scope and
    // catalog generation after staging and immediately before publishing.
    services
        .lsp
        .validate_workspace_edit(edit)
        .map_err(|e| e.to_string())?;
    if edit
        .snapshot
        .as_ref()
        .is_none_or(|snapshot| snapshot.generation != services.plugins.catalog().generation)
    {
        return Err(nsh_core::t!("refactor.stale"));
    }
    let mut bp_syncs = Vec::new();
    state().update(|s| {
        bp_syncs = prepared.commit(s, false);
        prepared.notify(services, s);
        s.plugin_undo
            .get_or_insert_with(Default::default)
            .record(prepared);
    });
    super::debug::apply_breakpoint_edit_syncs(bp_syncs);
    Ok(count)
}

/// Apply the selected subset of a Refactoring Preview. Snapshot edits remain
/// memory-only; native edits use the checked workspace path and enter the
/// same undo history with the preview title as their label.
pub(crate) fn apply_preview_workspace_edit(
    services: &AppServices,
    edit: WorkspaceEdit,
    label: &str,
    expected_name: Option<&str>,
) -> Result<usize, String> {
    if edit.snapshot.is_some() {
        apply_plugin_edit_labeled(services, &edit, label)
    } else {
        apply_checked_edit_labeled(services, edit, label, expected_name, Some(label))
    }
}

struct PreparedEdit {
    file: PathBuf,
    original: String,
    updated: String,
    open: bool,
    index: usize,
    was_dirty: bool,
}

fn check_workspace_edit(edit: &WorkspaceEdit) -> Result<(), String> {
    state().with_untracked(|s| {
        super::source::check_writable(s, edit.file_edits.iter().map(|f| f.file.as_path()))
    })
}

/// 多文件安全应用 `WorkspaceEdit`：先校验全部编辑再写入磁盘（失败回滚），
/// 打开中的文件更新内存缓冲并记录本地历史快照。
pub fn apply_workspace_edit(
    services: &AppServices,
    edit: WorkspaceEdit,
    reason: &str,
) -> Result<usize, String> {
    apply_checked_edit(services, edit, reason, None)
}

fn names_unchanged(text: &str, edits: &[TextEdit], name: &str) -> bool {
    TextRange::byte_ranges(text, edits.iter().map(|e| e.range))
        .is_ok_and(|ranges| ranges.into_iter().all(|span| &text[span] == name))
}

fn apply_checked_edit(
    services: &AppServices,
    edit: WorkspaceEdit,
    reason: &str,
    expected_name: Option<&str>,
) -> Result<usize, String> {
    apply_checked_edit_labeled(services, edit, reason, expected_name, None)
}

fn apply_checked_edit_labeled(
    services: &AppServices,
    edit: WorkspaceEdit,
    reason: &str,
    expected_name: Option<&str>,
    label: Option<&str>,
) -> Result<usize, String> {
    if edit.is_empty() {
        return Ok(0);
    }
    // Plugin edits are always memory-only. They never enter the built-in
    // adapter's legacy path that can write unopened files.
    if edit.snapshot.is_some() {
        return apply_plugin_edit_labeled(services, &edit, label.unwrap_or(""));
    }
    check_workspace_edit(&edit)?;
    let mut grouped: Vec<(PathBuf, Vec<TextEdit>)> = Vec::new();
    for file_edit in edit.file_edits {
        if let Some(existing) = grouped.iter_mut().find(|(p, _)| *p == file_edit.file) {
            existing.1.extend(file_edit.edits);
        } else {
            grouped.push((file_edit.file, file_edit.edits));
        }
    }
    let mut prepared: Vec<PreparedEdit> = Vec::new();
    for (file, edits) in grouped {
        let (open_content, index, was_dirty) = state().with(|s| {
            let found = s
                .files
                .iter()
                .enumerate()
                .find(|(_, f)| f.full_path == file);
            (
                found.and_then(|(_, f)| f.content.as_ref().map(|c| c.to_string())),
                found.map(|(i, _)| i).unwrap_or(usize::MAX),
                found.is_some_and(|(_, f)| f.dirty),
            )
        });
        let (original, open) = match open_content {
            Some(content) => (content, true),
            None => (
                services.project.read_project_file(&file).map_err(|err| {
                    format!(
                        "{} {}: {err}",
                        nsh_core::t!("status.err_read_file"),
                        file.display()
                    )
                })?,
                false,
            ),
        };
        if expected_name.is_some_and(|name| !names_unchanged(&original, &edits, name)) {
            return Err(nsh_core::t!("refactor.stale"));
        }
        let updated = TextEdit::apply_all(&original, &edits)
            .map_err(|err| format!("{}: {err}", file.display()))?;
        prepared.push(PreparedEdit {
            file,
            original,
            updated,
            open,
            index,
            was_dirty,
        });
    }

    let mut written: Vec<usize> = Vec::new();
    for (idx, item) in prepared.iter().enumerate() {
        if item.open {
            continue;
        }
        if let Err(err) = services
            .project
            .write_project_file(&item.file, &item.updated)
        {
            for &prev in written.iter().rev() {
                let _ = services
                    .project
                    .write_project_file(&prepared[prev].file, &prepared[prev].original);
            }
            return Err(format!(
                "{} {}: {err}",
                nsh_core::t!("failures.write_file"),
                item.file.display()
            ));
        }
        written.push(idx);
    }

    let applied = prepared.len();
    let reason = SharedString::from(reason.to_owned());
    let undo_label = label.unwrap_or("").to_owned();
    let file_list: Vec<(PathBuf, String, String, bool, usize, bool)> = prepared
        .into_iter()
        .map(|p| (p.file, p.original, p.updated, p.open, p.index, p.was_dirty))
        .collect();
    let mut bp_syncs = Vec::new();
    state().update(|s| {
        let mut undo_changes = Vec::new();
        for (file, original, updated, open, index, was_dirty) in &file_list {
            if !open {
                crate::plugins::saved(file);
            }
            s.local_history.push(LocalHistorySnapshot {
                file: file.clone(),
                previous_content: original.clone(),
                reason: reason.clone(),
            });
            if *open && let Some(entry) = s.files.iter_mut().find(|f| f.full_path == *file) {
                entry.content = Some(updated.clone().into());
                entry.dirty = true;
                let language = entry.language;
                let _ = services
                    .lsp
                    .change_document(file, language, updated.as_str());
            }
            if let Some(sync) =
                super::debug::migrate_breakpoints_on_edit(s, file, original, updated, true)
            {
                bp_syncs.push(sync);
            }
            let resolved = if *index == usize::MAX {
                s.files
                    .iter()
                    .position(|f| f.full_path == *file)
                    .unwrap_or(usize::MAX)
            } else {
                *index
            };
            undo_changes.push(PluginBuffer {
                index: resolved,
                path: file.clone(),
                before: original.clone().into(),
                after: updated.clone().into(),
                was_dirty: *was_dirty,
                after_dirty: true,
                was_open: *open,
                disk: !*open,
            });
        }
        if !undo_changes.is_empty() {
            let batch = PluginUndo {
                origin: EditOrigin::Workspace,
                generation: services.plugins.catalog().generation,
                root: s.project.root.clone(),
                inventory: None,
                label: undo_label.clone(),
                changes: undo_changes,
            };
            s.plugin_undo
                .get_or_insert_with(Default::default)
                .record(batch);
        }
        if s.local_history.len() > 200 {
            let overflow = s.local_history.len() - 200;
            s.local_history.drain(0..overflow);
        }
        push_log(
            s,
            format!(
                "[lsp] {}",
                nsh_core::t!(
                    "activity.applied",
                    action = reason,
                    count = applied,
                    snapshots = file_list.len()
                )
            ),
        );
        refresh_active_lsp_analysis(services, s);
    });
    super::debug::apply_breakpoint_edit_syncs(bp_syncs);
    Ok(applied)
}

pub fn restart_language_servers() {
    let services = app_services();
    let (root, toolchain) =
        state().with_untracked(|s| (s.project.root.clone(), super::current_toolchain()));
    if !root.as_os_str().is_empty() {
        services.lsp.configure_workspace(&root, &toolchain);
    }
    state().update(|s| {
        refresh_active_lsp_analysis(&services, s);
        s.status_message = StatusText::Key("status_bar.lsp_restarted");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(line: u32, start: u32, end: u32) -> TextRange {
        TextRange {
            start: TextPosition {
                line,
                column: start,
            },
            end: TextPosition { line, column: end },
        }
    }

    #[component]
    fn ReadOnlyEdit() -> impl IntoElement {
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::store::seed_plugin_editor();
        let active = PathBuf::from("active.ets");
        let dependency = PathBuf::from("entry/oh_modules/pkg/index.d.ets");
        let mut edit = WorkspaceEdit {
            file_edits: [active, dependency.clone()]
                .into_iter()
                .map(|file| FileEdit {
                    file,
                    edits: vec![TextEdit {
                        range: range(0, 0, 3),
                        new_text: "changed".into(),
                    }],
                })
                .collect(),
            ..Default::default()
        };
        // A closed dependency must be rejected before any read or write.
        let error = apply_workspace_edit(&app_services(), edit.clone(), "rename").unwrap_err();
        assert!(error.contains("Read-only preview"));
        state().update(|s| s.toolchain.sdk_path = Some("sdk".into()));
        let mut sdk_edit = edit.clone();
        sdk_edit.file_edits[1].file = PathBuf::from("sdk/ets/api/Index.d.ets");
        let error = apply_workspace_edit(&app_services(), sdk_edit, "action").unwrap_err();
        assert!(error.contains("Read-only preview"));
        state().update(|s| s.files[1].full_path = dependency.clone());
        assert!(apply_workspace_edit(&app_services(), edit.clone(), "rename").is_err());
        edit.snapshot = Some(std::sync::Arc::new(WorkspaceEditSnapshot {
            root: Some(current_project_root()),
            generation: 0,
            inventory_revision: None,
            documents: Default::default(),
        }));
        let error = apply_workspace_edit(&app_services(), edit, "plugin").unwrap_err();
        assert!(error.contains("Read-only preview"));
        state().with_untracked(|s| {
            assert!(
                s.files
                    .iter()
                    .all(|f| !f.dirty && f.content.as_deref() == Some("abc"))
            );
        });
        text("Protected batch")
    }

    #[test]
    fn mixed_workspace_edits_reject_read_only_targets_before_changing_any_buffer()
    -> Result<(), String> {
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ReadOnlyEdit,
        >()))
        .expect("Workspace edit")
        .wait_for("Protected batch")
    }

    #[test]
    fn only_auxiliary_providers_can_opt_native_documents_into_plugin_refactors() {
        let file = FileEntry {
            full_path: "example.ts".into(),
            path: "example.ts".into(),
            display_name: "example.ts".into(),
            language: LanguageId::TypeScript,
            content: None,
            dirty: false,
            pinned: false,
        };
        let mut c = Catalog {
            languages: vec![open_deveco_core::plugin::Language {
                targets: vec!["typescript".into()],
                adapter: "oxk".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!plugin_target(&file, &c));
        c.languages[0].adapter.clear();
        assert!(plugin_target(&file, &c));
        c.languages[0].targets = vec!["rust".into()];
        assert!(!plugin_target(&file, &c));
    }

    #[test]
    fn plugin_refactor_validates_all_inputs_before_commit_and_undo() {
        let mut state = IdeState {
            screen: AppScreen::Workspace,
            ..Default::default()
        };
        let mut snapshot = WorkspaceEditSnapshot {
            root: Some(state.project.root.clone()),
            generation: 1,
            inventory_revision: None,
            documents: Default::default(),
        };
        let mut edit = WorkspaceEdit::default();
        for (i, name) in ["caller.demo", "definition.demo"].into_iter().enumerate() {
            let path = state.project.root.join(name);
            state.open_tabs.push(i);
            state.files.push(FileEntry {
                full_path: path.clone(),
                path: name.into(),
                display_name: name.into(),
                language: LanguageId::Plugin,
                content: Some("🌍old".into()),
                dirty: i == 1,
                pinned: false,
            });
            snapshot
                .documents
                .insert(path.clone(), (i as i64 + 1, "🌍old".into()));
            edit.file_edits.push(FileEdit {
                file: path,
                edits: vec![TextEdit {
                    range: range(0, 2, 5),
                    new_text: "new".into(),
                }],
            });
        }
        edit.snapshot = Some(std::sync::Arc::new(snapshot));
        let original = state.files.clone();
        let mut invalid = edit.clone();
        invalid.file_edits[1].edits[0].range = range(0, 1, 5);
        assert!(PluginUndo::prepare(&state, &invalid, &Catalog::default()).is_err());
        invalid.file_edits[1].file = state.project.root.join("../outside.demo");
        assert!(PluginUndo::prepare(&state, &invalid, &Catalog::default()).is_err());
        assert_eq!(state.files, original);
        state.open_tabs.pop();
        assert!(PluginUndo::prepare(&state, &edit, &Catalog::default()).is_err());
        state.open_tabs.push(1);
        state.files[1].content = Some("changed".into());
        assert!(PluginUndo::prepare(&state, &edit, &Catalog::default()).is_err());
        state.files = original.clone();
        let batch = PluginUndo::prepare(&state, &edit, &Catalog::default()).unwrap();
        batch.commit(&mut state, false);
        assert!(
            state
                .files
                .iter()
                .all(|f| f.content.as_deref() == Some("🌍new") && f.dirty)
        );
        assert!(batch.available(&state));
        state.files[0].content = Some("typed".into());
        assert!(!batch.available(&state));
        state.files[0].content = Some("🌍new".into());
        batch.commit(&mut state, true);
        assert_eq!(state.files, original);
    }

    #[test]
    fn preview_and_undo_open_a_disk_target_without_writing_it() {
        let mut s = IdeState {
            screen: AppScreen::Workspace,
            ..Default::default()
        };
        let path = s.project.root.join("target.demo");
        s.files.push(FileEntry {
            full_path: path.clone(),
            path: "target.demo".into(),
            display_name: "target.demo".into(),
            language: LanguageId::Plugin,
            content: None,
            dirty: false,
            pinned: false,
        });
        let edit = WorkspaceEdit {
            snapshot: Some(std::sync::Arc::new(WorkspaceEditSnapshot {
                root: Some(s.project.root.clone()),
                generation: 1,
                inventory_revision: Some(4),
                documents: std::collections::BTreeMap::from([(path.clone(), (-4, "🌍old".into()))]),
            })),
            file_edits: vec![FileEdit {
                file: path,
                edits: vec![TextEdit {
                    range: range(0, 2, 5),
                    new_text: "new".into(),
                }],
            }],
        };
        let preview = PluginPreview::new(edit).unwrap();
        assert!(preview.text.contains("target.demo"));
        assert!(preview.text.contains("old") && preview.text.contains("new"));
        assert!(s.open_tabs.is_empty());
        let batch = PluginUndo::prepare(&s, &preview.edit, &Catalog::default()).unwrap();
        batch.commit(&mut s, false);
        assert_eq!(s.open_tabs, vec![0]);
        assert_eq!(s.files[0].content.as_deref(), Some("🌍new"));
        assert!(s.files[0].dirty);
        assert!(PluginUndo::prepare(&s, &preview.edit, &Catalog::default()).is_err());
        batch.commit(&mut s, true);
        assert!(s.open_tabs.is_empty());
        assert!(!s.files[0].dirty);
        assert!(s.files[0].content.is_none());
    }

    #[test]
    fn apply_text_edits_handles_multiple_non_overlapping_ranges() {
        let content = "const a = 1;\nconst b = 2;\n";
        let edits = vec![
            TextEdit {
                range: range(0, 6, 7),
                new_text: "alpha".to_owned(),
            },
            TextEdit {
                range: range(1, 6, 7),
                new_text: "beta".to_owned(),
            },
        ];
        let updated = TextEdit::apply_all(content, &edits).unwrap();
        assert_eq!(updated, "const alpha = 1;\nconst beta = 2;\n");
    }

    #[test]
    fn apply_text_edits_rejects_overlapping_or_invalid_ranges() {
        let content = "let foo = 1;\n";
        let overlapping = vec![
            TextEdit {
                range: range(0, 4, 7),
                new_text: "bar".to_owned(),
            },
            TextEdit {
                range: range(0, 5, 7),
                new_text: "baz".to_owned(),
            },
        ];
        assert!(TextEdit::apply_all(content, &overlapping).is_err());
        let out_of_bounds = vec![TextEdit {
            range: range(3, 0, 1),
            new_text: "x".to_owned(),
        }];
        assert!(TextEdit::apply_all(content, &out_of_bounds).is_err());
    }

    #[test]
    fn plugin_edits_use_utf16_columns_and_reject_split_surrogates() {
        let content = "🌍demo\r\n🚀demo";
        let edit = |start| TextEdit {
            range: range(1, start, 6),
            new_text: "done".into(),
        };
        assert_eq!(
            TextEdit::apply_all(content, &[edit(2)]).unwrap(),
            "🌍demo\r\n🚀done"
        );
        assert!(TextEdit::apply_all(content, &[edit(1)]).is_err());
    }

    #[test]
    fn outline_queries_activate_symbols_without_a_server_or_provider() {
        let mut language = open_deveco_core::plugin::Language::default();
        assert!(!has_symbols(&language));
        language.queries.outline = "(function_definition) @item".into();
        assert!(has_symbols(&language));
    }

    #[test]
    fn matching_text_after_an_edit_does_not_authorize_a_stale_reply() {
        let snapshot = SharedString::from(String::from("1"));
        let path = Path::new("memo.ts");
        let mut state = IdeState {
            screen: AppScreen::Workspace,
            active_file_index: Some(0),
            ..Default::default()
        };
        state.files.push(FileEntry {
            full_path: path.to_owned(),
            path: "memo.ts".into(),
            display_name: "memo.ts".into(),
            content: Some(snapshot.clone()),
            language: LanguageId::TypeScript,
            dirty: false,
            pinned: false,
        });
        assert!(same_revision(&state, path, &snapshot));
        state.files[0].content = Some(SharedString::from(String::from("1")));
        assert!(!same_revision(&state, path, &snapshot));
    }

    #[test]
    fn stale_resource_tokens_reject_the_whole_edit_before_writes() {
        let edits = [TextEdit {
            range: range(0, 2, 7),
            new_text: "label".into(),
        }];
        assert!(names_unchanged("🌐title", &edits, "title"));
        assert!(!names_unchanged("🌐other", &edits, "title"));
        assert!(!names_unchanged("", &edits, "title"));
    }

    #[test]
    fn rename_and_references_select_the_whole_resource_key_only() {
        for text in [
            "🌐 $r('app.string.page-title')",
            "$r('[reader].string.page-title', user)",
            r#"{ "name": "page-title" }"#,
            r#"{ "label": "$string:page-title" }"#,
        ] {
            let start = text[..text.find("page-title").unwrap()]
                .encode_utf16()
                .count() as u32;
            for n in 0..=10 {
                let (head, tail) = symbol_parts_at(text, 0, start + n).unwrap();
                assert_eq!(head.len() as u32, n);
                assert_eq!(format!("{head}{tail}"), "page-title");
            }
        }
        assert_eq!(symbol_word_at("a-b", 0, 2).as_deref(), Some("b"));
        assert_eq!(symbol_word_at("obj.a-b", 0, 4).as_deref(), Some("a"));
    }

    #[test]
    fn symbol_word_at_extracts_identifier_around_column() {
        assert_eq!(symbol_word_at("🌍test", 0, 2).as_deref(), Some("test"));
        assert_eq!(symbol_word_at("🌍test", 0, 1), None);
        assert_eq!(char_before_cursor("🌍test(x)", 0, 7), Some('('));
        assert_eq!(
            symbol_word_at("  greet('hi');", 0, 3).as_deref(),
            Some("greet")
        );
        assert_eq!(symbol_word_at("  greet('hi');", 0, 99).as_deref(), None);
    }

    #[test]
    fn workspace_symbol_location_distinguishes_same_file_across_modules_and_dirs() {
        let root = PathBuf::from("/workspace/demo");
        let modules = vec![
            open_deveco_core::ModuleInfo {
                name: "moduleA".into(),
                kind: open_deveco_core::ModuleKind::Entry,
                root: root.join("moduleA"),
                targets: Vec::new(),
                abilities: Vec::new(),
                device_types: Vec::new(),
            },
            open_deveco_core::ModuleInfo {
                name: "checkout".into(),
                kind: open_deveco_core::ModuleKind::Feature,
                root: PathBuf::from("packages").join("pay"),
                targets: Vec::new(),
                abilities: Vec::new(),
                device_types: Vec::new(),
            },
        ];
        let sym = |file: PathBuf, line: u32| WorkspaceSymbol {
            name: "HomePage".into(),
            kind: CompletionKind::Struct,
            container: None,
            file,
            range: range(line, 0, 8),
        };

        let loc_a = workspace_symbol_location(
            &sym(
                root.join("moduleA")
                    .join("src")
                    .join("main")
                    .join("ets")
                    .join("pages")
                    .join("Index.ets"),
                9,
            ),
            &root,
            &modules,
        );
        assert_eq!(loc_a.prefix, "moduleA/src/main/ets/pages/");
        assert_eq!(loc_a.file_line, "Index.ets:10");
        assert_eq!(
            loc_a.full,
            format!(
                "{}:10",
                normalize_slashes(
                    &root
                        .join("moduleA")
                        .join("src")
                        .join("main")
                        .join("ets")
                        .join("pages")
                        .join("Index.ets")
                )
            )
        );

        let loc_b = workspace_symbol_location(
            &sym(
                root.join("packages")
                    .join("pay")
                    .join("src")
                    .join("main")
                    .join("ets")
                    .join("pages")
                    .join("Index.ets"),
                9,
            ),
            &root,
            &modules,
        );
        assert_eq!(loc_b.prefix, "checkout/src/main/ets/pages/");
        assert_eq!(loc_b.file_line, "Index.ets:10");
        assert_ne!(loc_a.prefix, loc_b.prefix);

        let unmapped = workspace_symbol_location(
            &sym(root.join("moduleC").join("Index.ets"), 4),
            &root,
            &modules,
        );
        assert_eq!(unmapped.prefix, "moduleC/");
        assert_eq!(unmapped.file_line, "Index.ets:5");

        let root_file =
            workspace_symbol_location(&sym(root.join("hvigorfile.ts"), 0), &root, &modules);
        assert_eq!(root_file.prefix, "");
        assert_eq!(root_file.file_line, "hvigorfile.ts:1");

        let external = workspace_symbol_location(
            &sym(PathBuf::from("/sdk/api14/Index.ets"), 2),
            &root,
            &modules,
        );
        assert_eq!(external.prefix, "/sdk/api14/");
        assert_eq!(external.file_line, "Index.ets:3");
        assert_eq!(
            normalize_symbol_error("  server \n crashed \t twice  "),
            "server crashed twice"
        );
        assert_eq!(normalize_symbol_error("   \n\t "), "");
    }
}

#[cfg(test)]
mod spelling_tests {
    use super::*;
    use std::sync::Arc;

    struct Checks;
    impl LspService for Checks {
        fn name(&self) -> &'static str {
            "spell-fixture"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn lint_document(&self, path: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(vec![Diagnostic {
                file: path.to_owned(),
                line: 1,
                column: 1,
                severity: DiagnosticSeverity::Warning,
                code: None,
                message: "syntax".into(),
                range: None,
            }])
        }
        fn spell_check_document(
            &self,
            path: &Path,
            text: &str,
            words: &[String],
        ) -> CoreResult<Vec<Diagnostic>> {
            if words.iter().any(|w| w == text) {
                return Ok(Vec::new());
            }
            let mut spelling = self.lint_document(path, text)?;
            spelling[0].message = "spelling".into();
            Ok(spelling)
        }
    }

    #[component]
    fn SpellFixture() -> impl IntoElement {
        crate::plugins::initialize();
        let services = AppServices {
            lsp: Arc::new(Checks),
            ..crate::services::test_services()
        };
        let messages = || {
            inspect(
                &services,
                state().with_untracked(dictionary),
                Path::new("sample.md"),
                "ArkUI",
                &Ticket::default(),
            )
            .unwrap()
            .into_iter()
            .map(|d| d.message)
            .collect::<Vec<_>>()
        };
        state().update(|s| {
            s.project.root = "/one".into();
            s.screen = AppScreen::Workspace;
            s.preferences.spell_enabled = false;
        });
        assert_eq!(messages(), ["syntax"]);
        state().update(|s| s.preferences.spell_enabled = true);
        let first = state().with_untracked(dictionary).unwrap();
        first.words.set(vec!["ArkUI".into()]).unwrap();
        assert_eq!(messages(), ["syntax"]);
        state().update(|s| s.project.root = "/two".into());
        assert_eq!(messages(), ["syntax", "spelling"]);
        refresh_inspections();
        let fresh = state().with_untracked(dictionary).unwrap();
        assert_eq!(fresh.root, Path::new("/two"));
        fresh.words.set(vec!["ArkUI".into()]).unwrap();
        assert_eq!(messages(), ["syntax"]);
        text("Spell checks complete")
    }

    #[test]
    fn spell_checks_follow_preference_project_and_dictionary_without_removing_lints()
    -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<SpellFixture>(),
        ))
        .expect("spell checks");
        ui.wait_for("Spell checks complete")
    }
}
