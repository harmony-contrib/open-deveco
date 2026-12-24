//! Run all actions against one revision. Only the final result enters the
//! editor's undo history. A failed optional action must never prevent Save.
use super::*;
use crate::plugins::EditorTarget;
use nsh_base::editor::{EditorEdit, EditorPosition, EditorRange, EditorSelection};

pub(crate) fn save() {
    let svg = state().with_untracked(|s| {
        s.active_file_index
            .and_then(|index| s.files.get(index))
            .is_some_and(|file| {
                open_deveco_core::MediaKind::from_path(&file.full_path)
                    == Some(open_deveco_core::MediaKind::Svg)
            })
    });
    if svg {
        // SVG buffers are edited as source text but have no LSP save actions.
        super::super::editor::write_active_file();
        return;
    }
    let actions = state().with_untracked(|s| {
        let file = s.files.get(s.active_file_index?)?;
        file.dirty
            .then(|| s.preferences.actions_for(&s.project.root))
    });
    if let Some(a) = actions
        && (a.reformat || a.optimize_imports || a.cleanup)
        && !super::super::format::locked(super::super::focused_group())
        && crate::plugins::source_open()
    {
        run(a, true);
    } else {
        super::super::editor::write_active_file();
    }
}

pub(crate) fn optimize_imports() {
    if !super::super::format::locked(super::super::focused_group()) && crate::plugins::source_open()
    {
        run(
            SaveActions {
                optimize_imports: true,
                ..Default::default()
            },
            false,
        );
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ReformatScope {
    #[default]
    WholeFile,
    SelectedText,
    VcsChanges,
}

#[derive(Clone, Copy)]
struct ReformatRequest {
    scope: ReformatScope,
    selection: Option<TextRange>,
    rearrange: bool,
}

/// Show Reformat File Dialog (Cmd+Alt+Shift+L).
pub(crate) fn reformat_file(
    mut actions: SaveActions,
    scope: ReformatScope,
    selection: Option<TextRange>,
    rearrange: bool,
) {
    if super::super::format::locked(super::super::focused_group()) || !crate::plugins::source_open()
    {
        return;
    }
    match scope {
        ReformatScope::VcsChanges => actions.changed_lines_only = true,
        ReformatScope::WholeFile | ReformatScope::SelectedText => {
            actions.changed_lines_only = false
        }
    }
    actions.reformat = true;
    run_with(
        actions,
        false,
        Some(ReformatRequest {
            scope,
            selection,
            rearrange,
        }),
    );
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

// The requested save can outlive a tab selection, never a document or
// project. Keep "new edits" distinct from "no longer this document".
struct Revision {
    root: PathBuf,
    index: usize,
    path: PathBuf,
    text: SharedString,
}

impl Revision {
    fn unchanged(&self, s: &IdeState, save: bool) -> Option<bool> {
        let file = s.files.get(self.index)?;
        if s.screen != AppScreen::Workspace
            || s.project.root != self.root
            || !s.open_tabs.contains(&self.index)
            || file.full_path != self.path
            || (save && !file.dirty)
        {
            return None;
        }
        Some(std::ptr::eq(file.content.as_deref()?, self.text.as_str()))
    }
}

fn run(actions: SaveActions, save: bool) {
    run_with(actions, save, None);
}

fn run_with(actions: SaveActions, save: bool, request: Option<ReformatRequest>) {
    let Some((path, text)) = active_file_snapshot() else {
        return;
    };
    let git = if actions.changed_lines_only {
        super::super::git::locate(&path)
    } else {
        None
    };
    let target = EditorTarget::active();
    let Some(index) = target.index() else { return };
    let revision = Revision {
        root: current_project_root(),
        index,
        path: path.clone(),
        text: text.clone(),
    };
    let options = actions.reformat.then(|| formatting_options(&path));
    let style = formatting_style(&path);
    let services = app_services();
    let generation = services.plugins.catalog().generation;
    let dialog_git = git.clone();
    // Format requests normally discard replies when the active revision
    // changes. A save belongs to the requested file even after switching
    // groups, and must never be superseded by formatting a different tab.
    let lane = if save {
        Query::Save(index)
    } else {
        Query::Format
    };
    lane.schedule(
        move |plugins, _| {
            if plugins.catalog().generation != generation {
                return Err("registry changed".into());
            }
            let path = path.as_path();
            let content = text.as_str();
            let lsp = &*services.lsp;
            Ok((|| -> CoreResult<(String, Option<CoreError>)> {
                let Some(request) = request else {
                    return transform(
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
                            let options = options.as_ref().expect("reformat requested");
                            lsp.format_with_style(path, s, options, style, content == s)
                        },
                        |s, formatted| {
                            let Some((root, rel)) = git else {
                                return Ok(s.to_owned());
                            };
                            services
                                .project
                                .git_format_changes(&root, &rel, s, formatted)
                        },
                    );
                };
                let mut next = if request.rearrange {
                    lsp.rearrange_entries(path, content)?
                } else {
                    content.to_owned()
                };
                if actions.optimize_imports {
                    next = lsp.organize_imports(path, &next)?;
                }
                if actions.cleanup
                    && matches!(
                        LanguageId::builtin(path),
                        Some(LanguageId::ArkTs | LanguageId::TypeScript)
                    )
                {
                    let edits = lsp.fix_document(path, &next)?;
                    if !edits.is_empty() {
                        next = TextEdit::apply_all(&next, &edits)?;
                    }
                }
                if actions.reformat {
                    let opts = options.as_ref().expect("reformat requested");
                    match request.scope {
                        ReformatScope::SelectedText => {
                            if let Some(range) = request.selection {
                                let starts = TextRange::byte_ranges(
                                    &next,
                                    [TextRange {
                                        start: range.start,
                                        end: range.start,
                                    }],
                                )?;
                                let ends = TextRange::byte_ranges(
                                    &next,
                                    [TextRange {
                                        start: range.end,
                                        end: range.end,
                                    }],
                                )?;
                                let slice = &next[starts[0].start..ends[0].start];
                                let formatted = match lsp.format_with_style(
                                    path,
                                    slice,
                                    opts,
                                    style,
                                    next.as_str() == content,
                                ) {
                                    Err(
                                        e @ (CoreError::MissingFormatter(_)
                                        | CoreError::UnsupportedFormatting(_)),
                                    ) => return Ok((next, Some(e))),
                                    other => other?,
                                };
                                let mut out = String::with_capacity(next.len() + formatted.len());
                                out.push_str(&next[..starts[0].start]);
                                out.push_str(&formatted);
                                out.push_str(&next[ends[0].start..]);
                                next = out;
                            }
                        }
                        ReformatScope::VcsChanges => {
                            if let Some((root, rel)) = dialog_git.as_ref() {
                                let formatted = match lsp.format_with_style(
                                    path,
                                    &next,
                                    opts,
                                    style,
                                    next.as_str() == content,
                                ) {
                                    Err(
                                        e @ (CoreError::MissingFormatter(_)
                                        | CoreError::UnsupportedFormatting(_)),
                                    ) => return Ok((next, Some(e))),
                                    other => other?,
                                };
                                next = services
                                    .project
                                    .git_format_changes(root, rel, &next, &formatted)?;
                            }
                        }
                        ReformatScope::WholeFile => {
                            let formatted = match lsp.format_with_style(
                                path,
                                &next,
                                opts,
                                style,
                                next.as_str() == content,
                            ) {
                                Err(
                                    e @ (CoreError::MissingFormatter(_)
                                    | CoreError::UnsupportedFormatting(_)),
                                ) => return Ok((next, Some(e))),
                                other => other?,
                            };
                            next = formatted;
                        }
                    }
                }
                Ok((next, None))
            })())
        },
        move |result| {
            let Some(unchanged) = state().with_untracked(|s| revision.unchanged(s, save)) else {
                return;
            };
            let Revision {
                path: source,
                text: before,
                ..
            } = revision;
            let mounted = target.index() == Some(index);
            if !unchanged
                || app_services().plugins.catalog().generation != generation
                || (mounted && (!target.visible() || target.locked()))
                || (!save && (!mounted || target != EditorTarget::active()))
            {
                if save {
                    super::super::editor::write_file(index, Some(before));
                }
                return;
            }
            let result = result
                .unwrap_or_else(|message| Err(CoreError::ProcessFailed(message)))
                .map(|(new, skipped)| {
                    if let Some(error) = skipped {
                        format_problem(&source, &error);
                    }
                    new
                });
            let status = match result {
                Ok(new) if new != before.as_str() => {
                    if apply(target, index, before, new) {
                        Some("vision.optimized")
                    } else {
                        None
                    }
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
                super::super::editor::write_file(index, None);
                if status.is_none() && !is_tab_dirty(index) {
                    set_status_custom(nsh_core::t!("vision.skipped").to_string());
                }
            } else if let Some(key) = status {
                set_status_custom(nsh_core::t!(key).to_string());
            }
        },
    )
}

fn apply(target: EditorTarget, index: usize, original: SharedString, next: String) -> bool {
    let old = super::super::format::display(original);
    let replacement = super::super::format::display(next.into());
    if old == replacement {
        return true;
    }
    if target.index() == Some(index)
        && let Some((_, api)) = target.api()
    {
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
    update_file_content(index, replacement);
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
mod split_tests;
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
