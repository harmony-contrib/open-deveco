//! Caret queries are independent of document lenses. Each editor owns a
//! debounced lane and only the current snapshot may change its decorations.
use super::{requests::Query, *};
use crate::controls::button;
use crate::plugins::EditorTarget;
use nsh_base::{
    editor::{
        EditorBlock, EditorDecoration, EditorOverviewRulerLane, EditorOverviewRulerMark,
        EditorPosition, EditorRange,
    },
    theme,
};
use open_deveco_core::{
    CodeLens, DocumentHighlight, HighlightKind, LensAction, LinkedEditingRanges, TextPosition,
    TextRange,
};
use std::collections::BTreeMap;

mod linked;

#[derive(Clone, Default)]
struct Cursors(std::collections::HashMap<GroupId, TextPosition>);
#[derive(Clone, Default)]
struct Highlights(std::collections::HashMap<GroupId, Vec<DocumentHighlight>>);
#[derive(Clone, Default)]
struct Rows {
    revision: u64,
    lines: BTreeMap<u32, Vec<CodeLens>>,
}
#[derive(Clone, Default)]
struct Lenses(std::collections::HashMap<GroupId, Rows>);

pub(crate) fn moved(split: impl Into<GroupId>, pos: EditorPosition) {
    let group = split.into();
    let next = TextPosition {
        line: pos.line,
        column: pos.column,
    };
    let state = crate::projects::local::<Cursors>();
    if state.with_untracked(|c| c.0.get(&group).copied() != Some(next)) {
        state.update(|c| {
            c.0.insert(group, next);
        });
    }
}

fn target(split: impl Into<GroupId>) -> EditorTarget {
    EditorTarget::from_group(split.into())
}

fn document(split: impl Into<GroupId>) -> Option<(PathBuf, SharedString)> {
    let group = split.into();
    let file = plugin_file(pane_file_index(group)?)?;
    let text = file
        .content
        .filter(|t| !t.is_empty() && t.len() <= 1024 * 1024)?;
    if file.language == LanguageId::PlainText {
        return None;
    }
    Some((file.full_path, text))
}

pub(crate) fn watch(split: impl Into<GroupId>) {
    let group = split.into();
    let docs = computed(move || (crate::plugins::catalog().generation, document(group)));
    let previous_generation = std::cell::Cell::new(None);
    let cursor = computed(move || {
        crate::projects::local::<Cursors>().with(|c| c.0.get(&group).copied().unwrap_or_default())
    });
    let lens_query = if group.is_primary() {
        Query::LensesPrimary
    } else {
        Query::LensesSplit
    };
    let caret_query = if group.is_primary() {
        Query::VisionPrimary
    } else {
        Query::VisionSplit
    };
    effect(move || {
        let (generation, doc) = docs.get();
        untracked(|| {
            lens_query.cancel();
            let same = previous_generation.replace(Some(generation)) == Some(generation);
            linked::invalidate(group, doc.as_ref().filter(|_| same));
            let publish = move |lines| {
                crate::projects::local::<Lenses>().update(|state| {
                    let r = state.0.entry(group).or_default();
                    r.revision = r.revision.wrapping_add(1);
                    r.lines = lines;
                });
            };
            publish(BTreeMap::new());
            let Some((path, text)) = doc else { return };
            let lsp = app_services().lsp;
            lens_query.schedule(
                move |_, _| {
                    let lenses = lsp.code_lenses(&path, &text).map_err(|e| e.to_string())?;
                    let mut lines = BTreeMap::new();
                    for lens in lenses {
                        lines
                            .entry(lens.display_line.unwrap_or(lens.range.start.line))
                            .or_insert_with(Vec::new)
                            .push(lens);
                    }
                    Ok(lines)
                },
                move |result| match result {
                    Ok(lines) => publish(lines),
                    Err(e) => log::debug!("Code Vision: {e}"),
                },
            );
        });
    });
    effect(move || {
        let (_, doc) = docs.get();
        let mut pos = cursor.get();
        untracked(|| {
            caret_query.cancel();
            let publish = move |items| {
                crate::projects::local::<Highlights>().update(|h| {
                    h.0.insert(group, items);
                })
            };
            publish(Vec::new());
            let Some((path, text)) = doc else { return };
            let bom = text.starts_with('\u{feff}');
            if bom && pos.line == 0 {
                pos.column += 1;
            }
            let lsp = app_services().lsp;
            let snapshot = (path.clone(), text.clone());
            caret_query.schedule(
                move |_, ticket| {
                    let highlights = lsp
                        .document_highlight(&path, &text, pos, ticket.flag())
                        .unwrap_or_else(|e| {
                            log::debug!("Document highlights: {e}");
                            vec![]
                        });
                    if ticket.cancelled() {
                        return Err("superseded".into());
                    }
                    let linked = lsp
                        .linked_editing_ranges(&path, &text, pos, ticket.flag())
                        .unwrap_or_else(|e| {
                            log::debug!("Linked editing: {e}");
                            Default::default()
                        });
                    Ok((highlights, linked))
                },
                move |result| {
                    if let Ok((mut highlights, ranges)) = result {
                        if bom {
                            for h in &mut highlights {
                                for p in [&mut h.range.start, &mut h.range.end] {
                                    if p.line == 0 {
                                        p.column = p.column.saturating_sub(1);
                                    }
                                }
                            }
                        }
                        publish(highlights);
                        linked::install(group, snapshot, pos, ranges);
                    }
                },
            );
        });
    });
}

