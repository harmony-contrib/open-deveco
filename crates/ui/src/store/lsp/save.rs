//! Run all actions against one revision. Only the final result enters the
//! editor's undo history. A failed optional action must never prevent Save.
use super::*;
use crate::plugins::EditorTarget;
use nsh_base::editor::{EditorEdit, EditorPosition, EditorRange, EditorSelection};

pub(crate) fn save() {
    let actions = state().with_untracked(|s| {
        let file = s.files.get(s.active_file_index?)?;
        file.dirty
            .then(|| s.preferences.actions_for(&s.project.root))
    });
    if let Some(a) = actions
        && (a.reformat || a.optimize_imports || a.cleanup)
        && !super::super::format::locked(false)
    {
        run(a, true);
    } else {
        super::super::editor::write_active_file();
    }
}

pub(crate) fn optimize_imports() {
    if !super::super::format::locked(false) {
        run(
            SaveActions {
                optimize_imports: true,
                ..Default::default()
            },
            false,
        );
    }
}

fn transform(
    actions: SaveActions,
    original: &str,
    optimize: impl FnOnce() -> CoreResult<String>,
    fixes: impl FnOnce(&str) -> CoreResult<Vec<TextEdit>>,
    format: impl FnOnce(&str) -> CoreResult<String>,
    restrict: impl FnOnce(&str, &str) -> CoreResult<String>,
) -> CoreResult<(String, Option<CoreError>)> {
    let mut next = if actions.optimize_imports {
        optimize()?
    } else {
        original.to_owned()
    };
    if actions.cleanup {
        let edits = fixes(&next)?;
        if !edits.is_empty() {
            next = TextEdit::apply_all(&next, &edits)?
        }
    }
    if actions.reformat {
        // An unavailable formatter must not discard earlier cleanups or
        // trigger a Git change query for an unformatted buffer.
        let formatted = match format(&next) {
            Err(e @ (CoreError::MissingFormatter(_) | CoreError::UnsupportedFormatting(_))) => {
                return Ok((next, Some(e)));
            }
            result => result?,
        };
        next = if actions.changed_lines_only {
            restrict(&next, &formatted)?
        } else {
            formatted
        };
    }
    Ok((next, None))
}

fn run(actions: SaveActions, save: bool) {
    let Some((path, text)) = active_file_snapshot() else {
        return;
    };
    let git = if actions.changed_lines_only {
        super::super::git::locate(&path)
    } else {
        None
    };
    let source = path.clone();
    let before = text.clone();
    request(
        Query::Format,
        app_services(),
        &path,
        &text,
        move |services, path, content, _| {
            let lsp = &*services.lsp;
            transform(
                actions,
                content,
                || lsp.organize_imports(path, content),
                |s| {
                    if matches!(
                        LanguageId::builtin(path),
                        Some(LanguageId::ArkTs | LanguageId::TypeScript)
                    ) {
                        lsp.fix_document(path, s)
                    } else {
                        Ok(Vec::new())
                    }
                },
                |s| {
                    if content == s {
                        lsp.format_document(path, s)
                    } else {
                        lsp.format_snapshot(path, s)
                    }
                },
                |s, formatted| {
                    let Some((root, rel)) = git else {
                        return Ok(s.to_owned());
                    };
                    services
                        .project
                        .git_format_changes(&root, &rel, s, formatted)
                },
            )
        },
        move |result| {
            let result = result.map(|(new, skipped)| {
                if let Some(error) = skipped {
                    format_problem(&source, &error);
                }
                new
            });
            let status = match result {
                Ok(new) if new != before.as_str() => {
                    if !apply(before, new) {
                        return;
                    }
                    Some("vision.optimized")
                }
                Ok(_) => Some("vision.unchanged"),
                Err(e) => {
                    log::warn!("Editor actions: {e}");
                    set_status_custom(format!(
                        "{} {}",
                        nsh_core::t!("vision.failed"),
                        format_err_detail(&e)
                    ));
                    None
                }
            };
            if save {
                super::super::editor::write_active_file();
                if status.is_none() && active_file_index().is_some_and(|i| !is_tab_dirty(i)) {
                    set_status_custom(nsh_core::t!("vision.skipped").to_string());
                }
            } else if let Some(key) = status {
                set_status_custom(nsh_core::t!(key).to_string());
            }
        },
    )
}

