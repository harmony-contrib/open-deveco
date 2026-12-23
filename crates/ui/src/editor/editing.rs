//! Edit the focused source buffer through NSH, preserving its undo stack.
use crate::{
    plugins::{self, EditorTarget},
    projects::local,
    services::app_services,
    store,
};
use nsh_base::editor::{
    EditorApi, EditorCommand, EditorEdit, EditorPosition, EditorRange, EditorSelection,
};
use nsh_core::prelude::*;
use open_deveco_core::{Diagnostic, DiagnosticSeverity, KeymapPreset, TextPosition, TextRange};

pub(crate) fn target() -> EditorTarget {
    EditorTarget::active()
}

pub(crate) fn available() -> bool {
    plugins::source_open() && store::active_file_snapshot().is_some()
}

pub(crate) fn writable() -> bool {
    available() && !store::format::locked(false)
}

pub(crate) fn run(command: EditorCommand) {
    let Some((_, api)) = target().api() else {
        return;
    };
    api.focus();
    api.run(command);
}

pub(crate) fn duplicate() {
    let Some((_, api)) = target().api() else {
        return;
    };
    api.focus();
    // DevEco duplicates a selection in place. Copy Line Down in VS Code
    // always duplicates the containing lines, including when text is selected.
    if crate::workbench::settings().preset == KeymapPreset::DevEco
        && let [s] = api.selections().as_slice()
        && s.anchor != s.head
    {
        let start = s.anchor.min(s.head);
        let end = s.anchor.max(s.head);
        let next = if start.line == end.line {
            EditorPosition::new(end.line, end.column + (end.column - start.column))
        } else {
            EditorPosition::new(end.line + (end.line - start.line), end.column)
        };
        api.edit(vec![EditorEdit::new(
            EditorRange::new(end, end),
            api.selected_text(),
        )]);
        api.set_selections(vec![EditorSelection::new(end, next)]);
    } else {
        api.run(EditorCommand::DuplicateLinesDown);
    }
}

/// Complete Current Statement (Cmd+Shift+Enter): close delimiters, add a
/// semicolon or block and move to an indented line.
pub(crate) fn complete_statement() {
    let target = target();
    if target.locked() {
        return;
    }
    let Some(path) = store::pane_path(target.split()) else {
        return;
    };
    let Some((revision, api)) = target.api() else {
        return;
    };
    let text = store::format::display(store::pane_content(target.split())).to_string();
    if api.value() != text.as_str() {
        return;
    }
    let Some(selection) = api.selections().last().copied() else {
        return;
    };
    let pos = TextPosition {
        line: selection.head.line,
        column: selection.head.column,
    };
    let transform = app_services()
        .lsp
        .complete_statement(&path, &text, pos)
        .ok()
        .flatten();
    let Some(transform) = transform else {
        return;
    };
    let Some((now, current)) = target.api() else {
        return;
    };
    if now != revision
        || store::pane_path(target.split()).as_deref() != Some(path.as_path())
        || current.value() != text.as_str()
        || current.selections().last() != Some(&selection)
    {
        return;
    }
    let range = nsh_base::editor::EditorRange::new(
        EditorPosition::new(transform.range.start.line, transform.range.start.column),
        EditorPosition::new(transform.range.end.line, transform.range.end.column),
    );
    current.edit(vec![EditorEdit::new(range, transform.new_text)]);
    if let Some(caret) = transform.caret {
        current.set_selections(vec![EditorSelection::caret(EditorPosition::new(
            caret.line,
            caret.column,
        ))]);
    }
    current.focus();
}

fn diagnostic_position(d: &Diagnostic) -> EditorPosition {
    d.range.map_or_else(
        || EditorPosition::new(d.line.saturating_sub(1), d.column.saturating_sub(1)),
        |r| EditorPosition::new(r.start.line, r.start.column),
    )
}

fn destination(
    diagnostics: &[Diagnostic],
    cursor: EditorPosition,
    next: bool,
) -> Option<EditorPosition> {
    let errors = diagnostics
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error);
    let positions = diagnostics
        .iter()
        .filter(|d| !errors || d.severity == DiagnosticSeverity::Error)
        .map(diagnostic_position);
    if next {
        positions
            .clone()
            .filter(|&p| p > cursor)
            .min()
            .or_else(|| positions.min())
    } else {
        positions
            .clone()
            .filter(|&p| p < cursor)
            .max()
            .or_else(|| positions.max())
    }
}

pub(crate) fn diagnostic(next: bool) {
    let Some((_, api)) = target().api() else {
        return;
    };
    let Some(cursor) = api.selections().last().map(|s| s.head) else {
        return;
    };
    let diagnostics = super::inspection::filter_current(store::focused_file_diagnostics());
    if let Some(to) = destination(&diagnostics, cursor, next) {
        api.focus();
        api.set_selections(vec![EditorSelection::caret(to)]);
    }
}

