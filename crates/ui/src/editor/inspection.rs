//! Per-file highlight levels, issue summary and the top-right Inspection Widget.
use std::{collections::BTreeMap, path::PathBuf};

use crate::{
    controls::{
        command_shortcut_label, hint_tooltip, icon_menu_action, icon_menu_radio_action,
        lucide_icon, menu_divider, popup_menu, semantic_icon, spinner_icon,
    },
    i18n::tr,
    icons::{IconSpec, Lucide, Tone},
    store,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{Diagnostic, DiagnosticSeverity, EditorHighlightStyle};

/// How much analysis the editor shows for one file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum HighlightLevel {
    #[default]
    AllProblems,
    Syntax,
    None,
}

impl HighlightLevel {
    pub(crate) const ALL: [Self; 3] = [Self::AllProblems, Self::Syntax, Self::None];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::AllProblems => "inspection_widget.all_problems",
            Self::Syntax => "inspection_widget.syntax",
            Self::None => "inspection_widget.none",
        }
    }
}

#[derive(Clone, Default)]
struct Levels(BTreeMap<PathBuf, HighlightLevel>);

pub(crate) fn highlight_level(path: &std::path::Path) -> HighlightLevel {
    crate::projects::local::<Levels>().with(|levels| {
        levels
            .0
            .get(path)
            .copied()
            .unwrap_or(HighlightLevel::AllProblems)
    })
}

pub(crate) fn set_highlight_level(path: PathBuf, level: HighlightLevel) {
    crate::projects::local::<Levels>().update(|levels| {
        if level == HighlightLevel::AllProblems {
            levels.0.remove(&path);
        } else {
            levels.0.insert(path, level);
        }
    });
}

/// Parser diagnostics stay visible in Syntax mode. They carry the parser's
/// stable local code, never a language-server protocol payload.
pub(crate) fn is_syntax_diagnostic(diagnostic: &Diagnostic) -> bool {
    let Some(code) = diagnostic.code.as_deref() else {
        return false;
    };
    let code = code.to_ascii_lowercase();
    code == "oxc-parse"
        || code == "json5-syntax"
        || code == "lite.parser"
        || code.starts_with("hml.")
        || code.starts_with("css.")
        || code.starts_with("lite.")
        || code.contains("syntax")
}

pub(crate) fn filter_diagnostics(
    diagnostics: Vec<Diagnostic>,
    level: HighlightLevel,
) -> Vec<Diagnostic> {
    match level {
        HighlightLevel::AllProblems => diagnostics,
        HighlightLevel::Syntax => diagnostics
            .into_iter()
            .filter(is_syntax_diagnostic)
            .collect(),
        HighlightLevel::None => Vec::new(),
    }
}

/// Apply editor-only highlight overrides without touching the diagnostic's
/// semantic severity. Used by editor rendering and ruler marks; problem
/// counts, exports, navigation and builds keep reading the original list.
pub(crate) fn apply_highlight_overrides(
    diagnostics: &[Diagnostic],
    overrides: &BTreeMap<String, EditorHighlightStyle>,
) -> Vec<Diagnostic> {
    diagnostics
        .iter()
        .filter_map(|diagnostic| {
            let style = diagnostic
                .code
                .as_deref()
                .and_then(|code| overrides.get(code).copied())
                .unwrap_or_default();
            style
                .effective_severity(diagnostic.severity)
                .map(|severity| Diagnostic {
                    severity,
                    ..diagnostic.clone()
                })
        })
        .collect()
}

/// Editor visuals for the current file with saved per-rule overrides applied.
pub(crate) fn visual_diagnostics(diagnostics: &[Diagnostic]) -> Vec<Diagnostic> {
    store::editor_pref(|prefs| {
        apply_highlight_overrides(diagnostics, &prefs.inspection_highlighting)
    })
}

