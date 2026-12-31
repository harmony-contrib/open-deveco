//! Extension handlers (`editor.typedHandler`, `editor.enterHandler`) and
//! completion ranking (`completion.weigher`) on top of `LspManager`.
use std::path::Path;

use open_deveco_core::plugin::point::ExtensionPoint;
use open_deveco_core::plugin::point::code_insight::{
    CompletionWeighCandidate, CompletionWeighInput, CompletionWeigher, EnterHandlerInput,
    EnterHandlerProvider, RuleTextEdit, TypedHandlerInput, TypedHandlerProvider,
};
use open_deveco_core::{
    CodeLabel, CompletionItem, CompletionKind, CoreError, CoreResult, LanguageId, TextEdit,
    TextPosition, TextRange,
};

use crate::LspManager;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedHandlerOutcome {
    pub handled: bool,
    pub text: String,
    pub cursor: TextPosition,
    pub trigger_completion: bool,
    pub trigger_parameter_info: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnterHandlerOutcome {
    pub handled: bool,
    pub text: String,
    pub cursor: TextPosition,
}

fn resolved_language_tag(
    path: &Path,
    catalog: &open_deveco_core::plugin::Catalog,
) -> (String, String) {
    if let Some(lang) = catalog.language_for_path(path) {
        return (format!("plugin:{}", lang.id), lang.id.clone());
    }
    let kind = LanguageId::from_path(path, catalog);
    let base = match kind {
        LanguageId::ArkTs => "arkts",
        LanguageId::TypeScript => "typescript",
        LanguageId::Cpp => "cpp",
        LanguageId::Rust => "rust",
        LanguageId::Cangjie => "cangjie",
        LanguageId::Json5 => "json5",
        LanguageId::Css => "css",
        LanguageId::Hml => "hml",
        LanguageId::Idl => "idl",
        LanguageId::Taihe => "taihe",
        LanguageId::CMake => "cmake",
        LanguageId::PlainText => "plaintext",
        LanguageId::Plugin => "plugin",
    };
    (base.to_owned(), base.to_owned())
}

fn matches_lang(configured: &[String], prefixed: &str, short: &str) -> bool {
    configured.is_empty()
        || configured.iter().any(|item| {
            item == "*" || item.eq_ignore_ascii_case(prefixed) || item.eq_ignore_ascii_case(short)
        })
}

fn convert_edits(edits: Vec<RuleTextEdit>) -> Vec<TextEdit> {
    edits
        .into_iter()
        .map(|edit| TextEdit {
            range: TextRange {
                start: TextPosition {
                    line: edit.range.start_line,
                    column: edit.range.start_col,
                },
                end: TextPosition {
                    line: edit.range.end_line,
                    column: edit.range.end_col,
                },
            },
            new_text: edit.new_text,
        })
        .collect()
}

fn kind_tag(kind: CompletionKind) -> &'static str {
    match kind {
        CompletionKind::Keyword => "keyword",
        CompletionKind::Function => "function",
        CompletionKind::Method => "method",
        CompletionKind::Class => "class",
        CompletionKind::Struct => "struct",
        CompletionKind::Interface => "interface",
        CompletionKind::Property => "property",
        CompletionKind::Variable => "variable",
        CompletionKind::Snippet => "snippet",
        CompletionKind::Text => "text",
    }
}

fn prefix_at(content: &str, pos: TextPosition) -> String {
    let offset = crate::text::offset_at(content, pos);
    let mut start = offset;
    while start > 0 {
        let Some(ch) = content[..start].chars().next_back() else {
            break;
        };
        if ch.is_alphanumeric() || ch == '_' || ch == '$' {
            start -= ch.len_utf8();
        } else {
            break;
        }
    }
    content[start..offset].to_owned()
}