// Keep the exact starting selection (including its direction) to retrace
// an expansion. Coalesce repeated keys while the language service is busy.
#[derive(Clone, Default)]
struct Expansion {
    request: u64,
    target: EditorTarget,
    index: usize,
    source: SharedString,
    steps: Vec<EditorSelection>,
    level: usize,
    pending: bool,
}

impl Expansion {
    fn step(&mut self, grow: bool) -> Option<EditorSelection> {
        if grow {
            self.level += 1;
        } else {
            self.level = self.level.saturating_sub(1);
        }
        if self.pending {
            return None;
        }
        self.level = self.level.min(self.steps.len() - 1);
        Some(self.steps[self.level])
    }
}

fn levels(initial: EditorSelection, ranges: Vec<TextRange>) -> Vec<EditorSelection> {
    let pos = |p: TextPosition| EditorPosition::new(p.line, p.column);
    let mut steps = vec![initial];
    let (mut left, mut right) = (
        initial.anchor.min(initial.head),
        initial.anchor.max(initial.head),
    );
    for range in ranges {
        let (start, end) = (pos(range.start), pos(range.end));
        if start <= left && right <= end && (start < left || right < end) {
            steps.push(if initial.anchor > initial.head {
                EditorSelection::new(end, start)
            } else {
                EditorSelection::new(start, end)
            });
            (left, right) = (start, end);
        }
    }
    steps
}

fn fallback(api: &EditorApi, grow: bool) {
    api.run(if grow {
        EditorCommand::ExpandSelection
    } else {
        EditorCommand::ShrinkSelection
    });
}

