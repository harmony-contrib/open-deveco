//! Debounce per workspace and apply only to the same live, focused revision.
use super::*;
use crate::plugins::EditorTarget;
use nsh_base::editor::{EditorEdit, EditorPosition, EditorRange};

fn enabled(path: &Path) -> bool {
    editor_pref(|p| match LanguageId::builtin(path) {
        Some(LanguageId::ArkTs) => p.editor_options.auto_import.arkts,
        Some(LanguageId::TypeScript) => p.editor_options.auto_import.typescript,
        _ => false,
    })
}

pub(crate) fn request_auto_import(target: EditorTarget, focused: Signal<bool>) {
    let Some(path) = pane_path(target.split()).filter(|p| enabled(p)) else {
        return;
    };
    // NSH delivers the selection and buffer callbacks separately. Capture
    // both after the same frame, never a pre-edit cursor and a new text.
    crate::projects::after_render(move || {
        if focused.try_get() != Some(true)
            || target.locked()
            || pane_path(target.split()).as_ref() != Some(&path)
        {
            return;
        }
        let Some((rev, api)) = target.api() else {
            return;
        };
        let selections = api.selections();
        let [caret] = selections.as_slice() else {
            return;
        };
        if caret.anchor != caret.head || caret.head.column == 0 {
            return;
        }
        let position = TextPosition {
            line: caret.head.line,
            column: caret.head.column,
        };
        let content = super::super::format::display(pane_content(target.split()));
        let service = app_services().lsp;
        let source = path.clone();
        let root = current_project_root();
        let text = content.clone();
        Query::AutoImport.schedule(
            move |_, _| {
                service
                    .unambiguous_import(&source, &text, position)
                    .map_err(|e| e.to_string())
            },
            move |result| {
                if focused.try_get() != Some(true)
                    || target.locked()
                    || !enabled(&path)
                    || crate::modals::is_open()
                    || current_project_root() != root
                    || pane_path(target.split()).as_ref() != Some(&path)
                {
                    return;
                }
                let Some((current, api)) = target.api() else {
                    return;
                };
                if current != rev {
                    return;
                }
                let edit = match result {
                    Ok(Some(edit)) => edit,
                    Ok(None) => return,
                    Err(err) => {
                        set_status_custom(err);
                        return;
                    }
                };
                if edit.range.start != edit.range.end || api.value() != content.as_str() {
                    return;
                }
                let at = EditorPosition::new(edit.range.start.line, edit.range.start.column);
                api.edit(vec![EditorEdit::new(
                    EditorRange::new(at, at),
                    edit.new_text,
                )]);
            },
        );
    });
}
