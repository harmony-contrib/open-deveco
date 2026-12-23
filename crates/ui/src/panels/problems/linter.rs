//! Code Linter scans, filters and repairs a project-local snapshot.
mod setup;
use super::*;
use crate::{
    controls::{icon_menu, labeled_checkbox, menu_action, top_menu},
    store::inspection::linter::{self, Scope, results},
};
use nsh_base::{h_resizable, resizable_panel};
use open_deveco_core::{DiagnosticSeverity, LintFormat, LintRuleDocumentation, PluginHighlight};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum GroupBy {
    #[default]
    File,
    Rule,
    Category,
}

impl GroupBy {
    fn key(self) -> &'static str {
        match self {
            Self::File => "code_linter.group_file",
            Self::Rule => "code_linter.group_rule",
            Self::Category => "code_linter.group_category",
        }
    }
}

#[derive(Clone, PartialEq, Default)]
struct Options {
    hidden: [bool; 3],
    scene: Option<String>,
    rule_id: String,
    description: String,
    case_sensitive: bool,
    whole_word: bool,
    group: GroupBy,
    collapsed_groups: BTreeSet<String>,
}

fn column() -> View {
    view().w_full().min_w(px(0.)).flex_col()
}

fn hint(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .w_full()
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}

fn scene(row: &Diagnostic) -> &str {
    let code = row.code.as_deref().unwrap_or_default();
    if let Some((group, _)) = code.split_once('/') {
        return group;
    }
    if code.starts_with("arkui-") {
        "@arkui"
    } else if code.starts_with("arkts-") {
        "@arkts"
    } else {
        "—"
    }
}

fn index(row: &Diagnostic) -> usize {
    match row.severity {
        Severity::Error => 0,
        Severity::Warning => 1,
        _ => 2,
    }
}

impl Options {
    fn contains(&self, value: &str, query: &str) -> bool {
        if !self.whole_word {
            return value.contains(query);
        }
        let word = |c: char| c.is_alphanumeric() || c == '_';
        value.match_indices(query).any(|(i, _)| {
            !value[..i].ends_with(word) && !value[i + query.len()..].starts_with(word)
        })
    }

    fn matches_value(&self, value: &str, raw_query: &str) -> bool {
        if self.case_sensitive {
            self.contains(value, raw_query)
        } else {
            self.contains(&value.to_lowercase(), &raw_query.to_lowercase())
        }
    }

    fn is_filtered(&self, query: &str) -> bool {
        !query.trim().is_empty()
            || !self.rule_id.trim().is_empty()
            || !self.description.trim().is_empty()
            || self.scene.is_some()
            || self.hidden.iter().any(|&h| h)
    }

    fn matches(&self, d: &Diagnostic, query: &str) -> bool {
        if self.hidden[index(d)] || self.scene.as_ref().is_some_and(|s| s != scene(d)) {
            return false;
        }
        let query = query.trim();
        if !query.is_empty()
            && !matches_text(d, |s| self.matches_value(s, query))
            && !self.matches_value(&crate::i18n::diagnostic_message(d), query)
        {
            return false;
        }
        let rule_id = self.rule_id.trim();
        if !rule_id.is_empty()
            && !d
                .code
                .as_deref()
                .is_some_and(|code| self.matches_value(code, rule_id))
        {
            return false;
        }
        let desc = self.description.trim();
        if !desc.is_empty() {
            return self.matches_value(&d.message, desc)
                || self.matches_value(&crate::i18n::diagnostic_message(d), desc);
        }
        true
    }
}

fn report_menu() -> impl IntoElement {
    let enabled =
        || results().with(|r| !r.busy && r.items.as_ref().is_some_and(|rows| !rows.is_empty()));
    dynamic(move || {
        if !enabled() {
            return icon_button(Lucide::Download, tr("inspection.export"), || false, || {})
                .disabled(true)
                .into_element();
        }
        icon_menu(Lucide::Download, "inspection.export", 26.)
            .children(
                [
                    ("SARIF 2.1.0", Some(LintFormat::Sarif)),
                    ("HTML", Some(LintFormat::Html)),
                    ("Checkstyle XML", Some(LintFormat::Checkstyle)),
                    ("JUnit XML", Some(LintFormat::Junit)),
                    ("JSON", None),
                ]
                .into_iter()
                .map(|(name, format)| {
                    menu_action(name, move || linter::export(format)).into_element()
                }),
            )
            .into_element()
    })
}

fn action(icon: Lucide, key: &'static str, run: fn()) -> nsh_base::ButtonElement {
    icon_button(icon, tr(key), || false, run)
        .tooltip(crate::controls::hint_tooltip(tr(key)))
        .test_id(key)
}

fn scene_menu(options: Signal<Options>) -> impl IntoElement {
    dynamic(move || {
        let mut counts = BTreeMap::new();
        results().with(|r| {
            if let Some(rows) = &r.items {
                for d in rows.iter() {
                    *counts.entry(scene(d).to_owned()).or_insert(0usize) += 1;
                }
            }
        });
        let mut items = vec![
            menu_action(tr("inspection.all_scenes"), move || {
                options.update(|s| s.scene = None)
            })
            .into_element(),
        ];
        for (key, n) in counts {
            items.push(
                menu_action(format!("{key}  ({n})"), move || {
                    options.update(|s| s.scene = Some(key.clone()))
                })
                .into_element(),
            );
        }
        top_menu(
            move || {
                SharedString::from(format!(
                    "{}  ▾",
                    options
                        .with(|s| s.scene.clone())
                        .unwrap_or_else(|| nsh_core::t!("inspection.scene").to_string())
                ))
            },
            items,
        )
    })
}