pub(crate) fn filter_current(diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let level = store::pane_path(store::focused_group())
        .map(|path| highlight_level(&path))
        .unwrap_or_default();
    filter_diagnostics(diagnostics, level)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum ProblemKind {
    Error,
    Warning,
    WeakWarning,
    Typo,
}

impl ProblemKind {
    pub(crate) const ALL: [Self; 4] = [Self::Error, Self::Warning, Self::WeakWarning, Self::Typo];

    pub(crate) fn of(diagnostic: &Diagnostic) -> Self {
        if diagnostic
            .code
            .as_deref()
            .is_some_and(|code| code.starts_with("spell:"))
        {
            return Self::Typo;
        }
        match diagnostic.severity {
            DiagnosticSeverity::Error => Self::Error,
            DiagnosticSeverity::Warning => Self::Warning,
            DiagnosticSeverity::Information | DiagnosticSeverity::Hint => Self::WeakWarning,
        }
    }

    pub(crate) fn label_key(self) -> &'static str {
        match self {
            Self::Error => "inspection_widget.errors",
            Self::Warning => "inspection_widget.warnings",
            Self::WeakWarning => "inspection_widget.weak_warnings",
            Self::Typo => "inspection_widget.typos",
        }
    }

    pub(crate) fn slug(self) -> &'static str {
        match self {
            Self::Error => "errors",
            Self::Warning => "warnings",
            Self::WeakWarning => "weak-warnings",
            Self::Typo => "typos",
        }
    }

    pub(crate) fn icon(self) -> IconSpec {
        let (glyph, tone) = match self {
            Self::Error => (Lucide::CircleX, Tone::Error),
            Self::Warning => (Lucide::TriangleExclamationPoint, Tone::Warning),
            Self::WeakWarning => (Lucide::CircleExclamationPoint, Tone::Accent),
            Self::Typo => (Lucide::SpellCheck, Tone::Data),
        };
        IconSpec { glyph, tone }
    }
}

/// Counts of the current file's visible diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) errors: usize,
    pub(crate) warnings: usize,
    pub(crate) weak_warnings: usize,
    pub(crate) typos: usize,
}

impl Summary {
    pub(crate) fn from_diagnostics(diagnostics: &[Diagnostic]) -> Self {
        let mut summary = Self::default();
        for diagnostic in diagnostics {
            *summary.count_mut(ProblemKind::of(diagnostic)) += 1;
        }
        summary
    }

    pub(crate) fn count(&self, kind: ProblemKind) -> usize {
        match kind {
            ProblemKind::Error => self.errors,
            ProblemKind::Warning => self.warnings,
            ProblemKind::WeakWarning => self.weak_warnings,
            ProblemKind::Typo => self.typos,
        }
    }

    fn count_mut(&mut self, kind: ProblemKind) -> &mut usize {
        match kind {
            ProblemKind::Error => &mut self.errors,
            ProblemKind::Warning => &mut self.warnings,
            ProblemKind::WeakWarning => &mut self.weak_warnings,
            ProblemKind::Typo => &mut self.typos,
        }
    }

    pub(crate) fn total(&self) -> usize {
        self.errors + self.warnings + self.weak_warnings + self.typos
    }

    /// A compact 0-100 health score for the current file.
    pub(crate) fn score(&self) -> u32 {
        let penalty =
            self.errors * 20 + self.warnings * 8 + self.typos * 4 + self.weak_warnings * 2;
        100u32.saturating_sub(penalty as u32)
    }
}

fn problem_parts(summary: Summary) -> Vec<String> {
    ProblemKind::ALL
        .into_iter()
        .filter_map(|kind| {
            let count = summary.count(kind);
            (count > 0).then(|| format!("{}: {count}", tr(kind.label_key())()))
        })
        .collect()
}

fn summary_label(level: HighlightLevel, summary: Summary, busy: bool) -> SharedString {
    if busy {
        return tr("inspection_widget.analyzing")();
    }
    if level == HighlightLevel::None {
        return tr("inspection_widget.disabled")();
    }
    if summary.total() == 0 {
        return tr("inspection_widget.no_problems")();
    }
    format!(
        "{} — {}",
        tr("inspection_widget.title")(),
        problem_parts(summary).join(", ")
    )
    .into()
}

fn score_label(level: HighlightLevel, summary: Summary, busy: bool) -> SharedString {
    if busy {
        return tr("inspection_widget.analyzing")();
    }
    if level == HighlightLevel::None {
        return tr("inspection_widget.disabled")();
    }
    nsh_core::t!("inspection_widget.score")
        .replace("%{score}", &summary.score().to_string())
        .into()
}