pub(crate) fn expand(grow: bool) {
    let target = target();
    let Some((revision, api)) = target.api() else {
        return;
    };
    api.focus();
    let selections = api.selections();
    let [initial] = selections.as_slice() else {
        return fallback(&api, grow);
    };
    let initial = *initial;
    let Some(index) = target.index() else { return };
    let Some((path, source)) = store::active_file_snapshot() else {
        return;
    };
    let state = local::<Expansion>();
    let matches = state.with_untracked(|s| {
        target == s.target
            && index == s.index
            && s.source == source
            && s.steps.get(if s.pending { 0 } else { s.level }) == Some(&initial)
    });
    if matches {
        let mut next = None;
        state.update(|s| next = s.step(grow));
        if let Some(next) = next {
            api.set_selections(vec![next]);
        }
        return;
    }
    if !grow {
        return fallback(&api, false);
    }
    let request = state.with_untracked(|s| s.request + 1);
    state.set(Expansion {
        request,
        target,
        index,
        source: source.clone(),
        steps: vec![initial],
        level: 1,
        pending: true,
    });
    let start = initial.anchor.min(initial.head);
    let pos = TextPosition {
        line: start.line,
        column: start.column,
    };
    let lsp = app_services().lsp;
    plugins::background_task(
        move |_| {
            lsp.selection_ranges(&path, &store::format::display(source), pos)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if state.with_untracked(|s| s.request != request) {
                return;
            }
            let Some((_, api)) = target.api().filter(|(r, _)| {
                *r == revision && target.index() == Some(index) && EditorTarget::active() == target
            }) else {
                state.set(Expansion {
                    request,
                    ..Default::default()
                });
                return;
            };
            let steps = match result {
                Ok(ranges) => levels(initial, ranges),
                Err(error) => {
                    store::set_status_custom(error);
                    vec![initial]
                }
            };
            if steps.len() == 1 {
                let level = state.with_untracked(|s| s.level);
                state.set(Expansion {
                    request,
                    ..Default::default()
                });
                for _ in 0..level {
                    fallback(&api, true);
                }
            } else {
                state.update(|s| {
                    s.pending = false;
                    s.steps = steps;
                    s.level = s.level.min(s.steps.len() - 1);
                });
                api.set_selections(vec![state.with_untracked(|s| s.steps[s.level])]);
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_base::editor::{EditorCompletionRequest, editor};
    use nsh_core::platform::Os;
    use nsh_testing::Headless;
    use open_deveco_core::KeymapSettings;

    #[component]
    fn EditingHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_plugin_editor_arkts("alpha\nbeta");
        crate::workbench::apply_keymap(KeymapSettings::default());
        crate::workbench::bind(false);
        let target = EditorTarget::Primary;
        let handle = target.mount();
        let focused = crate::editor::find::source_focus(target);
        let complete = signal(false);
        let selected = signal(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!("Text {:?}", store::active_content().as_str())
            }))
            .child(text(move || {
                format!(
                    "Focus {} Completion {} Selection {}",
                    focused.get(),
                    complete.get(),
                    selected.get()
                )
            }))
            .child(
                nsh_base::button()
                    .on_press(move || {
                        crate::workbench::apply_keymap(KeymapSettings {
                            preset: KeymapPreset::VsCode,
                            ..Default::default()
                        });
                        target.focus_source();
                    })
                    .child(text("VS Code")),
            )
            .child(
                editor()
                    .auto_focus(true)
                    .component_ref(&handle)
                    .w_full()
                    .flex_1()
                    .language(|| Some("typescript".into()))
                    .value(|| Some(store::active_content()))
                    .on_change(move |text: &SharedString| {
                        target.changed(None);
                        store::update_active_content(text.clone());
                    })
                    .on_focus(move || {
                        target.focused();
                        focused.set(true);
                    })
                    .on_blur(move || focused.set(false))
                    .on_selection_change(move |s: &Vec<EditorSelection>| {
                        target.changed(Some(s));
                        selected.set(s.iter().any(|s| s.head != s.anchor));
                    })
                    .completion(true)
                    .on_completion_request(move |_: &EditorCompletionRequest| complete.set(true)),
            )
    }

    fn start(os: Os) -> Headless {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EditingHarness>());
        cfg.environment.os = os;
        Headless::start(cfg).unwrap()
    }

    #[test]
    fn focused_line_commands_override_editor_defaults_and_keep_undo() -> Result<(), String> {
        let mut app = start(Os::Linux);
        app.wait_for("Focus true Completion false Selection false")?;
        app.press_key("ctrl+d")?;
        app.wait_for(r#"Text "alpha\nalpha\nbeta""#)?;
        app.press_key("alt+shift+down")?;
        app.wait_for(r#"Text "alpha\nbeta\nalpha""#)?;
        app.press_key("ctrl+/")?;
        app.wait_for(r#"Text "alpha\nbeta\n// alpha""#)?;
        app.press_key("ctrl+y")?;
        app.wait_for(r#"Text "alpha\nbeta""#)?;
        app.press_key("ctrl+z")?;
        app.wait_for(r#"Text "alpha\nbeta\n// alpha""#)?;
        app.press_key("ctrl+space")?;
        app.wait_for("Focus true Completion true Selection false")
    }

    #[test]
    fn switching_presets_releases_the_deveco_duplicate_shortcut() -> Result<(), String> {
        let mut app = start(Os::MacOs);
        app.wait_for("Focus true Completion false Selection false")?;
        app.press_key("cmd+d")?;
        app.wait_for(r#"Text "alpha\nalpha\nbeta""#)?;
        app.press("VS Code")?;
        app.wait_for("Focus true Completion false Selection false")?;
        app.press_key("cmd+d")?;
        app.wait_for("Focus true Completion false Selection true")?;
        app.wait_for(r#"Text "alpha\nalpha\nbeta""#)
    }

    #[test]
    fn syntax_expansion_skips_partial_nodes_and_retraces_backward_selection() {
        let p = |column| EditorPosition::new(0, column);
        let r = |start, end| TextRange {
            start: TextPosition {
                line: 0,
                column: start,
            },
            end: TextPosition {
                line: 0,
                column: end,
            },
        };
        let initial = EditorSelection::new(p(5), p(3));
        let mut state = Expansion {
            steps: levels(initial, vec![r(3, 4), r(3, 5), r(2, 7), r(0, 8)]),
            ..Default::default()
        };
        assert_eq!(state.step(true), Some(EditorSelection::new(p(7), p(2))));
        assert_eq!(state.step(true), Some(EditorSelection::new(p(8), p(0))));
        assert_eq!(state.step(false), Some(EditorSelection::new(p(7), p(2))));
        assert_eq!(state.step(false), Some(initial));
    }

    #[test]
    fn diagnostic_navigation_prefers_errors_and_wraps_in_both_directions() {
        let make = |line, severity| Diagnostic {
            line,
            column: 2,
            severity,
            file: "active.ets".into(),
            message: String::new(),
            code: None,
            range: None,
        };
        let mut rows = vec![
            make(6, DiagnosticSeverity::Error),
            make(3, DiagnosticSeverity::Warning),
            make(2, DiagnosticSeverity::Error),
        ];
        rows[0].range = Some(TextRange {
            start: TextPosition { line: 4, column: 5 },
            end: TextPosition { line: 4, column: 6 },
        });
        let first = EditorPosition::new(1, 1);
        let last = EditorPosition::new(4, 5);
        assert_eq!(destination(&rows, first, true), Some(last));
        assert_eq!(destination(&rows, last, true), Some(first));
        assert_eq!(destination(&rows, first, false), Some(last));
        assert_eq!(
            destination(&rows[1..2], first, true),
            Some(EditorPosition::new(2, 1))
        );
        assert_eq!(destination(&[], first, true), None);
    }
}