fn group_menu(options: Signal<Options>) -> impl IntoElement {
    dynamic(move || {
        let items = [GroupBy::File, GroupBy::Rule, GroupBy::Category]
            .into_iter()
            .map(|group| {
                menu_action(tr(group.key()), move || {
                    options.update(|s| {
                        s.group = group;
                        s.collapsed_groups.clear();
                    })
                })
                .into_element()
            })
            .collect();
        view().test_id("linter.grouping").child(top_menu(
            move || {
                SharedString::from(format!(
                    "{}: {}",
                    nsh_core::t!("code_linter.group_by"),
                    nsh_core::t!(options.with(|s| s.group.key()))
                ))
            },
            items,
        ))
    })
}

fn bind_escape(field: ElementRef, on_escape: impl Fn() + 'static) {
    let focused = signal(false);
    let on_escape = std::rc::Rc::new(on_escape);
    field.on_focus_in(move || focused.set(true));
    field.on_focus_out(move || focused.set(false));
    effect(move || {
        if focused.get() {
            let on_escape = on_escape.clone();
            nsh_core::element::on_key_with(
                "escape",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| on_escape(),
            );
        }
    });
}

fn filters(
    filter: Signal<Filter>,
    options: Signal<Options>,
    search_ref: ElementRef,
    panel_ref: ElementRef,
) -> View {
    let rule_ref = element_ref();
    let desc_ref = element_ref();
    for field_ref in [search_ref, rule_ref, desc_ref] {
        bind_escape(field_ref, move || {
            filter.update(Filter::clear);
            options.set(Options::default());
            panel_ref.focus();
        });
    }
    let mut bar = row()
        .w_full()
        .flex_wrap()
        .px_2()
        .py_1()
        .gap_2()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text(move || {
                let total = results().with(|s| s.items.as_ref().map_or(0, |r| r.len()));
                let q = filter.with(|f| f.rule.clone());
                let opts = options.get();
                if opts.is_filtered(&q) {
                    let matched = results().with(|s| {
                        s.items
                            .as_ref()
                            .map_or(0, |r| r.iter().filter(|d| opts.matches(d, &q)).count())
                    });
                    format!("{}({matched}/{total}):", nsh_core::t!("inspection.defects"))
                } else {
                    format!("{}({total}):", nsh_core::t!("inspection.defects"))
                }
            })
            .text_size(px(12.))
            .text_color(|| theme().foreground),
        );
    for (i, key) in [
        "inspection.errors",
        "inspection.warnings",
        "inspection.suggestions",
    ]
    .into_iter()
    .enumerate()
    {
        bar = bar.child(labeled_checkbox(
            move || {
                format!(
                    "{}  {}",
                    nsh_core::t!(key),
                    results().with(|r| r
                        .items
                        .as_ref()
                        .map_or(0, |rs| rs.iter().filter(|d| index(d) == i).count()))
                )
                .into()
            },
            move || options.with(|o| !o.hidden[i]),
            move |on| options.update(|o| o.hidden[i] = !on),
        ));
    }
    let extra = signal(false);
    let compact = bar
        .child(scene_menu(options))
        .child(group_menu(options))
        .child(view().flex_1())
        .child(
            text_field()
                .element_ref(&search_ref)
                .w(px(184.))
                .h(px(26.))
                .placeholder(tr_string("inspection.search"))
                .value(move || filter.with(|f| f.rule.clone()))
                .on_change(move |s: &str| filter.update(|f| f.rule = s.to_owned()))
                .test_id("linter.search"),
        )
        .child(toggle(
            "W",
            "inspection.words",
            move || options.with(|o| o.whole_word),
            move || options.update(|o| o.whole_word = !o.whole_word),
        ))
        .child(toggle(
            "Cc",
            "inspection.case",
            move || options.with(|o| o.case_sensitive),
            move || options.update(|o| o.case_sensitive = !o.case_sensitive),
        ))
        .child(
            icon_button(
                Lucide::X,
                tr("inspection.clear"),
                || false,
                move || {
                    filter.update(Filter::clear);
                    options.set(Options::default());
                },
            )
            .test_id("linter.clear"),
        )
        .child(
            icon_button(
                Lucide::ListFilter,
                tr("code_linter.more_filters"),
                move || extra.get(),
                move || {
                    if extra.get_untracked() {
                        options.update(|o| {
                            o.rule_id.clear();
                            o.description.clear();
                        });
                    }
                    extra.update(|v| *v = !*v);
                },
            )
            .test_id("linter.more_filters"),
        );
    view()
        .flex_col()
        .w_full()
        .flex_shrink_0()
        .child(compact)
        .child(when(
            move || extra.get(),
            move || {
                row()
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .justify_end()
                    .child(
                        text_field()
                            .element_ref(&rule_ref)
                            .w(px(140.))
                            .h(px(26.))
                            .placeholder(tr_string("inspection.rule_id"))
                            .value(move || options.with(|o| o.rule_id.clone()))
                            .on_change(move |s: &str| options.update(|o| o.rule_id = s.to_owned()))
                            .test_id("linter.rule_id"),
                    )
                    .child(
                        text_field()
                            .element_ref(&desc_ref)
                            .w(px(148.))
                            .h(px(26.))
                            .placeholder(tr_string("inspection.description_filter"))
                            .value(move || options.with(|o| o.description.clone()))
                            .on_change(move |s: &str| {
                                options.update(|o| o.description = s.to_owned())
                            })
                            .test_id("linter.description_filter"),
                    )
            },
        ))
}

