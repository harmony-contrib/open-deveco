//! NSH accepts a completion before telling its host. For candidates that need
//! an import, accept an empty insertion at the caret and submit one atomic
//! edit after resolution. Ordinary items keep native snippets and multicaret.
use super::*;
use crate::editor::templates;
use nsh_base::editor::{EditorCompletionAcceptEvent, EditorEdit};
use open_deveco_core::{CompletionItem, TextEdit};
use std::{collections::HashMap, path::PathBuf, rc::Rc};

struct Candidate {
    snapshot: SharedString,
    path: PathBuf,
    range: TextRange,
    item: CompletionItem,
}

#[derive(Default)]
pub(super) struct Menu {
    entries: HashMap<String, Candidate>,
    waiting: Option<(u32, TextPosition, PathBuf)>,
    queued: bool,
}

fn point(p: EditorPosition) -> TextPosition {
    TextPosition {
        line: p.line,
        column: p.column,
    }
}
fn position(p: TextPosition) -> EditorPosition {
    EditorPosition::new(p.line, p.column)
}
fn span(r: TextRange) -> EditorRange {
    EditorRange::new(position(r.start), position(r.end))
}

pub(super) fn request(menu: Stored<Menu>, target: EditorTarget, req: &EditorCompletionRequest) {
    let split = target.split();
    let Some(path) = store::pane_path(split) else {
        return;
    };
    let Some((_, api)) = target.api() else { return };
    let start = point(api.offset_to_position(req.query_start));
    menu.with(|m| m.waiting = Some((req.id, start, path)));
    refresh(menu, target);
}

// NSH refines a pending request in place while more letters arrive. Query
// the latest revision once per frame. Keep the original session id so Esc
// or moving out of the word still dismisses a late response.
pub(super) fn refresh(menu: Stored<Menu>, target: EditorTarget) {
    if !menu.with(|m| {
        if m.waiting.is_none() || m.queued {
            return false;
        }
        m.queued = true;
        true
    }) {
        return;
    }
    crate::projects::after_render(move || {
        let Some((id, start, path)) = menu
            .try_with(|m| {
                m.queued = false;
                m.waiting.clone()
            })
            .flatten()
        else {
            return;
        };
        let split = target.split();
        let Some((_, api)) = target.api() else { return };
        let Some(caret) = api.selections().last().map(|s| s.head) else {
            return;
        };
        if store::pane_path(split).as_ref() != Some(&path)
            || target != EditorTarget::active()
            || start.line != caret.line
            || start.column > caret.column
        {
            menu.with(|m| m.waiting = None);
            return;
        }
        let range = TextRange {
            start,
            end: point(caret),
        };
        let snapshot = store::pane_content(split);
        store::request_completions_labeled_async(caret.line, caret.column, move |items| {
            let Some((_, api)) = target.api() else { return };
            if store::pane_path(split).as_ref() != Some(&path) || EditorTarget::active() != target {
                return;
            }
            let single_caret = api.selections().len() == 1;
            let mut pending = HashMap::new();
            let mut entries = Vec::with_capacity(items.len());
            for (i, (item, code_label)) in items.into_iter().enumerate() {
                let mut entry = EditorCompletionItem::new(item.label.clone());
                entry.kind = Some(to_editor_completion_kind(item.kind));
                entry.detail = item.detail.clone().map(Into::into);
                entry.documentation = item.documentation.clone().map(Into::into);
                entry.filter_text = code_label
                    .as_ref()
                    .and_then(|l| l.filter_text())
                    .or_else(|| item.filter_text.clone())
                    .map(Into::into);
                if item.resolve_id.is_some()
                    || !item.additional_text_edits.is_empty()
                    || (single_caret && item.kind == CompletionKind::Snippet)
                {
                    // sortText is not rendered. Preserve the server ordering and
                    // distinguish identical names imported from different modules.
                    let order = item.sort_text.as_ref().unwrap_or(&item.label);
                    let key = format!("{order}\0{id}:{i:08}");
                    entry.sort_text = Some(key.clone().into());
                    entry.insert_text = Some("".into());
                    entry.range = Some(EditorRange::new(caret, caret));
                    pending.insert(
                        key,
                        Candidate {
                            snapshot: snapshot.clone(),
                            path: path.clone(),
                            range,
                            item,
                        },
                    );
                } else {
                    entry.range = item.range.map(span);
                    entry.insert_text = item.insert_text.map(|text| {
                        let normalized = text.replace("\r\n", "\n");
                        if item.kind == CompletionKind::Snippet && normalized.contains('\n') {
                            let indent = templates::line_indent(
                                snapshot.as_ref(),
                                item.range.map_or(range.start.line, |r| r.start.line),
                            );
                            if !indent.is_empty() {
                                return normalized.replace('\n', &format!("\n{indent}")).into();
                            }
                        }
                        normalized.into()
                    });
                    entry.sort_text = item.sort_text.map(Into::into);
                }
                entries.push(entry);
            }
            let incomplete = !pending.is_empty();
            if menu.try_with(|m| {
                if m.waiting.as_ref().is_none_or(|w| w.0 != id) || m.queued {
                    return false;
                }
                m.waiting = None;
                m.entries = pending;
                true
            }) == Some(true)
            {
                api.present_completions(id, entries, Some(incomplete));
            }
        });
    });
}

