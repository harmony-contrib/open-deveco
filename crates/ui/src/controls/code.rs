//! Shared read-only code cards and diff previews. Language parsing stays in
//! NSH's editor workers; callers only provide display text.
use crate::{editor::CodeViewTypography, i18n::tr, services::app_services};
use nsh_base::{
    DiffLayout, diff_view, editor,
    editor::{EditorDecoration, EditorPosition, EditorRange},
    theme,
};
use nsh_core::prelude::*;

pub(crate) fn language_name(hint: &str) -> SharedString {
    let hint = hint.trim().to_ascii_lowercase();
    match hint.as_str() {
        "" | "txt" | "text" | "plaintext" => "plaintext".into(),
        "ets" | "arkts" => "arkts".into(),
        "ts" | "typescript" => "typescript".into(),
        "js" | "javascript" => "javascript".into(),
        "json" | "json5" => "json5".into(),
        "html" => "html".into(),
        "md" | "markdown" => "markdown".into(),
        "cpp" | "c++" => "cpp".into(),
        other => app_services()
            .syntax
            .language_for_path(std::path::Path::new(&format!("snippet.{other}")))
            .map(SharedString::from)
            .unwrap_or_else(|| SharedString::from(other.to_owned())),
    }
}

/// A syntax-highlighted, read-only code card backed by the shared editor renderer.
pub(crate) fn code_block(
    test_id: &'static str,
    code: impl Into<SharedString>,
    language: &'static str,
    max_lines: usize,
) -> AnyElement {
    let code: SharedString = code.into();
    let height = px(code.lines().count().clamp(1, max_lines.max(1)) as f32 * 18. + 16.);
    view()
        .w_full()
        .min_w(px(0.))
        .rounded(px(5.))
        .border_1()
        .border_color(|| theme().border)
        .overflow_hidden()
        .child(
            editor()
                .test_id(test_id)
                .accessibility_label(tr("kit.snippet"))
                .classes(crate::theme::editor_classes())
                .w_full()
                .h(height)
                .read_only(true)
                .line_numbers(false)
                .scroll_beyond_last_line(nsh_base::editor::EditorScrollBeyond::None)
                .language(Some(language_name(language)))
                .value(Some(code))
                .font_family(Some(SharedString::from("monospace")))
                .fixed_code_typography(12., 18.)
                .bg(|| crate::theme::role("editor-background"))
                .text_color(|| crate::theme::role("editor-foreground")),
        )
        .into_element()
}

/// Split or unified diff preview with theme-provided added/removed line tints.
pub(crate) fn diff_preview(
    test_id: &'static str,
    before: impl Into<SharedString>,
    after: impl Into<SharedString>,
    unified: bool,
    height: f32,
) -> AnyElement {
    let before: SharedString = before.into();
    let after: SharedString = after.into();
    diff_view()
        .classes(crate::theme::diff_classes())
        .test_id(test_id)
        .layout(if unified {
            DiffLayout::Unified
        } else {
            DiffLayout::Split
        })
        .soft_wrap(true)
        .inline(nsh_base::DiffInline::Word)
        .fixed_code_typography(13., 20.)
        .w_full()
        .min_w(px(0.))
        .h(px(height))
        .old_value(Some(before))
        .new_value(Some(after))
        .into_element()
}

/// Slice up to `context` logical lines on either side of a one-based line.
pub(crate) fn excerpt(content: &str, line1: u32, context: usize) -> (Vec<(u32, String)>, usize) {
    let rows: Vec<&str> = content.split('\n').collect();
    let target = (line1.saturating_sub(1) as usize).min(rows.len().saturating_sub(1));
    let start = target.saturating_sub(context);
    let end = (target + context + 1).min(rows.len());
    let lines = rows[start..end]
        .iter()
        .enumerate()
        .map(|(i, row)| {
            (
                (start + i + 1) as u32,
                row.trim_end_matches('\r').to_owned(),
            )
        })
        .collect();
    (lines, target - start)
}

/// Syntax-highlighted read-only snippet that marks its target line while
/// retaining the surrounding context for navigation previews.
pub(crate) fn snippet(
    test_id: &str,
    lines: &[(u32, String)],
    target: usize,
    path: &std::path::Path,
    max_lines: usize,
) -> AnyElement {
    let code: SharedString = lines
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n")
        .into();
    let target = target.min(lines.len().saturating_sub(1));
    let target_end = lines
        .get(target)
        .map(|(_, line)| line.encode_utf16().count() as u32)
        .unwrap_or(0);
    let height = px(lines.len().clamp(1, max_lines.max(1)) as f32 * 18. + 12.);
    let hint = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_owned();
    let language: SharedString = language_name(&hint);
    view()
        .w_full()
        .min_w(px(0.))
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .overflow_hidden()
        .child(
            editor()
                .test_id(test_id)
                .accessibility_label(tr("kit.snippet"))
                .classes(crate::theme::editor_classes())
                .w_full()
                .h(height)
                .read_only(true)
                .line_numbers(false)
                .scroll_beyond_last_line(nsh_base::editor::EditorScrollBeyond::None)
                .language(Some(language))
                .value(Some(code))
                .font_family(Some(SharedString::from("monospace")))
                .fixed_code_typography(12., 18.)
                .decorations(move || {
                    let mut decoration = EditorDecoration::default();
                    decoration.range = EditorRange::new(
                        EditorPosition::new(target as u32, 0),
                        EditorPosition::new(target as u32, target_end),
                    );
                    decoration.line_class = Some("bg-amber-500/20".into());
                    vec![decoration]
                })
                .bg(|| crate::theme::role("editor-background"))
                .text_color(|| crate::theme::role("editor-foreground")),
        )
        .into_element()
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut index = 0;
    while value >= 1024. && index < UNITS.len() - 1 {
        value /= 1024.;
        index += 1;
    }
    if index == 0 {
        format!("{bytes} {}", UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[index])
    }
}