fn count_badge(kind: ProblemKind, count: usize) -> impl IntoElement {
    view()
        .test_id(&format!("inspection-widget-{}", kind.slug()))
        .flex_row()
        .items_center()
        .gap_1()
        .child(semantic_icon(kind.icon(), 13.))
        .child(
            text(count.to_string())
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().foreground),
        )
}

fn trigger_body(
    busy: Memo<bool>,
    level: Memo<HighlightLevel>,
    summary: Memo<Summary>,
) -> impl IntoElement {
    dynamic(move || {
        if busy.get() {
            return view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(spinner_icon(13., || color(theme().ring)))
                .child(
                    text(tr("inspection_widget.analyzing"))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .into_element();
        }
        if level.get() == HighlightLevel::None {
            return view()
                .test_id("inspection-widget-disabled")
                .flex_row()
                .items_center()
                .gap_1()
                .child(lucide_icon(Lucide::EyeOff, 13., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(tr("inspection_widget.disabled"))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .into_element();
        }
        let current = summary.get();
        if current.total() == 0 {
            return view()
                .test_id("inspection-widget-ok")
                .flex_row()
                .items_center()
                .gap_1()
                .child(lucide_icon(Lucide::CircleCheck, 13., || {
                    color(crate::theme::success())
                }))
                .child(
                    text(tr("inspection_widget.no_problems"))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .into_element();
        }
        let mut row = view().flex_row().items_center().gap_1p5();
        for kind in ProblemKind::ALL {
            let count = current.count(kind);
            if count > 0 {
                row = row.child(count_badge(kind, count).into_element());
            }
        }
        row.into_element()
    })
}

fn header(
    level: Memo<HighlightLevel>,
    summary: Memo<Summary>,
    busy: Memo<bool>,
) -> impl IntoElement {
    view()
        .w_full()
        .px_2()
        .py_1()
        .flex_col()
        .gap_0p5()
        .child(
            text(tr("inspection_widget.title"))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().popover_foreground),
        )
        .child(
            text(move || score_label(level.get(), summary.get(), busy.get()))
                .test_id("inspection-widget-score")
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
}

fn level_item(
    split: crate::store::GroupId,
    target: HighlightLevel,
    current: Memo<HighlightLevel>,
) -> nsh_base::MenuItemElement {
    let label = tr(target.key());
    icon_menu_radio_action(
        move || current.get() == target,
        label,
        move || {
            if let Some(path) = store::pane_path(split) {
                set_highlight_level(path, target);
            }
        },
    )
    .test_id(match target {
        HighlightLevel::AllProblems => "inspection-widget-level-all",
        HighlightLevel::Syntax => "inspection-widget-level-syntax",
        HighlightLevel::None => "inspection-widget-level-none",
    })
}

fn focus_problem(split: crate::store::GroupId, next: bool) {
    store::focus_group(split);
    super::editing::diagnostic(next);
}

fn show_problems(split: crate::store::GroupId) {
    store::focus_group(split);
    store::inspection::show_current();
    store::dock::ensure_tool(store::BottomTab::Problems);
}

/// The top-right Inspection Widget of one editor pane.
pub(crate) fn widget(
    split: impl Into<crate::store::GroupId>,
    diagnostics: Memo<Vec<Diagnostic>>,
) -> impl IntoElement {
    let split = split.into();
    let path = computed(move || store::pane_path(split));
    let level = computed(move || {
        path.get()
            .map(|path| highlight_level(&path))
            .unwrap_or_default()
    });
    let summary = computed(move || Summary::from_diagnostics(&diagnostics.get()));
    let busy = computed(move || store::analysis_pending(split));
    let label = computed(move || summary_label(level.get(), summary.get(), busy.get()));

    let trigger = view()
        .test_id("inspection-widget")
        .accessible(true)
        .focusable(true)
        .role(AccessibilityRole::Button)
        .label(move || label.get())
        .tooltip(hint_tooltip(move || label.get()))
        .cursor_pointer()
        .h(px(24.))
        .min_h(px(24.))
        .px_2()
        .flex_row()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border.opacity(0.8))
        .bg(|| theme().card.opacity(0.94))
        .shadow_sm()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(trigger_body(busy, level, summary));

    let mut menu = popup_menu()
        .placement(Placement::Bottom)
        .trigger(trigger)
        .child(header(level, summary, busy))
        .child(menu_divider());
    for target in HighlightLevel::ALL {
        menu = menu.child(level_item(split, target, level));
    }
    let menu = menu
        .child(menu_divider())
        .child(
            icon_menu_action(
                Some(Lucide::ArrowUp),
                tr("inspection_widget.previous"),
                Some(command_shortcut_label("navigation.previous_error")),
                move || focus_problem(split, false),
            )
            .test_id("inspection-widget-prev"),
        )
        .child(
            icon_menu_action(
                Some(Lucide::ArrowDown),
                tr("inspection_widget.next"),
                Some(command_shortcut_label("navigation.next_error")),
                move || focus_problem(split, true),
            )
            .test_id("inspection-widget-next"),
        )
        .child(menu_divider())
        .child(
            icon_menu_action(
                Some(Lucide::ListChecks),
                tr("inspection_widget.show_problems"),
                None,
                move || show_problems(split),
            )
            .test_id("inspection-widget-problems"),
        )
        .child(
            icon_menu_action(
                Some(Lucide::Settings),
                tr("inspection_widget.configure"),
                None,
                || {
                    store::select_settings_page(store::SettingsPage::Inspections);
                },
            )
            .test_id("inspection-widget-configure"),
        );
    view()
        .absolute()
        .top(px(4.))
        .right(px(super::overview::RULER_WIDTH + 6.))
        .child(menu)
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{TextPosition, TextRange};

    fn diagnostic(line: u32, severity: DiagnosticSeverity, code: Option<&str>) -> Diagnostic {
        Diagnostic {
            file: "active.ets".into(),
            line,
            column: 1,
            severity,
            code: code.map(str::to_owned),
            message: "problem".into(),
            range: None,
        }
    }

    #[test]
    fn highlight_level_filters_syntax_and_hides_all_problems() {
        let diags = vec![
            diagnostic(1, DiagnosticSeverity::Error, Some("oxc-parse")),
            diagnostic(2, DiagnosticSeverity::Error, Some("hml.syntax")),
            diagnostic(3, DiagnosticSeverity::Warning, Some("@arkui/foreach-key")),
            diagnostic(4, DiagnosticSeverity::Information, Some("spell:teh")),
            diagnostic(5, DiagnosticSeverity::Hint, Some("hint")),
        ];
        let syntax = filter_diagnostics(diags.clone(), HighlightLevel::Syntax);
        assert_eq!(
            syntax.iter().map(|d| d.line).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(
            filter_diagnostics(diags.clone(), HighlightLevel::AllProblems).len(),
            5
        );
        assert!(filter_diagnostics(diags, HighlightLevel::None).is_empty());
    }

    #[test]
    fn summary_counts_weak_warnings_and_typos_and_scores_errors_higher() {
        let clean = Summary::default();
        assert_eq!(clean.total(), 0);
        assert_eq!(clean.score(), 100);

        let rows = vec![
            diagnostic(1, DiagnosticSeverity::Error, Some("oxc-parse")),
            diagnostic(2, DiagnosticSeverity::Error, None),
            diagnostic(3, DiagnosticSeverity::Warning, None),
            diagnostic(4, DiagnosticSeverity::Information, Some("spell:teh")),
            diagnostic(5, DiagnosticSeverity::Information, None),
            diagnostic(6, DiagnosticSeverity::Hint, None),
        ];
        let summary = Summary::from_diagnostics(&rows);
        assert_eq!(summary.errors, 2);
        assert_eq!(summary.warnings, 1);
        assert_eq!(summary.typos, 1);
        assert_eq!(summary.weak_warnings, 2);
        assert_eq!(summary.total(), 6);
        assert!(summary.score() < clean.score());
        assert!(
            Summary::from_diagnostics(&rows[..1]).score()
                < Summary::from_diagnostics(&rows[2..3]).score()
        );
    }

    #[test]
    fn syntax_filter_recognizes_range_diagnostics_by_code_only() {
        let mut d = diagnostic(1, DiagnosticSeverity::Error, Some("css.syntax"));
        d.range = Some(TextRange {
            start: TextPosition { line: 0, column: 0 },
            end: TextPosition { line: 0, column: 2 },
        });
        assert!(is_syntax_diagnostic(&d));
        d.code = Some("@performance/x".into());
        assert!(!is_syntax_diagnostic(&d));
        d.code = None;
        assert!(!is_syntax_diagnostic(&d));
    }
}

#[test]
fn highlight_overrides_change_only_editor_rendering() {
    use open_deveco_core::EditorHighlightStyle;
    let raw = vec![
        Diagnostic {
            file: "active.ets".into(),
            line: 1,
            column: 1,
            severity: DiagnosticSeverity::Warning,
            code: Some("arkts-no-var".into()),
            message: "Use let".into(),
            range: None,
        },
        Diagnostic {
            file: "active.ets".into(),
            line: 2,
            column: 1,
            severity: DiagnosticSeverity::Error,
            code: Some("arkts-no-any-unknown".into()),
            message: "No any".into(),
            range: None,
        },
        Diagnostic {
            file: "active.ets".into(),
            line: 3,
            column: 1,
            severity: DiagnosticSeverity::Information,
            code: Some("spell:teh".into()),
            message: "Typo".into(),
            range: None,
        },
    ];
    let before_export = serde_json::to_string(&raw).unwrap();
    let before_summary = Summary::from_diagnostics(&raw);
    assert_eq!(before_summary.warnings, 1);
    assert_eq!(before_summary.errors, 1);
    assert_eq!(before_summary.typos, 1);

    let overrides = BTreeMap::from([
        ("arkts-no-var".to_owned(), EditorHighlightStyle::Hint),
        (
            "arkts-no-any-unknown".to_owned(),
            EditorHighlightStyle::None,
        ),
    ]);
    let visual = apply_highlight_overrides(&raw, &overrides);
    assert_eq!(visual.len(), 2);
    assert_eq!(visual[0].severity, DiagnosticSeverity::Hint);
    assert_eq!(visual[0].code.as_deref(), Some("arkts-no-var"));
    assert_eq!(visual[1].severity, DiagnosticSeverity::Information);

    // Semantic severity, exported diagnostics and problem counts stay
    // identical after visual overrides are active.
    assert_eq!(raw[0].severity, DiagnosticSeverity::Warning);
    assert_eq!(serde_json::to_string(&raw).unwrap(), before_export);
    assert_eq!(Summary::from_diagnostics(&raw), before_summary);

    // Reset restores the severity-derived rendering.
    let reset = BTreeMap::from([("arkts-no-var".to_owned(), EditorHighlightStyle::Default)]);
    assert_eq!(
        apply_highlight_overrides(&raw[..1], &reset)[0].severity,
        DiagnosticSeverity::Warning
    );
}

#[cfg(test)]
mod widget_tests {
    use super::*;
    use nsh_testing::Headless;
    use open_deveco_core::{
        DiagnosticSeverity as Severity,
        plugin::vcs::{GitEditorInfo, GitLineChange},
    };
    use std::time::Duration;

    #[component]
    fn WidgetHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let content = (1..=24)
            .map(|line| {
                if line == 23 {
                    "needle value".to_owned()
                } else {
                    format!("line {line}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        store::seed_plugin_editor_arkts(&content);
        store::seed_active_diagnostics(vec![
            Diagnostic {
                file: "active.ets".into(),
                line: 6,
                column: 1,
                severity: Severity::Error,
                code: Some("oxc-parse".into()),
                message: "Parse error here".into(),
                range: None,
            },
            Diagnostic {
                file: "active.ets".into(),
                line: 12,
                column: 3,
                severity: Severity::Warning,
                code: Some("@arkui/foreach-key".into()),
                message: "Missing key".into(),
                range: None,
            },
            Diagnostic {
                file: "active.ets".into(),
                line: 16,
                column: 1,
                severity: Severity::Information,
                code: Some("spell:teh".into()),
                message: "Possible misspelling".into(),
                range: None,
            },
            Diagnostic {
                file: "active.ets".into(),
                line: 18,
                column: 2,
                severity: Severity::Hint,
                code: Some("hint".into()),
                message: "Weak hint".into(),
                range: None,
            },
        ]);
        store::set_editor_cursor_pos(20, 1);
        store::navigation::toggle_bookmark();
        store::set_editor_cursor_pos(1, 1);
        store::git::seed_editor_info(
            false,
            GitEditorInfo {
                changes: vec![GitLineChange {
                    start: 8,
                    added: 1,
                    removed: 1,
                    original: "old".into(),
                }],
                annotations: vec![],
            },
        );
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(text(|| {
                format!(
                    "Problems {} {:?}",
                    store::show_bottom_panel(),
                    store::active_bottom_tab()
                )
            }))
            .child(text(|| {
                format!(
                    "Settings {} {:?}",
                    store::show_settings_modal(),
                    store::settings_page()
                )
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn inspection_widget_and_overview_ruler_navigate_filter_and_hover() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<WidgetHarness>());
        config.environment.os = nsh_core::platform::Os::Linux;
        config.viewport = nsh_engine::Size::new(px(980.), px(620.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:inspection-widget")?;
        for id in [
            "id:inspection-widget-errors",
            "id:inspection-widget-warnings",
            "id:inspection-widget-weak-warnings",
            "id:inspection-widget-typos",
            "id:overview-ruler-error-6",
            "id:overview-ruler-warning-12",
            "id:overview-ruler-typo-16",
            "id:overview-ruler-weak-warning-18",
            "id:overview-ruler-bookmark-20",
            "id:overview-ruler-git-modified-9",
        ] {
            app.wait_for(id)?;
        }
        let bounds = app.screen().layout("id:inspection-widget")?.unwrap().bounds;
        assert!(bounds.size.height.0 >= 24.0, "widget hit area");

        app.press("id:overview-ruler-bookmark-20")?;
        app.wait_for("Cursor 20:1")?;
        app.press("id:overview-ruler-git-modified-9")?;
        app.wait_for("Cursor 9:1")?;
        app.hover("id:overview-ruler-error-6")?;
        app.wait_for("id:overview-ruler-tooltip")?;
        app.wait_for("Parse error here")?;

        app.press("id:overview-ruler-error-6")?;
        app.wait_for("Cursor 6:1")?;

        app.press_key("ctrl+f")?;
        app.type_text("id:find.query", "needle")?;
        app.wait_for("id:overview-ruler-search-23")?;
        app.press("id:overview-ruler-search-23")?;
        app.wait_for("Cursor 23:7")?;
        app.press("id:find.close")?;
        app.wait_for_gone("id:find.query", Duration::from_secs(1))?;

        app.press("id:inspection-widget")?;
        app.wait_for("id:inspection-widget-score")?;
        app.wait_for("Current file score: 66/100")?;
        for label in [
            "All Problems",
            "Syntax",
            "None",
            "Previous Problem",
            "Next Problem",
            "Show Problems",
            "Configure Current File Analysis...",
        ] {
            app.wait_for(label)?;
        }
        app.press("id:inspection-widget-level-syntax")?;
        app.wait_for_gone("id:overview-ruler-warning-12", Duration::from_secs(1))?;
        app.wait_for_gone("id:overview-ruler-typo-16", Duration::from_secs(1))?;
        app.wait_for_gone("id:inspection-widget-warnings", Duration::from_secs(1))?;
        app.wait_for("id:overview-ruler-error-6")?;
        app.wait_for("id:inspection-widget-errors")?;

        app.press("id:inspection-widget")?;
        app.press("id:inspection-widget-level-none")?;
        app.wait_for("id:inspection-widget-disabled")?;
        app.wait_for_gone("id:overview-ruler-error-6", Duration::from_secs(1))?;
        app.wait_for_gone("id:inspection-widget-errors", Duration::from_secs(1))?;

        app.press("id:inspection-widget")?;
        app.press("id:inspection-widget-level-all")?;
        app.wait_for("id:inspection-widget-errors")?;
        app.wait_for("id:overview-ruler-error-6")?;

        app.press("id:inspection-widget")?;
        app.press("id:inspection-widget-problems")?;
        app.wait_for("Problems true Problems")?;

        app.press("id:inspection-widget")?;
        app.press("id:inspection-widget-configure")?;
        app.wait_for("Settings true Inspections")
    }
}