pub(super) fn accept(
    menu: Stored<Menu>,
    target: EditorTarget,
    event: &EditorCompletionAcceptEvent,
) {
    let Some(key) = event.item.sort_text.as_deref() else {
        return;
    };
    let Some(Candidate {
        snapshot,
        path,
        range,
        item,
    }) = menu.with(|m| m.entries.remove(key))
    else {
        return;
    };
    let Some((revision, api)) = target.api() else {
        return;
    };
    let caret = EditorSelection::caret(position(range.end));
    let current_path = path.clone();
    let current = move |api: &EditorApi| {
        target == EditorTarget::active()
            && target.visible()
            && !target.locked()
            && store::pane_path(target.split()).as_ref() == Some(&current_path)
            && store::pane_content(target.split()) == snapshot
            && api.selections() == [caret]
    };
    let text = store::format::display(store::pane_content(target.split()));
    if !current(&api) || api.value() != text.as_str() {
        return;
    }
    store::resolve_candidate(item, move |resolved| {
        let Some((now, editor)) = target.api() else {
            return;
        };
        if now != revision
            || !Rc::ptr_eq(&api, &editor)
            || !current(&editor)
            || editor.value() != text.as_str()
        {
            return;
        }
        let Some(plan) = transaction(&text, range, resolved) else {
            log::warn!("Ignored invalid completion edit ranges");
            return;
        };
        editor.edit(plan.edits);
        if let Some(snippet_session) = plan.snippet {
            templates::activate_snippet_session(
                target,
                &path,
                snippet_session.primary_utf16,
                snippet_session.expanded,
                &snippet_session.choices,
            );
        } else {
            editor.set_selections(vec![EditorSelection::caret(
                editor.offset_to_position(plan.caret_utf16),
            )]);
        }
    });
}

struct CompletionSnippetPlan {
    primary_utf16: usize,
    expanded: open_deveco_core::ExpandedTemplate,
    choices: Vec<(u32, Vec<String>)>,
}

struct CompletionTransaction {
    edits: Vec<EditorEdit>,
    caret_utf16: u32,
    snippet: Option<CompletionSnippetPlan>,
}