fn apply(original: SharedString, next: String) -> bool {
    let old = super::super::format::display(original);
    let replacement = super::super::format::display(next.into());
    if old == replacement {
        return true;
    }
    if let Some((_, api)) = EditorTarget::Primary.api() {
        let current = api.value();
        if current != old.as_str() {
            return false;
        }
        let end = EditorPosition::new(
            current.matches('\n').count() as u32,
            current
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .encode_utf16()
                .count() as u32,
        );
        let caret = api.selections().last().map(|s| s.head);
        api.edit(vec![EditorEdit::new(
            EditorRange::new(EditorPosition::new(0, 0), end),
            replacement.to_string(),
        )]);
        if let Some(pos) = caret {
            let line = caret_line(&current, &replacement, pos.line);
            let width = replacement
                .split('\n')
                .nth(line as usize)
                .unwrap_or_default()
                .encode_utf16()
                .count() as u32;
            api.set_selections(vec![EditorSelection::caret(EditorPosition::new(
                line,
                pos.column.min(width),
            ))]);
        }
    }
    update_active_content(replacement);
    true
}

fn caret_line(old: &str, new: &str, line: u32) -> u32 {
    let suffix = old
        .rsplit('\n')
        .zip(new.rsplit('\n'))
        .take_while(|(a, b)| a == b)
        .count() as u32;
    let from_end = (old.matches('\n').count() as u32).saturating_sub(line);
    let last = new.matches('\n').count() as u32;
    if from_end < suffix {
        last.saturating_sub(from_end)
    } else {
        line.min(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn save_combines_cleanup_imports_and_format_as_one_replacement() {
        let actions = SaveActions {
            optimize_imports: true,
            cleanup: true,
            reformat: true,
            changed_lines_only: true,
        };
        let result = transform(
            actions,
            "import X\nlet a=1",
            || Ok("let a=1".into()),
            |s| {
                assert_eq!(s, "let a=1");
                Ok(vec![TextEdit {
                    range: TextRange {
                        start: Default::default(),
                        end: TextPosition { line: 0, column: 3 },
                    },
                    new_text: "const".into(),
                }])
            },
            |s| {
                assert_eq!(s, "const a=1");
                Ok("const a = 1\n".into())
            },
            |s, new| {
                assert_eq!(s, "const a=1");
                Ok(new.into())
            },
        );
        assert_eq!(result.unwrap(), ("const a = 1\n".into(), None));
        assert_eq!(
            caret_line("import X\nimport Y\nlet a\n", "import Y\nlet a\n", 2),
            1
        );
    }
    #[test]
    fn missing_formatter_preserves_successful_save_actions() {
        let actions = SaveActions {
            reformat: true,
            optimize_imports: true,
            changed_lines_only: true,
            ..Default::default()
        };
        let result = transform(
            actions,
            "import X\nlet a=1",
            || Ok("let a=1".into()),
            |_| panic!(),
            |_| Err(CoreError::MissingFormatter("rustfmt")),
            |_, _| panic!(),
        );
        assert_eq!(
            result.unwrap(),
            (
                "let a=1".into(),
                Some(CoreError::MissingFormatter("rustfmt"))
            )
        );
    }
    #[test]
    fn project_overrides_leave_other_roots_and_disabled_actions_alone() {
        let mut prefs = IdePreferences::default();
        prefs.save_actions.insert(
            "One".into(),
            SaveActions {
                cleanup: true,
                ..Default::default()
            },
        );
        assert!(prefs.actions_for(Path::new("One")).cleanup);
        let other = prefs.actions_for(Path::new("Two"));
        assert_eq!(
            transform(
                other,
                "unmodified",
                || panic!(),
                |_| panic!(),
                |_| panic!(),
                |_, _| panic!()
            )
            .unwrap(),
            ("unmodified".into(), None)
        );
    }
}
