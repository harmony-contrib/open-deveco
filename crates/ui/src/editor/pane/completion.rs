//! NSH accepts a completion before telling its host. For candidates that need
//! an import, accept an empty insertion at the caret and submit one atomic
//! edit after resolution. Ordinary items keep native snippets and multicaret.
use super::*;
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
                if item.resolve_id.is_some() || !item.additional_text_edits.is_empty() {
                    // sortText is not rendered. Preserve the server ordering and
                    // distinguish identical names imported from different modules.
                    let order = item.sort_text.as_ref().unwrap_or(&item.label);
                    let key = format!("{order}\0{id}:{i:08}");
                    entry.sort_text = Some(key.clone().into());
                    entry.insert_text = Some("".into());
                    entry.range = Some(EditorRange::new(caret, caret));
                    if item.kind == CompletionKind::Snippet {
                        entry.kind = Some(EditorCompletionKind::Function)
                    }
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
                    entry.insert_text = item.insert_text.map(Into::into);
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
    let current = move |api: &EditorApi| {
        target == EditorTarget::active()
            && target.visible()
            && !target.locked()
            && store::pane_path(target.split()).as_ref() == Some(&path)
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
        let Some((edits, offset)) = transaction(&text, range, resolved) else {
            log::warn!("Ignored invalid completion edit ranges");
            return;
        };
        editor.edit(edits);
        editor.set_selections(vec![EditorSelection::caret(
            editor.offset_to_position(offset),
        )]);
    });
}

// Compute offsets in the pre-edit snapshot. Sorting zero-width insertions
// before replacements also handles the first word of an empty file.
fn transaction(
    text: &str,
    query: TextRange,
    item: CompletionItem,
) -> Option<(Vec<EditorEdit>, u32)> {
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
    let (replacement, stop) = if item.kind == CompletionKind::Snippet {
        snippet(&replacement)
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
    let mut offset = 0;
    let mut last = 0;
    let mut caret = None;
    for ((edit, primary), original) in changes.into_iter().zip(bytes) {
        let added = edit.new_text.replace("\r\n", "\n");
        offset += text[last..original.start].encode_utf16().count();
        let len = added.encode_utf16().count();
        if primary {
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
    Some((edits, u32::try_from(caret?).ok()?))
}

// Native snippets are kept intact for ordinary proposals. On the atomic
// import path expand numbered defaults and place the caret at the first stop.
fn snippet(input: &str) -> (String, Option<usize>) {
    let mut text = String::new();
    let mut stop = None;
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek().is_some_and(|c| matches!(c, '$' | '\\' | '}')) {
            text.push(chars.next().unwrap());
            continue;
        }
        if ch != '$' {
            text.push(ch);
            continue;
        }
        let mut next = chars.clone();
        let bracket = next.next_if_eq(&'{').is_some();
        let mut digits = String::new();
        while let Some(d) = next.next_if(char::is_ascii_digit) {
            digits.push(d)
        }
        let Ok(n) = digits.parse::<u32>() else {
            text.push(ch);
            continue;
        };
        let mut value = String::new();
        if bracket {
            if next.next_if_eq(&':').is_some() {
                while let Some(c) = next.next_if(|c| *c != '}') {
                    value.push(c)
                }
            }
            if next.next_if_eq(&'}').is_none() {
                text.push(ch);
                continue;
            }
        }
        let rank = if n == 0 { u32::MAX } else { n };
        if stop.is_none_or(|(old, _)| rank < old) {
            stop = Some((rank, text.encode_utf16().count()));
        }
        text.push_str(&value);
        chars = next;
    }
    (text, stop.map(|(_, p)| p))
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
        let (edits, offset) = transaction("Tre", range(0, 3), proposal(range(0, 0))).unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].text.as_str(), "import 🌱\nTree");
        assert_eq!(offset, 14);
    }
    #[test]
    fn unicode_ranges_reject_surrogate_splits_and_overlaps_before_editing() {
        let text = "🐦 Tre";
        let word = range(3, 6);
        assert!(transaction(text, word, proposal(range(1, 1))).is_none());
        assert!(transaction(text, word, proposal(range(2, 4))).is_none());
        let (edits, offset) = transaction(text, word, proposal(range(0, 0))).unwrap();
        assert_eq!(edits.len(), 2);
        assert_eq!(offset, 17);
        assert_eq!(snippet("run(${1:args})$0"), ("run(args)".into(), Some(4)));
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
}