fn toggle(
    name: &'static str,
    key: &'static str,
    on: impl Fn() -> bool + 'static,
    tap: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .h(px(24.))
        .px_1()
        .rounded(px(4.))
        .items_center()
        .justify_center()
        .hover(|s| s.bg(|| theme().sidebar_accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .style_when(on, |s| s.bg(|| theme().accent))
        .cursor_pointer()
        .tooltip(crate::controls::hint_tooltip(tr(key)))
        .test_id(key)
        .on_press(tap)
        .child(
            text(name)
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
}

fn group_header(
    label: String,
    count: usize,
    closed: bool,
    mode: GroupBy,
    options: Signal<Options>,
    rows: crate::controls::rows::Rows,
    rank: usize,
) -> View {
    let toggle = label.clone();
    let title = if mode == GroupBy::Rule {
        linter::doc_for(&label)
            .map(|doc| doc.title)
            .unwrap_or_default()
    } else {
        String::new()
    };
    row().h(px(27.)).w_full().px_2().child(
        rows.group(rank, !closed, move || {
            options.update(|o| {
                if !o.collapsed_groups.remove(&toggle) {
                    o.collapsed_groups.insert(toggle.clone());
                }
            })
        })
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .flex_row()
        .gap_1p5()
        .items_center()
        .test_id("linter.group")
        .hover(|s| s.bg(|| theme().accent))
        .child(lucide_icon(
            if closed {
                Lucide::ChevronRight
            } else {
                Lucide::ChevronDown
            },
            13.,
            || color(theme().muted_foreground),
        ))
        .child(
            text(label)
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().foreground),
        )
        .child(
            text(title)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text(count.to_string())
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        ),
    )
}

fn findings(
    filter: Signal<Filter>,
    options: Signal<Options>,
    rows: crate::controls::rows::Rows,
) -> View {
    let r = results().get();
    let opts = options.get();
    let f = filter.get();
    let selection = Selection::new();
    let mut body = selection.area(view().w_full().flex_col().py_1());
    let visible: Vec<&Diagnostic> = r
        .items
        .as_deref()
        .map(|items| items.iter().filter(|d| opts.matches(d, &f.rule)).collect())
        .unwrap_or_default();
    if visible.is_empty() {
        let empty = r.items.as_ref().is_none_or(|items| items.is_empty());
        if empty && !r.busy && r.error.is_none() {
            return body
                .items_center()
                .pt_4()
                .gap_1()
                .child(
                    text(tr("inspection.none"))
                        .text_size(px(13.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    button()
                        .test_id("linter.start")
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .on_press(linter::full)
                        .child(
                            text(tr("inspection.start_full"))
                                .text_size(px(12.))
                                .text_color(crate::theme::link),
                        ),
                )
                .child(
                    text(tr("inspection.start"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                );
        }
        let key = if r.busy {
            "inspection.running"
        } else {
            "inspection.empty"
        };
        let failed = r.error.is_some();
        let filtered = !r.busy && !failed && opts.is_filtered(&f.rule);
        return body
            .items_center()
            .pt_4()
            .gap_1()
            .child(
                text(r.error.unwrap_or_else(|| nsh_core::t!(key).to_string()))
                    .text_size(px(13.))
                    .text_color(move || {
                        if failed {
                            theme().destructive
                        } else {
                            theme().muted_foreground
                        }
                    }),
            )
            .child(when(
                move || filtered,
                move || {
                    button()
                        .test_id("linter.clear_empty")
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .on_press(move || {
                            filter.update(Filter::clear);
                            options.set(Options::default());
                        })
                        .child(
                            text(tr("inspection.clear"))
                                .text_size(px(12.))
                                .text_color(crate::theme::link),
                        )
                },
            ));
    }
    let mut rank = 0;
    match opts.group {
        GroupBy::File => {
            let mut groups: BTreeMap<&PathBuf, Vec<&Diagnostic>> = BTreeMap::new();
            for d in visible {
                groups.entry(&d.file).or_default().push(d);
            }
            for (file, group) in groups {
                let closed = f.collapsed.contains(file);
                body = body.child(file_header(
                    file.clone(),
                    group.len(),
                    closed,
                    filter,
                    rows,
                    rank,
                    false,
                ));
                rank += 1;
                if !closed {
                    for d in group {
                        let at = rank;
                        rank += 1;
                        body = body.child(issue(d, rows.leaf(move || at, 1), true, selection));
                    }
                }
            }
        }
        GroupBy::Rule | GroupBy::Category => {
            let mut groups: BTreeMap<String, Vec<&Diagnostic>> = BTreeMap::new();
            for d in visible {
                let key = match opts.group {
                    GroupBy::Rule => d.code.clone().unwrap_or_else(|| scene(d).to_owned()),
                    GroupBy::Category => scene(d).to_owned(),
                    GroupBy::File => unreachable!(),
                };
                groups.entry(key).or_default().push(d);
            }
            for (key, group) in groups {
                let closed = opts.collapsed_groups.contains(&key);
                body = body.child(group_header(
                    key,
                    group.len(),
                    closed,
                    opts.group,
                    options,
                    rows,
                    rank,
                ));
                rank += 1;
                if !closed {
                    for d in group {
                        let at = rank;
                        rank += 1;
                        body = body.child(issue(d, rows.leaf(move || at, 1), true, selection));
                    }
                }
            }
        }
    }
    body
}

fn scope_role(scope: &str) -> &'static str {
    let head = scope.split('.').next().unwrap_or(scope);
    match head {
        "keyword" => "syntax-keyword",
        "operator" => "syntax-operator",
        "string" => "syntax-string",
        "number" | "constant" => "syntax-number",
        "comment" => "syntax-comment",
        "attribute" | "property" | "tag" => "syntax-attribute",
        "type" | "builtin" | "constructor" => "syntax-type",
        "function" | "method" | "title" => "syntax-title",
        _ => "editor-foreground",
    }
}

type HighlightCache = std::cell::RefCell<
    std::collections::HashMap<String, Vec<(std::ops::Range<usize>, &'static str)>>,
>;

thread_local! {
    static HIGHLIGHTS: HighlightCache = std::cell::RefCell::new(std::collections::HashMap::new());
}

fn highlight_spans(code: &str) -> Vec<(std::ops::Range<usize>, &'static str)> {
    HIGHLIGHTS.with(|cache| {
        if let Some(spans) = cache.borrow().get(code) {
            return spans.clone();
        }
        let mut spans: Vec<_> = crate::services::app_services()
            .syntax
            .highlight("arkts", code)
            .unwrap_or_default()
            .into_iter()
            .filter(|h| {
                h.range.end <= code.len()
                    && code.is_char_boundary(h.range.start)
                    && code.is_char_boundary(h.range.end)
            })
            .map(|PluginHighlight { range, scope }| (range, scope_role(&scope)))
            .collect();
        spans.sort_by_key(|(range, _)| range.start);
        cache.borrow_mut().insert(code.to_owned(), spans.clone());
        spans
    })
}

fn code_lines(code: &str) -> Vec<Vec<(String, &'static str)>> {
    let spans = highlight_spans(code);
    let mut lines: Vec<Vec<(String, &'static str)>> = vec![Vec::new()];
    let mut span_index = 0;
    for (offset, ch) in code.char_indices() {
        let end = offset + ch.len_utf8();
        while span_index < spans.len() && spans[span_index].0.end <= offset {
            span_index += 1;
        }
        let role = spans
            .get(span_index)
            .filter(|(range, _)| range.start <= offset && end <= range.end)
            .map_or("editor-foreground", |(_, role)| *role);
        if ch == '\n' {
            lines.push(Vec::new());
            continue;
        }
        let line = lines.last_mut().expect("line exists");
        if let Some((text, last)) = line.last_mut()
            && *last == role
        {
            text.push(ch);
        } else {
            line.push((ch.to_string(), role));
        }
    }
    lines
}

fn code_block(code: &str, test_id: &'static str) -> View {
    let mut block = view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .p_2()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .test_id(test_id);
    for line in code_lines(code) {
        let mut row = view()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .min_h(px(16.));
        if line.is_empty() {
            row = row.child(text(" ").font_family("monospace").text_size(px(11.5)));
        }
        for (value, role) in line {
            row = row.child(
                text(value)
                    .flex_shrink_0()
                    .font_family("monospace")
                    .text_size(px(11.5))
                    .text_color(move || color(crate::theme::role(role))),
            );
        }
        block = block.child(row);
    }
    block
}

fn severity_label(level: DiagnosticSeverity) -> &'static str {
    match level {
        DiagnosticSeverity::Error => "interaction.error",
        DiagnosticSeverity::Warning => "interaction.warning",
        DiagnosticSeverity::Information => "interaction.info",
        DiagnosticSeverity::Hint => "settings.inspection_hint",
    }
}

fn open_documentation(url: String) {
    let result = nsh_core::element::open_url(url.clone());
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            if result.await {
                store::set_status_custom(nsh_core::t!("code_linter.doc_opened").to_string());
            } else {
                store::set_status_custom(format!(
                    "{} {url}",
                    nsh_core::t!("code_linter.doc_open_failed")
                ));
            }
        });
    });
}

fn rule_documentation(doc: LintRuleDocumentation) -> View {
    let mut body = column()
        .p_2()
        .gap_1()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .test_id("linter.rule-reference");
    let fixable = doc.fixable;
    let severity = doc.default_severity;
    body = body
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap_1()
                .child(
                    text(doc.code.clone())
                        .font_family("monospace")
                        .text_size(px(11.5))
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(tr(severity_label(doc.default_severity)))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || match severity {
                            DiagnosticSeverity::Error => theme().destructive,
                            DiagnosticSeverity::Warning => crate::theme::warning(),
                            DiagnosticSeverity::Information => crate::theme::link(),
                            DiagnosticSeverity::Hint => theme().muted_foreground,
                        }),
                )
                .child(
                    text(doc.group.clone())
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(when(
                    move || fixable,
                    || {
                        text(tr("code_linter.auto_fixable"))
                            .text_size(px(11.))
                            .text_color(crate::theme::success)
                    },
                )),
        )
        .child(
            text(doc.title.clone())
                .w_full()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            text(doc.description.clone())
                .w_full()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .child(
            text(tr("code_linter.guidance"))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text(doc.guidance.clone())
                .w_full()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .child(
            text(tr("code_linter.configuration"))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
        .child(code_block(&doc.configuration, "linter.configuration"));
    for example in &doc.examples {
        let compliant = example.compliant;
        let key = if compliant {
            "code_linter.compliant"
        } else {
            "code_linter.noncompliant"
        };
        let id = if compliant {
            "linter.example.compliant"
        } else {
            "linter.example.noncompliant"
        };
        body = body
            .child(
                text(tr(key))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || {
                        if compliant {
                            crate::theme::success()
                        } else {
                            theme().destructive
                        }
                    }),
            )
            .child(code_block(&example.code, id));
    }
    if let Some(url) = doc.documentation_url.clone() {
        let target = url.clone();
        body = body.child(
            row()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    secondary_button(tr("code_linter.open_docs"), move || {
                        open_documentation(target.clone())
                    })
                    .test_id("linter.open_docs"),
                )
                .child(
                    text(url)
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    } else {
        body = body.child(hint("code_linter.docs_unavailable"));
    }
    body
}

fn documentation(d: &Diagnostic) -> View {
    let code = d.code.clone().unwrap_or_default();
    let docs = linter::docs().get();
    let doc = docs
        .items
        .iter()
        .find(|doc| doc.matches_code(&code))
        .cloned();
    let mut body = column().w_full().pt_2().gap_1().child(
        text(tr("code_linter.rule_reference"))
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().foreground),
    );
    if let Some(doc) = doc {
        body = body.child(rule_documentation(doc));
    } else if docs.loading {
        body = body.child(hint("code_linter.docs_loading"));
    } else if let Some(error) = docs.error.clone() {
        body = body.child(
            text(error)
                .w_full()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    } else {
        body = body.child(hint("code_linter.docs_unavailable"));
    }
    body
}

fn description() -> View {
    let selection = Selection::new();
    let mut body = selection.area(view().w_full().flex_col().p_3().gap_2());
    if let Some(d) = linter::selection().with(|s| s.0.clone()) {
        let localized = crate::i18n::diagnostic_message(&d);
        let severity = d.severity;
        let message = format!(
            "{}:{}:{}  {}",
            d.file.display(),
            d.line,
            d.column,
            localized
        );
        if linter::editable() && inspection::fixable(&d.file) {
            let current = d.clone();
            let path = d.file.clone();
            let range = d.range.unwrap_or_else(|| {
                let p = open_deveco_core::TextPosition {
                    line: d.line.saturating_sub(1),
                    column: d.column.saturating_sub(1),
                };
                open_deveco_core::TextRange { start: p, end: p }
            });
            body = body.child(
                row()
                    .flex_wrap()
                    .child(
                        secondary_button(tr("code_linter.quick"), move || {
                            store::open_tab_by_path(&path);
                            if store::active_file_snapshot().is_some_and(|(p, _)| p == path) {
                                store::request_code_actions(range);
                            }
                        })
                        .test_id("linter.quick"),
                    )
                    .child(
                        secondary_button(tr("code_linter.fix_one"), move || {
                            linter::fix(vec![current.clone()])
                        })
                        .test_id("linter.fix_one"),
                    ),
            );
        }
        let ai_target = d.clone();
        let ai_unavailable = d.file.as_os_str().is_empty();
        body = body
            .on_context_menu(
                selection.menu("context.copy_message_location", move || message.clone()),
            )
            .child(
                row().child(
                    secondary_button(tr("ai.fix_action"), move || {
                        store::ai::fix(ai_target.clone())
                    })
                    .test_id("linter.ai_fix")
                    .disabled(move || ai_unavailable),
                ),
            )
            .child(
                text(d.code.clone().unwrap_or_default())
                    .font_family("monospace")
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            )
            .child(
                text(localized)
                    .test_id("linter.details")
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
            )
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .child(
                        text(tr(severity_label(severity)))
                            .text_size(px(11.))
                            .text_color(move || match severity {
                                DiagnosticSeverity::Error => theme().destructive,
                                DiagnosticSeverity::Warning => crate::theme::warning(),
                                DiagnosticSeverity::Information => crate::theme::link(),
                                DiagnosticSeverity::Hint => theme().muted_foreground,
                            }),
                    )
                    .child(
                        text(format!(
                            "{}:{}:{}",
                            d.file
                                .strip_prefix(untracked(store::current_project_root))
                                .unwrap_or(&d.file)
                                .display(),
                            d.line,
                            d.column
                        ))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                    ),
            )
            .child(documentation(&d));
    } else {
        body = body.child(hint("code_linter.select_hint"));
    }
    body
}

pub(crate) fn panel() -> impl IntoElement {
    let rows = crate::controls::rows::Rows::new();
    let filter = signal(Filter::default());
    let opts = signal(Options::default());
    let panel_ref = element_ref();
    let search_ref = element_ref();
    let panel_focused = signal(false);
    panel_ref.on_focus_in(move || panel_focused.set(true));
    panel_ref.on_focus_out(move || panel_focused.set(false));
    effect(move || {
        if panel_focused.get() && !linter::setup().with(|s| s.open) {
            nsh_core::element::on_key_with(
                "mod+f",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| search_ref.focus(),
            );
        }
    });
    effect(move || {
        let rows = results().with(|r| r.items.clone());
        if let Some(rows) = rows
            && opts.with_untracked(|o| {
                o.scene
                    .as_deref()
                    .is_some_and(|key| !rows.iter().any(|row| scene(row) == key))
            })
        {
            opts.update(|o| o.scene = None);
        }
    });
    effect(move || {
        let opts = opts.get();
        let filter = filter.get();
        if linter::selection().with_untracked(|s| {
            s.0.as_ref()
                .is_some_and(|row| !opts.matches(row, &filter.rule))
        }) {
            linter::selection().set(linter::Selection::default());
        }
    });
    let preflight = computed(|| linter::setup().with(|s| s.open));
    view()
        .element_ref(&panel_ref)
        .focusable(true)
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .child(when(move || preflight.get(), setup::view_setup))
        .child(when(
            move || !preflight.get(),
            move || report_view(rows, filter, opts, panel_ref, search_ref),
        ))
}

fn fix_visible(filter: Signal<Filter>, opts: Signal<Options>) -> impl IntoElement {
    icon_button(
        Lucide::ListChecks,
        tr("code_linter.fix_visible"),
        || false,
        move || {
            let opts = opts.get_untracked();
            let filter = filter.get_untracked();
            let rows = results().with_untracked(|s| {
                s.items
                    .iter()
                    .flat_map(|v| v.iter())
                    .filter(|d| opts.matches(d, &filter.rule))
                    .cloned()
                    .collect()
            });
            linter::fix(rows)
        },
    )
    .tooltip(crate::controls::hint_tooltip(tr("code_linter.fix_visible")))
    .disabled(move || {
        if !linter::editable() {
            return true;
        }
        let opts = opts.get();
        let filter = filter.get();
        !results().with(|s| {
            s.items
                .iter()
                .flat_map(|v| v.iter())
                .any(|d| inspection::fixable(&d.file) && opts.matches(d, &filter.rule))
        })
    })
    .test_id("linter.fix_visible")
}

fn report_view(
    rows: crate::controls::rows::Rows,
    filter: Signal<Filter>,
    opts: Signal<Options>,
    panel_ref: ElementRef,
    search_ref: ElementRef,
) -> impl IntoElement {
    let busy = || results().with(|s| s.busy);
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .child(
            crate::panels::panel_toolbar()
                .child(
                    row()
                        .child(crate::panels::panel_title(store::BottomTab::CodeLinter))
                        .child(
                            text(|| {
                                results().with(|r| {
                                    let mut title = match &r.scope {
                                        Scope::Full => nsh_core::t!("inspection.full").to_string(),
                                        Scope::Incremental => {
                                            nsh_core::t!("inspection.incremental").to_string()
                                        }
                                        Scope::Sarif(path) => path
                                            .file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .into_owned(),
                                    };
                                    if let Some(path) = &r.plan.under {
                                        title.push_str(" · ");
                                        title.push_str(
                                            &path.file_name().unwrap_or_default().to_string_lossy(),
                                        );
                                    }
                                    if !r.plan.groups.is_empty() {
                                        title.push_str(&format!(
                                            " · {} ({})",
                                            nsh_core::t!("code_linter.groups"),
                                            r.plan.groups.len()
                                        ));
                                    }
                                    title
                                })
                            })
                            .text_size(px(12.))
                            .truncate()
                            .max_w(px(240.))
                            .text_color(|| theme().muted_foreground),
                        ),
                )
                .child(
                    row()
                        .child(action(Lucide::Play, "inspection.full", linter::full).disabled(busy))
                        .child(
                            action(
                                Lucide::GitBranch,
                                "inspection.incremental",
                                linter::incremental,
                            )
                            .disabled(move || busy() || !linter::git_available()),
                        )
                        .child(
                            action(Lucide::Settings, "inspection.generate", linter::generate)
                                .disabled(busy),
                        )
                        .child(
                            action(Lucide::Upload, "inspection.import", linter::import)
                                .disabled(busy),
                        )
                        .child(crate::panels::hide_tool()),
                ),
        )
        .child(filters(filter, opts, search_ref, panel_ref))
        .child(
            view()
                .flex_row()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(
                    scroll()
                        .test_id("linter.actions")
                        .flex_shrink_0()
                        .h_full()
                        .min_h(px(0.))
                        .w(px(30.))
                        .child(
                            view()
                                .flex_col()
                                .flex_shrink_0()
                                .items_center()
                                .w_full()
                                .py_1()
                                .gap_1()
                                .border_r_1()
                                .border_color(|| theme().border)
                                .child(
                                    action(Lucide::Square, "inspection.stop", linter::stop)
                                        .disabled(move || !busy()),
                                )
                                .child(
                                    action(Lucide::RefreshCw, "inspection.rerun", linter::rerun)
                                        .disabled(busy),
                                )
                                .child(
                                    icon_button(
                                        Lucide::ChevronsUpDown,
                                        tr("inspection.expand"),
                                        || false,
                                        move || filter.update(|f| f.collapsed.clear()),
                                    )
                                    .tooltip(
                                        crate::controls::hint_tooltip(tr("inspection.expand")),
                                    ),
                                )
                                .child(
                                    icon_button(
                                        Lucide::ChevronsDownUp,
                                        tr("inspection.collapse"),
                                        || false,
                                        move || {
                                            filter.update(|f| {
                                                f.collapsed = results().with(|s| {
                                                    s.items
                                                        .iter()
                                                        .flat_map(|v| {
                                                            v.iter().map(|d| d.file.clone())
                                                        })
                                                        .collect()
                                                })
                                            })
                                        },
                                    )
                                    .tooltip(
                                        crate::controls::hint_tooltip(tr("inspection.collapse")),
                                    ),
                                )
                                .child(fix_visible(filter, opts))
                                .child(when(
                                    || {
                                        !results().with(|s| matches!(s.scope, Scope::Sarif(_)))
                                            && store::can_undo_plugin_workspace_edit()
                                    },
                                    move || {
                                        action(Lucide::Undo2, "inspection.undo", linter::undo)
                                            .disabled(busy)
                                    },
                                ))
                                .child(
                                    view()
                                        .test_id("linter.export")
                                        .flex_shrink_0()
                                        .child(report_menu()),
                                ),
                        ),
                )
                .child(
                    view().flex_1().min_w(px(0.)).h_full().child(
                        h_resizable()
                            .handle_class(
                                "bg-border group-hover:bg-primary group-active:bg-primary",
                            )
                            .child(
                                resizable_panel()
                                    .size(Some(px(488.)))
                                    .min_size(px(175.))
                                    .child(
                                        scroll()
                                            .size_full()
                                            .child(dynamic(move || findings(filter, opts, rows))),
                                    ),
                            )
                            .child(
                                resizable_panel()
                                    .size(Some(px(312.)))
                                    .min_size(px(150.))
                                    .child(description_pane()),
                            ),
                    ),
                ),
        )
}

fn description_pane() -> impl IntoElement {
    view()
        .flex_col()
        .size_full()
        .min_w(px(0.))
        .child(
            text(tr("inspection.description"))
                .px_2()
                .py_2()
                .text_size(px(12.5))
                .text_color(|| theme().foreground)
                .border_b_1()
                .border_color(|| theme().border),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(dynamic(description)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;

    #[component]
    fn LinterPanel() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        panel()
    }

    #[component]
    fn LocalizedLinter() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::ZhCn);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let d = Diagnostic {
            file: "active.ets".into(),
            line: 1,
            column: 1,
            severity: Severity::Warning,
            code: Some("@i18n/translation-not-provided".into()),
            message: "Translation not provided · en_US".into(),
            range: None,
        };
        results().set(linter::Results {
            items: Some(std::sync::Arc::new(vec![d.clone()])),
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("rescan")
                    .child(text("Replace results"))
                    .on_press(move || {
                        results().set(linter::Results {
                            items: Some(std::sync::Arc::new(vec![Diagnostic {
                                code: Some("@arkui/foreach-key".into()),
                                message: "Use a key".into(),
                                ..d.clone()
                            }])),
                            ..Default::default()
                        });
                    }),
            )
            .child(view().flex_1().w_full().min_h(px(0.)).child(panel()))
    }

    #[test]
    fn selection_uses_visible_translation_and_new_results_release_a_missing_scene()
    -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LocalizedLinter>());
        config.viewport = nsh_engine::Size::new(px(1100.), px(320.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("缺少翻译 · en_US")?;
        app.type_text("id:linter.search", "缺少翻译")?;
        assert_eq!(app.screen().count("id:assistant-fix-problem")?, 1);
        app.press("id:inspection.problem")?;
        app.wait_for("id:linter.details")?;
        app.wait_for("id:linter.ai_fix")?;
        assert!(app.screen().selected("id:inspection.problem")?);
        assert_eq!(app.screen().count("text:缺少翻译 · en_US")?, 2);
        app.press("id:inspection.group")?;
        app.press("id:linter.clear")?;
        assert_eq!(app.screen().count("id:inspection.problem")?, 0);
        app.press("id:inspection.group")?;
        app.type_text("id:linter.search", "translation not provided")?;
        app.wait_for("id:inspection.problem")?;
        app.press("id:linter.clear")?;
        app.press("按场景筛选  ▾")?;
        app.press("@i18n  (1)")?;
        app.wait_for("@i18n  ▾")?;
        app.wait_for_gone("@i18n  (1)", std::time::Duration::from_secs(1))?;
        app.press("id:rescan")?;
        app.wait_for("Use a key")?;
        app.wait_for("按场景筛选  ▾")
    }

    #[test]
    fn short_linter_panel_scrolls_to_the_export_menu() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LinterPanel>());
        config.viewport = nsh_engine::Size::new(px(1100.), px(172.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:linter.actions")?;
        app.wait_for("No defects.")?;
        assert!(app.screen().enabled("id:linter.start")?);
        let rail = app.screen().layout("id:linter.actions")?.unwrap().bounds;
        let button = app.screen().layout("id:linter.export")?.unwrap().bounds;
        assert!(button.bottom() > rail.bottom());
        app.scroll("id:linter.actions", px(500.))?;
        let after = app.screen().layout("id:linter.export")?.unwrap();
        assert!(!after.hidden && !after.clipped);
        assert!(after.bounds.bottom() <= rail.bottom());
        Ok(())
    }

    #[test]
    fn description_divider_moves_independently_of_search() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LinterPanel>());
        config.viewport = nsh_engine::Size::new(px(940.), px(280.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("role:adjustable")?;
        let search = app.screen().layout("id:linter.search")?.unwrap().bounds;
        let before = app.screen().layout("role:adjustable")?.unwrap().bounds;
        app.drag(
            "role:adjustable",
            nsh_core::geometry::point(px(-54.), px(0.)),
            Default::default(),
        )?;
        let after = app.screen().layout("role:adjustable")?.unwrap().bounds;
        assert!(after.origin.x < before.origin.x);
        assert_eq!(
            app.screen().layout("id:linter.search")?.unwrap().bounds,
            search
        );
        Ok(())
    }

    #[component]
    fn RuleDocHarness() -> impl IntoElement {
        use open_deveco_core::LintRuleExample;
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let d = Diagnostic {
            file: "active.ets".into(),
            line: 4,
            column: 5,
            severity: Severity::Warning,
            code: Some("@performance/prefer-array-literal".into()),
            message: "Prefer an empty array literal.".into(),
            range: None,
        };
        results().set(linter::Results {
            items: Some(std::sync::Arc::new(vec![d])),
            ..Default::default()
        });
        linter::docs().set(linter::RuleDocs {
            loading: false,
            loaded: true,
            error: None,
            items: vec![LintRuleDocumentation {
                code: "@performance/prefer-array-literal".into(),
                title: "Prefer array literal".into(),
                group: "Performance".into(),
                default_severity: DiagnosticSeverity::Warning,
                description: "Allocation through new Array is less clear than a literal.".into(),
                guidance: "Use an empty array literal.".into(),
                configuration: "rules: {\n  '@performance/prefer-array-literal': 'warn',\n}".into(),
                aliases: vec![],
                documentation_url: Some("https://example.invalid/rule".into()),
                examples: vec![
                    LintRuleExample {
                        compliant: false,
                        code: "const items = new Array<string>();".into(),
                    },
                    LintRuleExample {
                        compliant: true,
                        code: "const items: string[] = [];".into(),
                    },
                ],
                fixable: true,
            }],
        });
        panel()
    }

    #[test]
    fn selecting_a_finding_shows_rule_reference_examples_and_docs_link() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RuleDocHarness>());
        config.viewport = nsh_engine::Size::new(px(1200.), px(560.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:inspection.problem")?;
        app.press("id:inspection.problem")?;
        app.wait_for("id:linter.rule-reference")?;
        app.wait_for("Prefer array literal")?;
        app.wait_for("Allocation through new Array is less clear than a literal.")?;
        app.wait_for("Fix guidance")?;
        app.wait_for("Configuration")?;
        app.wait_for("id:linter.configuration")?;
        app.wait_for("Noncompliant")?;
        app.wait_for("Compliant")?;
        app.wait_for("id:linter.example.noncompliant")?;
        app.wait_for("id:linter.example.compliant")?;
        app.wait_for("Auto-fix available")?;
        app.wait_for("id:linter.open_docs")?;
        Ok(())
    }

    #[component]
    fn MissingDocHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        results().set(linter::Results {
            items: Some(std::sync::Arc::new(vec![Diagnostic {
                file: "active.ets".into(),
                line: 1,
                column: 1,
                severity: Severity::Error,
                code: Some("@security/unknown-rule".into()),
                message: "Unknown rule finding".into(),
                range: None,
            }])),
            ..Default::default()
        });
        linter::docs().set(linter::RuleDocs {
            loading: false,
            loaded: true,
            error: None,
            items: vec![],
        });
        panel()
    }

    #[test]
    fn unavailable_rule_docs_show_a_safe_state_without_a_dead_link() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MissingDocHarness>());
        config.viewport = nsh_engine::Size::new(px(1200.), px(520.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:inspection.problem")?;
        app.press("id:inspection.problem")?;
        app.wait_for("Rule documentation is unavailable for this rule.")?;
        assert_eq!(app.screen().count("id:linter.open_docs")?, 0);
        Ok(())
    }

    #[component]
    fn JointFilterHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let make = |file: &str, line: u32, code: &str, message: &str| Diagnostic {
            file: file.into(),
            line,
            column: 1,
            severity: Severity::Warning,
            code: Some(code.into()),
            message: message.into(),
            range: None,
        };
        results().set(linter::Results {
            items: Some(std::sync::Arc::new(vec![
                make("a.ets", 1, "@security/no-eval", "Avoid dynamic execution"),
                make(
                    "b.ets",
                    2,
                    "@security/no-new-func",
                    "Avoid dynamic execution",
                ),
                make("c.ets", 3, "@security/no-eval", "Legacy eval call"),
            ])),
            ..Default::default()
        });
        panel()
    }

    #[test]
    fn findings_group_by_rule_and_category() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<JointFilterHarness>());
        config.viewport = nsh_engine::Size::new(px(1200.), px(340.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Defects(3):")?;
        assert_eq!(app.screen().count("id:inspection.group")?, 3);
        app.press("Group by: By file")?;
        app.press("By rule")?;
        app.wait_for("Group by: By rule")?;
        assert_eq!(app.screen().count("id:linter.group")?, 2);
        app.press("Group by: By rule")?;
        app.press("By category")?;
        app.wait_for("Group by: By category")?;
        assert_eq!(app.screen().count("id:linter.group")?, 1);
        Ok(())
    }

    #[test]
    fn joint_rule_id_and_description_filters_empty_feedback_and_escape() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<JointFilterHarness>());
        config.viewport = nsh_engine::Size::new(px(1200.), px(340.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Defects(3):")?;

        assert_eq!(app.screen().count("id:linter.rule_id")?, 0);
        app.press("id:linter.more_filters")?;
        app.wait_for("id:linter.description_filter")?;
        // Same description, different rules: joint filter isolates exact rule.
        app.type_text("id:linter.description_filter", "dynamic execution")?;
        app.wait_for("Defects(2/3):")?;
        app.type_text("id:linter.rule_id", "no-new-func")?;
        app.wait_for("Defects(1/3):")?;
        app.wait_for("b.ets")?;

        // Escape clears filters and restores all 3 defects (and jump targets).
        app.press_key("escape")?;
        app.wait_for("Defects(3):")?;

        // Same rule across multiple files.
        app.type_text("id:linter.rule_id", "no-eval")?;
        app.wait_for("Defects(2/3):")?;
        app.wait_for("a.ets")?;
        app.wait_for("c.ets")?;

        // Empty match displays feedback + Clear Filters action.
        app.type_text("id:linter.description_filter", "nonexistent phrase")?;
        app.wait_for("No problems match the filters")?;
        app.wait_for("id:linter.clear_empty")?;
        app.press("id:linter.clear_empty")?;
        app.wait_for("Defects(3):")?;
        app.wait_for("a.ets")?;
        app.wait_for("b.ets")?;
        app.wait_for("c.ets")?;
        Ok(())
    }
}