impl LspManager {
    /// Dispatch registered `editor.typedHandler` extensions after/during typing a character.
    pub fn handle_typed_char(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        ch: char,
    ) -> CoreResult<TypedHandlerOutcome> {
        let mut current_text = content.to_owned();
        let mut current_cursor = pos;
        let mut handled = false;
        let mut trigger_completion = false;
        let mut trigger_parameter_info = false;
        let Some(service) = self.plugins.service.as_ref() else {
            return Ok(TypedHandlerOutcome {
                handled,
                text: current_text,
                cursor: current_cursor,
                trigger_completion,
                trigger_parameter_info,
            });
        };
        let catalog = service.catalog();
        let (prefixed, short) = resolved_language_tag(path, &catalog);
        let binding = TypedHandlerProvider::bind(service.as_ref());
        let ch_str = ch.to_string();
        let mut providers: Vec<_> = binding
            .providers()
            .iter()
            .filter_map(|p| {
                let cfg = p.config.as_ref().ok()?;
                if !p.executable || !matches_lang(&cfg.languages, &prefixed, &short) {
                    return None;
                }
                if !cfg.trigger_chars.is_empty() && !cfg.trigger_chars.iter().any(|t| t == &ch_str)
                {
                    return None;
                }
                Some((cfg.priority, &p.id))
            })
            .collect();
        providers.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));

        let path_hint = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        for (_, id) in providers {
            let input = TypedHandlerInput {
                language: prefixed.clone(),
                path: path_hint.clone(),
                ch: ch_str.clone(),
                text: current_text.clone(),
                line: current_cursor.line,
                character: current_cursor.column,
            };
            let output = binding
                .invoke_with_text(id, current_text.clone(), &input)
                .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
            if output.handled || !output.edits.is_empty() {
                handled = true;
                if !output.edits.is_empty() {
                    current_text =
                        TextEdit::apply_all(&current_text, &convert_edits(output.edits))?;
                }
                if let Some((line, column)) = output.cursor {
                    current_cursor = TextPosition { line, column };
                }
                trigger_completion |= output.trigger_completion;
                trigger_parameter_info |= output.trigger_parameter_info;
                if output.stop_propagation {
                    break;
                }
            }
        }
        Ok(TypedHandlerOutcome {
            handled,
            text: current_text,
            cursor: current_cursor,
            trigger_completion,
            trigger_parameter_info,
        })
    }

    /// Dispatch registered `editor.enterHandler` extensions on Enter key press.
    pub fn handle_enter(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        indent_unit: &str,
    ) -> CoreResult<EnterHandlerOutcome> {
        let mut current_text = content.to_owned();
        let mut current_cursor = pos;
        let mut handled = false;
        let Some(service) = self.plugins.service.as_ref() else {
            return Ok(EnterHandlerOutcome {
                handled,
                text: current_text,
                cursor: current_cursor,
            });
        };
        let catalog = service.catalog();
        let (prefixed, short) = resolved_language_tag(path, &catalog);
        let binding = EnterHandlerProvider::bind(service.as_ref());
        let mut providers: Vec<_> = binding
            .providers()
            .iter()
            .filter_map(|p| {
                let cfg = p.config.as_ref().ok()?;
                (p.executable && matches_lang(&cfg.languages, &prefixed, &short))
                    .then_some((cfg.priority, &p.id))
            })
            .collect();
        providers.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));

        let path_hint = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        for (_, id) in providers {
            let input = EnterHandlerInput {
                language: prefixed.clone(),
                path: path_hint.clone(),
                text: current_text.clone(),
                line: current_cursor.line,
                character: current_cursor.column,
                indent_unit: indent_unit.to_owned(),
            };
            let output = binding
                .invoke_with_text(id, current_text.clone(), &input)
                .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
            if output.handled || !output.edits.is_empty() {
                handled = true;
                if !output.edits.is_empty() {
                    current_text =
                        TextEdit::apply_all(&current_text, &convert_edits(output.edits))?;
                }
                if let Some((line, column)) = output.cursor {
                    current_cursor = TextPosition { line, column };
                }
                if output.stop_propagation {
                    break;
                }
            }
        }
        Ok(EnterHandlerOutcome {
            handled,
            text: current_text,
            cursor: current_cursor,
        })
    }

    pub(crate) fn apply_completion_weighers(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        items: &mut Vec<(CompletionItem, Option<CodeLabel>)>,
    ) {
        if items.is_empty() {
            return;
        }
        let Some(service) = self.plugins.service.as_ref() else {
            return;
        };
        let catalog = service.catalog();
        let (prefixed, short) = resolved_language_tag(path, &catalog);
        let binding = CompletionWeigher::bind(service.as_ref());
        let mut providers: Vec<_> = binding
            .providers()
            .iter()
            .filter_map(|p| {
                let cfg = p.config.as_ref().ok()?;
                (p.executable && matches_lang(&cfg.languages, &prefixed, &short))
                    .then_some((cfg.priority, &p.id))
            })
            .collect();
        if providers.is_empty() {
            return;
        }
        providers.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));

        let candidates: Vec<_> = items
            .iter()
            .enumerate()
            .take(512)
            .map(|(index, (item, _))| CompletionWeighCandidate {
                index,
                label: item.label.clone(),
                kind: kind_tag(item.kind).into(),
                detail: item.detail.clone(),
                sort_text: item.sort_text.clone(),
                filter_text: item.filter_text.clone(),
            })
            .collect();
        let uri = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        let input = CompletionWeighInput {
            uri,
            language: prefixed,
            prefix: prefix_at(content, pos),
            line: pos.line,
            character: pos.column,
            candidates,
        };

        let mut scores = vec![0i64; items.len()];
        for (_, id) in providers {
            match binding.invoke_with_text(id, content.to_owned(), &input) {
                Ok(output) => {
                    for adj in output.weights {
                        if let Some(slot) = scores.get_mut(adj.index) {
                            *slot = slot.saturating_add(i64::from(adj.weight));
                        }
                        if let Some(sort_text) = adj.sort_text
                            && let Some((item, _)) = items.get_mut(adj.index)
                        {
                            item.sort_text = Some(sort_text);
                        }
                    }
                }
                Err(err) => {
                    log::debug!("Completion weigher {id} failed: {err}");
                }
            }
        }
        let mut indexed: Vec<(usize, i64, (CompletionItem, Option<CodeLabel>))> = items
            .drain(..)
            .enumerate()
            .map(|(idx, pair)| (idx, scores[idx], pair))
            .collect();
        indexed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        items.extend(indexed.into_iter().map(|(_, _, pair)| pair));
    }

    pub(crate) fn plugin_live_templates(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<open_deveco_core::LiveTemplateItem>> {
        use open_deveco_core::TemplateContext;
        use open_deveco_core::plugin::host::SyntaxNodeAtOptions;
        use open_deveco_core::plugin::point::ExtensionPoint;
        use open_deveco_core::plugin::point::code_insight::{
            LiveTemplateEvalInput, LiveTemplateProvider,
        };

        let Some(service) = self.plugins.service.as_ref() else {
            return Ok(Vec::new());
        };
        let catalog = service.catalog();
        let (prefixed, short) = resolved_language_tag(path, &catalog);
        let detected = crate::templates::detect_contexts(path, content, pos);
        let binding = LiveTemplateProvider::bind(service.as_ref());
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let offset = crate::text::offset_at(content, pos);
        let mut cached_psi_kind: Option<Option<String>> = None;

        let mut items = Vec::new();
        for provider in binding.providers() {
            let Ok(cfg) = &provider.config else {
                continue;
            };
            for spec in &cfg.templates {
                if spec.abbreviation.is_empty() || spec.body.is_empty() {
                    continue;
                }
                if !spec.file_patterns.is_empty() {
                    let pattern_matched = spec.file_patterns.iter().any(|pat| {
                        globset::Glob::new(pat).is_ok_and(|g| {
                            let matcher = g.compile_matcher();
                            matcher.is_match(path) || matcher.is_match(file_name)
                        })
                    });
                    if !pattern_matched {
                        continue;
                    }
                }
                let scope_matched = spec.scopes.is_empty()
                    || spec.scopes.iter().any(|scope| {
                        scope == "*"
                            || scope.eq_ignore_ascii_case("global")
                            || scope.eq_ignore_ascii_case(&prefixed)
                            || scope.eq_ignore_ascii_case(&short)
                            || detected.iter().any(|ctx| match ctx {
                                TemplateContext::ArkUiPage => {
                                    scope.eq_ignore_ascii_case("arkui_page")
                                        || scope.eq_ignore_ascii_case("arkui")
                                }
                                TemplateContext::ArkUiComponent => {
                                    scope.eq_ignore_ascii_case("arkui_component")
                                        || scope.eq_ignore_ascii_case("arkui")
                                        || scope.eq_ignore_ascii_case("component")
                                }
                                TemplateContext::ArkTsClass => {
                                    scope.eq_ignore_ascii_case("arkts_class")
                                        || scope.eq_ignore_ascii_case("class")
                                        || scope.eq_ignore_ascii_case("classBody")
                                }
                                TemplateContext::ArkTsInterface => {
                                    scope.eq_ignore_ascii_case("arkts_interface")
                                        || scope.eq_ignore_ascii_case("interface")
                                }
                                TemplateContext::ArkTsFunction => {
                                    scope.eq_ignore_ascii_case("arkts_function")
                                        || scope.eq_ignore_ascii_case("function")
                                        || scope.eq_ignore_ascii_case("declaration")
                                }
                                TemplateContext::ArkTsStatement => {
                                    scope.eq_ignore_ascii_case("arkts_statement")
                                        || scope.eq_ignore_ascii_case("statement")
                                }
                                TemplateContext::ArkTsExpression => {
                                    scope.eq_ignore_ascii_case("arkts_expression")
                                        || scope.eq_ignore_ascii_case("expression")
                                }
                                TemplateContext::TypeScript => {
                                    scope.eq_ignore_ascii_case("typescript")
                                }
                            })
                    });
                if !scope_matched {
                    continue;
                }
                if !spec.psi_kinds.is_empty() {
                    let kind = cached_psi_kind.get_or_insert_with(|| {
                        let syntax = self.plugins.syntax.as_ref()?;
                        syntax
                            .syntax_node_at(
                                &prefixed,
                                content,
                                &SyntaxNodeAtOptions {
                                    offset,
                                    include_unnamed: true,
                                    include_trivia: true,
                                },
                            )
                            .ok()
                            .map(|n| n.kind)
                    });
                    if !kind
                        .as_deref()
                        .is_some_and(|k| spec.psi_kinds.iter().any(|expected| expected == k))
                    {
                        continue;
                    }
                }
                let mut body = spec.body.clone();
                if spec.expand_variables && provider.executable {
                    let input = LiveTemplateEvalInput {
                        abbreviation: spec.abbreviation.clone(),
                        language: prefixed.clone(),
                        path: file_name.to_owned(),
                        text: content.to_owned(),
                        line: pos.line,
                        character: pos.column,
                        scope: spec
                            .scopes
                            .first()
                            .cloned()
                            .unwrap_or_else(|| prefixed.clone()),
                    };
                    match binding.invoke_with_text(&provider.id, content.to_owned(), &input) {
                        Ok(eval) if !eval.variables.is_empty() => {
                            for (var, val) in eval.variables {
                                body = body.replace(&format!("${var}$"), &val.value);
                                body = body.replace(&format!("${{{var}}}"), &val.value);
                            }
                        }
                        Ok(_) => {}
                        Err(err) => {
                            log::debug!("Live template dynamic eval failed: {err}");
                        }
                    }
                } else if !spec.variables.is_empty() {
                    for var in &spec.variables {
                        if !var.default_value.is_empty() {
                            body = body.replace(&format!("${}$", var.name), &var.default_value);
                            body = body.replace(&format!("${{{}}}", var.name), &var.default_value);
                        }
                    }
                }
                items.push(open_deveco_core::LiveTemplateItem {
                    abbreviation: spec.abbreviation.clone(),
                    description: spec.description.clone(),
                    body,
                    contexts: detected.clone(),
                    variables: Vec::new(),
                    reformat: false,
                });
            }
        }
        Ok(items)
    }

    pub(crate) fn plugin_postfix_expansion(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<open_deveco_core::PostfixExpansion>> {
        use open_deveco_core::plugin::point::ExtensionPoint;
        use open_deveco_core::plugin::point::code_insight::{
            PostfixEvalInput, PostfixTemplateProvider,
        };

        let Some(service) = self.plugins.service.as_ref() else {
            return Ok(None);
        };
        let Some((dot, abbreviation, receiver_start, receiver)) =
            crate::postfix::extract_target(content, pos)
        else {
            return Ok(None);
        };
        let offset = crate::text::offset_at(content, pos);
        let catalog = service.catalog();
        let (prefixed, short) = resolved_language_tag(path, &catalog);
        let binding = PostfixTemplateProvider::bind(service.as_ref());
        let mut candidates = Vec::new();
        for provider in binding.providers() {
            let Ok(cfg) = &provider.config else {
                continue;
            };
            for spec in &cfg.templates {
                if spec.key == abbreviation && matches_lang(&spec.languages, &prefixed, &short) {
                    candidates.push((spec.priority, provider.executable, &provider.id, spec));
                }
            }
        }
        candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(b.2)));
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        for (_, executable, provider_id, spec) in candidates {
            if spec.dynamic && executable {
                let input = PostfixEvalInput {
                    key: spec.key.clone(),
                    language: prefixed.clone(),
                    path: file_name.clone(),
                    text: content.to_owned(),
                    receiver: receiver.clone(),
                    receiver_start,
                    receiver_end: dot,
                    line: pos.line,
                    character: pos.column,
                };
                match binding.invoke_with_text(provider_id, content.to_owned(), &input) {
                    Ok(out) if out.applicable => {
                        let template = out.replacement.unwrap_or_else(|| spec.body.clone());
                        let raw = crate::postfix::render_postfix_body(&template, &receiver);
                        let expanded = crate::templates::expand_template(&raw, &Default::default());
                        return Ok(Some(open_deveco_core::PostfixExpansion {
                            range: crate::text::range_of(content, &(receiver_start..offset)),
                            expanded,
                        }));
                    }
                    Ok(_) => continue,
                    Err(err) => {
                        log::debug!("Plugin postfix eval failed: {err}");
                        continue;
                    }
                }
            } else if !spec.body.is_empty() {
                let raw = crate::postfix::render_postfix_body(&spec.body, &receiver);
                let expanded = crate::templates::expand_template(&raw, &Default::default());
                return Ok(Some(open_deveco_core::PostfixExpansion {
                    range: crate::text::range_of(content, &(receiver_start..offset)),
                    expanded,
                }));
            }
        }
        Ok(None)
    }
}
