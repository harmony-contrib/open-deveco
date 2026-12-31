//! Shared rule reference renderer for Code Linter findings and Inspections settings.
use open_deveco_core::{DiagnosticSeverity, LintRuleDocumentation, PluginHighlight};

use crate::i18n::tr;
use crate::theme;
use nsh_core::prelude::*;

fn column() -> View {
    view().w_full().min_w(px(0.)).flex_col()
}

fn row() -> View {
    view().w_full().min_w(px(0.)).flex_row().items_center()
}

fn hint(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .w_full()
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
        .whitespace_normal()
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

fn code_block(code: &str, test_id: &str) -> View {
    let mut block = view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .p_2()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .overflow_hidden()
        .test_id(test_id);
    for line in code_lines(code) {
        let mut row = view()
            .w_full()
            .min_w(px(0.))
            .flex_row()
            .flex_wrap()
            .items_center()
            .flex_shrink_0()
            .min_h(px(16.));
        if line.is_empty() {
            row = row.child(text(" ").font_family("monospace").text_size(px(11.5)));
        }
        for (value, role) in line {
            row = row.child(
                text(value)
                    .font_family("monospace")
                    .text_size(px(11.5))
                    .whitespace_normal()
                    .text_color(move || color(crate::theme::role(role))),
            );
        }
        block = block.child(row);
    }
    block
}

pub(crate) fn severity_label(level: DiagnosticSeverity) -> &'static str {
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
                crate::store::set_status_custom(nsh_core::t!("code_linter.doc_opened").to_string());
            } else {
                crate::store::set_status_custom(format!(
                    "{} {url}",
                    nsh_core::t!("code_linter.doc_open_failed")
                ));
            }
        });
    });
}

/// Render one rule's catalog documentation. `prefix` namespaces the test ids so
/// the Code Linter panel and the Inspections settings pane can coexist.
pub(crate) fn rule_documentation(doc: LintRuleDocumentation, prefix: &'static str) -> View {
    let mut body = column()
        .p_2()
        .gap_1()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .test_id(&format!("{prefix}.rule-reference"));
    let fixable = doc.fixable;
    let severity = doc.default_severity;
    body = body
        .child(
            row()
                .w_full()
                .flex_wrap()
                .items_center()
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
                .text_color(|| theme().foreground)
                .whitespace_normal(),
        )
        .child(
            text(doc.description.clone())
                .w_full()
                .text_size(px(12.))
                .text_color(|| theme().foreground)
                .whitespace_normal(),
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
                .text_color(|| theme().foreground)
                .whitespace_normal(),
        )
        .child(
            text(tr("code_linter.configuration"))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
        .child(code_block(
            &doc.configuration,
            &format!("{prefix}.configuration"),
        ));
    for example in &doc.examples {
        let compliant = example.compliant;
        let key = if compliant {
            "code_linter.compliant"
        } else {
            "code_linter.noncompliant"
        };
        let id = if compliant {
            format!("{prefix}.example.compliant")
        } else {
            format!("{prefix}.example.noncompliant")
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
            .child(code_block(&example.code, &id));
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
                    crate::controls::secondary_button(tr("code_linter.open_docs"), move || {
                        open_documentation(target.clone())
                    })
                    .test_id(&format!("{prefix}.open_docs")),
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

/// Used by the Code Linter detail pane when a host has no catalog entry.
pub(crate) fn documentation_hint(key: &'static str) -> impl IntoElement {
    hint(key)
}