// Compute offsets in the pre-edit snapshot. Sorting zero-width insertions
// before replacements also handles the first word of an empty file.
fn transaction(
    text: &str,
    query: TextRange,
    item: CompletionItem,
) -> Option<CompletionTransaction> {
    let main = item.range.unwrap_or(query);
    let at = |p: TextPosition| (p.line, p.column);
    if at(main.start) > at(query.end)
        || at(main.end) < at(query.end)
        || main.start.line != main.end.line
    {
        return None;
    }
    let mut changes = item
        .additional_text_edits
        .into_iter()
        .map(|edit| (edit, false))
        .collect::<Vec<_>>();
    let mut replacement = item.insert_text.unwrap_or(item.label);
    replacement = replacement.replace("\r\n", "\n");
    let indent = templates::line_indent(text, main.start.line);
    let (replacement, parsed_snippet) = if item.kind == CompletionKind::Snippet {
        let mut parsed = templates::parse_snippet(&replacement);
        if !indent.is_empty() && parsed.expanded.text.contains('\n') {
            parsed.expanded = templates::indent_expanded(parsed.expanded, &indent);
            let first = parsed
                .expanded
                .tabstops
                .iter()
                .filter(|s| s.index != 0)
                .min_by_key(|s| (s.index, s.start))
                .map(|s| s.start)
                .unwrap_or(parsed.expanded.end);
            parsed.first_stop = Some(first);
        }
        let body = parsed.expanded.text.clone();
        (body, Some(parsed))
    } else {
        (replacement, None)
    };
    changes.push((
        TextEdit {
            range: main,
            new_text: replacement,
        },
        true,
    ));
    changes.sort_by_key(|(edit, _)| (at(edit.range.start), at(edit.range.end)));
    let bytes = TextRange::byte_ranges(text, changes.iter().map(|(e, _)| e.range)).ok()?;
    let mut edits = Vec::<EditorEdit>::new();
    let mut offset = 0usize;
    let mut last = 0usize;
    let mut caret = None;
    let mut primary_utf16 = None;
    for ((edit, primary), original) in changes.into_iter().zip(bytes) {
        let added = edit.new_text.replace("\r\n", "\n");
        offset += text[last..original.start].encode_utf16().count();
        let len = added.encode_utf16().count();
        if primary {
            primary_utf16 = Some(offset);
            let stop = parsed_snippet.as_ref().and_then(|s| s.first_stop);
            caret = Some(offset + stop.unwrap_or(len));
        }
        offset += len;
        last = original.end;
        let range = span(edit.range);
        if let Some(prev) = edits.last_mut().filter(|e| e.range.start == range.start) {
            prev.text = format!("{}{added}", prev.text).into();
            prev.range.end = range.end;
        } else {
            edits.push(EditorEdit::new(range, added));
        }
    }
    let snippet_plan = parsed_snippet.and_then(|parsed| {
        let primary_utf16 = primary_utf16?;
        (!parsed.expanded.tabstops.is_empty()).then_some(CompletionSnippetPlan {
            primary_utf16,
            expanded: parsed.expanded,
            choices: parsed.choices,
        })
    });
    Some(CompletionTransaction {
        edits,
        caret_utf16: u32::try_from(caret?).ok()?,
        snippet: snippet_plan,
    })
}

#[cfg(test)]
fn snippet(input: &str) -> (String, Option<usize>) {
    let parsed = templates::parse_snippet(input);
    let stop =
        (!parsed.expanded.tabstops.is_empty() || input.contains("$0") || input.contains("${0"))
            .then_some(parsed.first_stop)
            .flatten();
    (parsed.expanded.text, stop)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn range(start: u32, end: u32) -> TextRange {
        TextRange {
            start: TextPosition {
                line: 0,
                column: start,
            },
            end: TextPosition {
                line: 0,
                column: end,
            },
        }
    }
    fn proposal(extra: TextRange) -> CompletionItem {
        CompletionItem {
            label: "Tree".into(),
            kind: CompletionKind::Class,
            detail: None,
            documentation: None,
            insert_text: None,
            range: None,
            filter_text: None,
            sort_text: None,
            resolve_id: None,
            additional_text_edits: vec![TextEdit {
                range: extra,
                new_text: "import 🌱\r\n".into(),
            }],
        }
    }
    #[test]
    fn first_word_and_import_share_a_start() {
        let plan = transaction("Tre", range(0, 3), proposal(range(0, 0))).unwrap();
        assert_eq!(plan.edits.len(), 1);
        assert_eq!(plan.edits[0].text.as_str(), "import 🌱\nTree");
        assert_eq!(plan.caret_utf16, 14);
    }
    #[test]
    fn unicode_ranges_reject_surrogate_splits_and_overlaps_before_editing() {
        let text = "🐦 Tre";
        let word = range(3, 6);
        assert!(transaction(text, word, proposal(range(1, 1))).is_none());
        assert!(transaction(text, word, proposal(range(2, 4))).is_none());
        let plan = transaction(text, word, proposal(range(0, 0))).unwrap();
        assert_eq!(plan.edits.len(), 2);
        assert_eq!(plan.caret_utf16, 17);
        assert_eq!(snippet("run(${1:args})$0"), ("run(args)".into(), Some(4)));
        assert_eq!(
            snippet("log.${1|info,warn,error|}($2)$0"),
            ("log.info()".into(), Some(4))
        );
    }
}

#[cfg(test)]
mod integration {
    use super::*;
    use crate::services::{app_services, set_app_services};
    use open_deveco_core::{AppServices, CoreResult, Diagnostic, LanguageId, LspService};
    use std::{path::Path, sync::Arc};