fn point(p: TextPosition) -> EditorPosition {
    EditorPosition::new(p.line, p.column)
}
fn range(r: TextRange) -> EditorRange {
    EditorRange::new(point(r.start), point(r.end))
}

fn decorate(h: DocumentHighlight) -> EditorDecoration {
    let (background, marker) = match h.kind {
        HighlightKind::Text => ("bg-slate-300/40", "bg-slate-400"),
        HighlightKind::Read => ("bg-indigo-300/40", "bg-violet-400"),
        HighlightKind::Write => ("bg-fuchsia-300/40", "bg-fuchsia-400"),
    };
    let mut ruler = EditorOverviewRulerMark::default();
    ruler.class = Some(marker.into());
    ruler.lane = EditorOverviewRulerLane::Full;
    let mut d = EditorDecoration::default();
    d.range = range(h.range);
    d.class = Some(background.into());
    d.overview_ruler = Some(ruler);
    d
}

pub(crate) fn decorations(split: impl Into<GroupId>) -> Vec<EditorDecoration> {
    let group = split.into();
    crate::projects::local::<Highlights>().with(|h| {
        h.0.get(&group)
            .map(|items| items.iter().copied().map(decorate).collect())
            .unwrap_or_default()
    })
}

pub(crate) fn blocks(split: impl Into<GroupId>) -> Vec<EditorBlock> {
    let group = split.into();
    crate::projects::local::<Lenses>().with(|l| {
        let Some(rows) = l.0.get(&group) else {
            return Vec::new();
        };
        rows.lines
            .keys()
            .map(|line| {
                EditorBlock::above(format!("vision:{}:{line}", rows.revision), *line, px(19.))
            })
            .collect()
    })
}

pub(crate) fn render(split: impl Into<GroupId>, block: &EditorBlock) -> AnyElement {
    let group = split.into();
    let state = crate::projects::local::<Lenses>();
    let (revision, lenses) = state.with_untracked(|v| {
        let rows = v.0.get(&group);
        (
            rows.map_or(0, |r| r.revision),
            rows.and_then(|r| r.lines.get(&block.line))
                .cloned()
                .unwrap_or_default(),
        )
    });
    let mut row = view()
        .size_full()
        .flex_row()
        .items_center()
        .pl_2()
        .gap_2()
        .overflow_hidden();
    for lens in lenses {
        let label = match lens.action {
            LensAction::References(n) => format!(
                "{} {}",
                n,
                nsh_core::t!(if n == 1 {
                    "vision.usage"
                } else {
                    "vision.usages"
                })
            ),
            LensAction::Implementations(n) => format!(
                "{} {}",
                n,
                nsh_core::t!(if n == 1 {
                    "vision.implementation"
                } else {
                    "vision.implementations"
                })
            ),
            LensAction::Information(label) => {
                row = row.child(
                    text(SharedString::from(label))
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                );
                continue;
            }
        };
        row = row.child(
            button()
                .h_full()
                .px_1()
                .rounded(px(3.))
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || {
                    if state.with_untracked(|l| l.0.get(&group).map_or(0, |r| r.revision))
                        != revision
                    {
                        return;
                    }
                    focus_group(group);
                    super::lsp::open_lens(&lens);
                })
                .child(
                    text(SharedString::from(label))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    }
    row.into_element()
}

pub(crate) fn edit(split: impl Into<GroupId>, text: &SharedString) -> SharedString {
    linked::mirror(split.into(), text).unwrap_or_else(|| text.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_and_write_have_distinct_ruler_and_editor_colors() {
        let mark = |kind| {
            decorate(DocumentHighlight {
                range: Default::default(),
                kind,
            })
        };
        let (read, write) = (mark(HighlightKind::Read), mark(HighlightKind::Write));
        assert_ne!(read.class, write.class);
        assert_ne!(
            read.overview_ruler.unwrap().class,
            write.overview_ruler.unwrap().class
        );
    }
}