    struct Backend;
    impl LspService for Backend {
        fn name(&self) -> &'static str {
            "completion fixture"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(vec![])
        }
        fn complete(
            &self,
            _: &Path,
            text: &str,
            _: TextPosition,
        ) -> CoreResult<Vec<CompletionItem>> {
            if text != "Tre" {
                return Ok(vec![]);
            }
            Ok(vec![CompletionItem {
                label: "TreeNode".into(),
                kind: CompletionKind::Class,
                detail: Some("shared/TreeNode".into()),
                documentation: None,
                insert_text: None,
                range: None,
                filter_text: None,
                sort_text: None,
                resolve_id: Some(7),
                additional_text_edits: vec![],
            }])
        }
        fn resolve_completion(
            &self,
            _: &Path,
            text: &str,
            item: &CompletionItem,
        ) -> CoreResult<CompletionItem> {
            assert_eq!(text, "Tre");
            assert_eq!(item.resolve_id, Some(7));
            let mut item = item.clone();
            item.additional_text_edits.push(TextEdit {
                range: TextRange::default(),
                new_text: "import { TreeNode } from './shared'\n".into(),
            });
            Ok(item)
        }
    }
    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone())
        }
    }
    #[component]
    fn CompletionEditor() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::highlighter::register_ide_languages();
        crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("");
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(crate::editor::editor_pane())
            .child(text(|| {
                format!("buffer=[{}]", store::pane_content(false).replace('\n', "|"))
            }))
    }
    #[test]
    fn accepting_a_deferred_import_and_undoing_it_is_one_edit() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Backend),
            ..original
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CompletionEditor>());
        config.environment.os = nsh_core::platform::Os::Linux;
        config.viewport = nsh_engine::Size::new(px(930.), px(450.));
        let mut ui = nsh_testing::Headless::start(config).expect("editor");
        ui.wait_for("buffer=[]")?;
        ui.type_text("label:代码编辑器", "Tre")?;
        ui.wait_for("buffer=[Tre]")?;
        ui.wait_for("shared/TreeNode")?;
        ui.press_key("escape")?;
        ui.press_key("ctrl+space")?;
        ui.wait_for("shared/TreeNode")?;
        ui.press_key("enter")?;
        ui.wait_for("buffer=[import { TreeNode } from './shared'|TreeNode]")?;
        ui.press_key("ctrl+z")?;
        ui.wait_for("buffer=[Tre]")?;
        Ok(())
    }

    struct LabeledBackend;
    impl LspService for LabeledBackend {
        fn name(&self) -> &'static str {
            "labeled completion fixture"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(vec![])
        }
        fn complete_labeled(
            &self,
            _: &Path,
            text: &str,
            _: TextPosition,
        ) -> CoreResult<Vec<(CompletionItem, Option<open_deveco_core::CodeLabel>)>> {
            if !text.ends_with("gr") {
                return Ok(vec![]);
            }
            let code_label = open_deveco_core::CodeLabel {
                code: "fn greet(name: string)".into(),
                spans: vec![
                    open_deveco_core::CodeLabelSpan::Literal {
                        text: "fn ".into(),
                        highlight_name: Some("keyword".into()),
                    },
                    open_deveco_core::CodeLabelSpan::Literal {
                        text: "greet".into(),
                        highlight_name: Some("title".into()),
                    },
                    open_deveco_core::CodeLabelSpan::CodeRange(open_deveco_core::CodeLabelRange {
                        start: 8,
                        end: 22,
                    }),
                ],
                filter_range: open_deveco_core::CodeLabelRange { start: 3, end: 8 },
            };
            let item = CompletionItem {
                label: code_label.text(),
                kind: CompletionKind::Function,
                detail: Some("demo helper".into()),
                documentation: None,
                insert_text: Some("greet".into()),
                range: None,
                filter_text: code_label.filter_text(),
                sort_text: None,
                resolve_id: None,
                additional_text_edits: vec![],
            };
            Ok(vec![(item, Some(code_label))])
        }
    }

    #[test]
    fn code_label_completion_renders_rich_label_and_inserts_original_text() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(LabeledBackend),
            ..original
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CompletionEditor>());
        config.environment.os = nsh_core::platform::Os::Linux;
        config.viewport = nsh_engine::Size::new(px(930.), px(450.));
        let mut ui = nsh_testing::Headless::start(config).expect("editor");
        ui.wait_for("buffer=[]")?;
        ui.type_text("label:代码编辑器", "gr")?;
        ui.wait_for("fn greet(name: string)")?;
        ui.press_key("enter")?;
        ui.wait_for("buffer=[greet]")?;
        Ok(())
    }

    struct SnippetBackend;
    impl LspService for SnippetBackend {
        fn name(&self) -> &'static str {
            "snippet completion fixture"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(vec![])
        }
        fn complete(
            &self,
            _: &Path,
            text: &str,
            _: TextPosition,
        ) -> CoreResult<Vec<CompletionItem>> {
            if !text.ends_with("fn") {
                return Ok(vec![]);
            }
            Ok(vec![CompletionItem {
                label: "fn(...)".into(),
                kind: CompletionKind::Snippet,
                detail: Some("snippet".into()),
                documentation: None,
                insert_text: Some("fn ${1:name}(${2|str,num|}) { $0 }".into()),
                range: None,
                filter_text: None,
                sort_text: None,
                resolve_id: Some(19),
                additional_text_edits: vec![],
            }])
        }
        fn resolve_completion(
            &self,
            _: &Path,
            _: &str,
            item: &CompletionItem,
        ) -> CoreResult<CompletionItem> {
            Ok(item.clone())
        }
    }

    #[test]
    fn deferred_snippet_supports_editing_tab_shift_tab_choices_and_final_stop() -> Result<(), String>
    {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(SnippetBackend),
            ..original
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CompletionEditor>());
        config.environment.os = nsh_core::platform::Os::Linux;
        config.viewport = nsh_engine::Size::new(px(930.), px(450.));
        let mut ui = nsh_testing::Headless::start(config).expect("editor");
        ui.wait_for("buffer=[]")?;
        ui.type_text("label:代码编辑器", "fn")?;
        ui.wait_for("fn(...)")?;
        ui.press_key("enter")?;
        ui.wait_for("buffer=[fn name(str) {  }]")?;
        ui.type_text("label:代码编辑器", "greet")?;
        ui.wait_for("buffer=[fn greet(str) {  }]")?;
        ui.press_key("tab")?;
        ui.press_key("alt+]")?;
        ui.wait_for("buffer=[fn greet(num) {  }]")?;
        ui.press_key("shift+tab")?;
        ui.type_text("label:代码编辑器", "hi")?;
        ui.wait_for("buffer=[fn hi(num) {  }]")?;
        ui.press_key("tab")?;
        ui.press_key("tab")?;
        ui.type_text("label:代码编辑器", "ok")?;
        ui.wait_for("buffer=[fn hi(num) { ok }]")
    }

    struct DirectSnippetBackend;
    impl LspService for DirectSnippetBackend {
        fn name(&self) -> &'static str {
            "direct zed snippet fixture"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(vec![])
        }
        fn complete(
            &self,
            _: &Path,
            text: &str,
            _: TextPosition,
        ) -> CoreResult<Vec<CompletionItem>> {
            if !text.ends_with("lg") {
                return Ok(vec![]);
            }
            Ok(vec![CompletionItem {
                label: "lg".into(),
                kind: CompletionKind::Snippet,
                detail: Some("Zed snippet".into()),
                documentation: None,
                insert_text: Some("log.${1|info,warn,error|}(${2:msg})$0".into()),
                range: None,
                filter_text: None,
                sort_text: None,
                resolve_id: None,
                additional_text_edits: vec![],
            }])
        }
    }

    #[test]
    fn zed_plugin_snippet_without_resolve_id_activates_choices_and_tabstops() -> Result<(), String>
    {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(DirectSnippetBackend),
            ..original
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CompletionEditor>());
        config.environment.os = nsh_core::platform::Os::Linux;
        config.viewport = nsh_engine::Size::new(px(930.), px(450.));
        let mut ui = nsh_testing::Headless::start(config).expect("editor");
        ui.wait_for("buffer=[]")?;
        ui.type_text("label:代码编辑器", "lg")?;
        ui.wait_for("Zed snippet")?;
        ui.press_key("enter")?;
        ui.wait_for("buffer=[log.info(msg)]")?;
        ui.press_key("alt+]")?;
        ui.wait_for("buffer=[log.warn(msg)]")?;
        ui.press_key("tab")?;
        ui.type_text("label:代码编辑器", "hello")?;
        ui.wait_for("buffer=[log.warn(hello)]")?;
        ui.press_key("tab")?;
        ui.type_text("label:代码编辑器", ";")?;
        ui.wait_for("buffer=[log.warn(hello);]")
    }
}
