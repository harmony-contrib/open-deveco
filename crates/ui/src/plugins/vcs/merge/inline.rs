//! In-editor change bars follow the measured rows, including folded text.
use super::*;
use nsh_base::editor::EditorFoldRange;

/// Convert UTF-8 hunk offsets to UTF-16 editor positions in one pass.
/// Avoid rescanning the entire prefix for every token on long lines.
struct Positions<'a> {
    text: &'a str,
    cursor: usize,
    pos: EditorPosition,
}

impl<'a> Positions<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            cursor: 0,
            pos: EditorPosition::new(0, 0),
        }
    }
    fn at(&mut self, at: usize) -> EditorPosition {
        if at < self.cursor {
            self.cursor = 0;
            self.pos = EditorPosition::new(0, 0);
        }
        let chunk = &self.text[self.cursor..at];
        if let Some((_, tail)) = chunk.rsplit_once('\n') {
            self.pos.line += line(chunk, chunk.len());
            self.pos.column = tail.encode_utf16().count() as u32;
        } else {
            self.pos.column += chunk.encode_utf16().count() as u32;
        }
        self.cursor = at;
        self.pos
    }
}

pub(super) fn folds(text: &str, spans: &[Range<usize>]) -> Vec<EditorFoldRange> {
    let mut out = vec![];
    if spans.is_empty() {
        return out;
    }
    let mut scan = Positions::new(text);
    let mut first = 0;
    for r in spans {
        let end = scan.at(r.start).line.saturating_sub(4);
        if end > first + 1 {
            out.push(EditorFoldRange::new(first, end));
        }
        first = scan.at(r.end).line + 3;
    }
    let end = scan.at(text.len()).line.saturating_sub(1);
    if end > first + 1 {
        out.push(EditorFoldRange::new(first, end));
    }
    out
}

fn same_content(a: &str, b: &str) -> bool {
    a.chars()
        .filter(|c| !c.is_whitespace())
        .eq(b.chars().filter(|c| !c.is_whitespace()))
}

pub(super) fn decorate(
    text: &str,
    spans: &[Range<usize>],
    s: &Session,
    doc: &MergeDocument,
    id: usize,
) -> Vec<EditorDecoration> {
    let mut out = vec![];
    let mut scan = Positions::new(text);
    for (i, (r, span)) in doc.regions.iter().zip(spans).enumerate() {
        let base = r.base.as_deref().unwrap_or_default();
        let fragment = &text[span.clone()];
        if s.whitespace && same_content(&r.ours, &r.theirs) {
            continue;
        }
        let done = s.resolved[i] || (id != 1 && s.ignored[i][id / 2]);
        let first = scan.at(span.start).line;
        let end = first
            + line(fragment, fragment.len()).saturating_sub(u32::from(fragment.ends_with('\n')));
        out.push(mark(first, end, done));
        if s.lines_only || done || (id == 1 && fragment != base) {
            continue;
        }
        for range in &r.edits.words[id] {
            let Some(word) = fragment.get(range.clone()) else {
                continue;
            };
            if word.is_empty() || (s.whitespace && word.trim().is_empty()) {
                continue;
            }
            let mut d = EditorDecoration::default();
            d.range = EditorRange::new(
                scan.at(span.start + range.start),
                scan.at(span.start + range.end),
            );
            d.class = Some("bg-diff-removed/35".into());
            out.push(d);
        }
    }
    out
}

pub(super) fn strip(
    content: &str,
    ranges: &[Range<usize>],
    doc: Arc<MergeDocument>,
    id: usize,
    handle: ComponentRef<Editor>,
) -> View {
    let session = crate::projects::local::<Session>();
    let mut scan = Positions::new(content);
    let lines: Vec<_> = ranges.iter().map(|r| scan.at(r.start).line).collect();
    let rows = signal(
        lines
            .iter()
            .enumerate()
            .take(40)
            .map(|(i, l)| (i, *l as f32 * 20.))
            .collect::<Vec<_>>(),
    );
    let _poll = set_interval(std::time::Duration::from_millis(32), move || {
        let Some(api) = handle.api::<EditorApi>() else {
            return;
        };
        let visible = api.visible_range();
        let first = lines.partition_point(|&l| l < visible.start.line);
        let mut next = vec![];
        for (i, &row) in lines
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|(_, l)| **l <= visible.end.line)
        {
            let p = EditorPosition::new(row, 0);
            if let Some(b) = api.range_bounds(EditorRange::new(p, p)).first() {
                next.push((i, b.bounds.top().0));
            }
        }
        if rows.with_untracked(|old| *old != next) {
            rows.set(next);
        }
    });
    view()
        .w(px(40.))
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .bg(|| theme().sidebar)
        .child(dynamic(move || {
            let mut content = view().relative().size_full();
            for (i, y) in rows.get() {
                if session.with(|s| s.resolved.get(i) != Some(&false) || s.ignored[i][id / 2]) {
                    continue;
                }
                let label = if id == 0 {
                    "merge_view.ignore_left"
                } else {
                    "merge_view.ignore_right"
                };
                let ignore = crate::controls::button()
                    .cursor_pointer()
                    .hover(|s| s.bg(|| theme().sidebar_accent))
                    .tooltip(crate::controls::hint_tooltip(tr(label)))
                    .w(px(19.))
                    .h(px(20.))
                    .test_id(&format!("merge-ignore-{id}-{i}"))
                    .accessibility_label(tr(label))
                    .on_press(move || session.update(|s| s.ignore(i, id / 2)))
                    .child(text("×").text_color(|| theme().muted_foreground));
                let source = doc.clone();
                let label = if id == 0 {
                    "vcs.take_left"
                } else {
                    "vcs.take_right"
                };
                let accept = crate::controls::button()
                    .cursor_pointer()
                    .hover(|s| s.bg(|| theme().sidebar_accent))
                    .tooltip(crate::controls::hint_tooltip(tr(label)))
                    .w(px(19.))
                    .h(px(20.))
                    .test_id(&format!("merge-accept-{id}-{i}"))
                    .accessibility_label(tr(label))
                    .on_press(move || {
                        session.update(|s| {
                            s.at = i;
                            s.accept(&source, if id == 0 { Side::Left } else { Side::Right });
                        })
                    })
                    .child(text(if id == 0 { "»" } else { "«" }).text_color(|| theme().foreground));
                let pair = view().absolute().top(px(y)).left(px(1.)).flex_row();
                content = content.child(if id == 0 {
                    pair.child(ignore).child(accept)
                } else {
                    pair.child(accept).child(ignore)
                });
            }
            content.into_element()
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> MergeDocument {
        let region = |start| vcs::ConflictRegion {
            range: start..start + 2,
            ours: "⚙😀 red\n".to_owned(),
            theirs: "⚙😀 blue\n".to_owned(),
            base: Some("⚙😀 green\n".into()),
            edits: vcs::ConflictEdits {
                words: [11, 13, 12].map(|end| std::iter::once(8..end).collect()),
                simple: Some("combined\n".into()),
            },
        };
        MergeDocument {
            current: "main".into(),
            incoming: "topic".into(),
            working: Some("⚙😀 red\nx\nmiddle\ny\n".into()),
            ours: Some("⚙😀 red\n⚙😀 red\nmiddle\n⚙😀 red\n".into()),
            theirs: Some("⚙😀 red\n⚙😀 blue\nmiddle\n⚙😀 blue\n".into()),
            base: None,
            binary: None,
            regions: vec![region(12), region(21)],
        }
    }

    #[test]
    fn repeated_lines_keep_all_word_marks_and_unicode_columns() {
        let mut doc = fixture();
        let s = Session::new(&doc);
        let ranges = anchors(&doc, true);
        assert_eq!(ranges, [12..24, 31..43]);
        let marks = decorate(doc.ours.as_deref().unwrap(), &ranges, &s, &doc, 0);
        assert_eq!(marks.len(), 4);
        assert_eq!(marks[1].range.start, EditorPosition::new(1, 4));
        assert_eq!(marks[3].range.end, EditorPosition::new(3, 7));
        doc.regions[0].theirs = "⚙😀\tred \n".into();
        let mut s = Session::new(&doc);
        s.whitespace = true;
        assert_eq!(decorate(&s.text, &s.spans, &s, &doc, 1).len(), 2);
        assert_eq!(s.resolved, [false, false]);
        assert!(!s.dirty);
    }

    #[test]
    fn simple_resolution_preserves_manual_and_ignored_regions() {
        let doc = fixture();
        let mut s = Session::new(&doc);
        s.edit("⚙😀 red\nmanual\nmiddle\n⚙😀 green\n");
        s.resolve_simple(&doc);
        assert_eq!(s.text, "⚙😀 red\nmanual\nmiddle\ncombined\n");
        assert_eq!(s.resolved, [true, true]);
        let mut s = Session::new(&doc);
        s.ignore(1, 0);
        s.resolve_simple(&doc);
        assert_eq!(s.resolved, [true, false]);
        s.ignore(1, 1);
        assert_eq!(s.resolved, [true, true]);
        assert_eq!(s.text, "⚙😀 red\ncombined\nmiddle\n⚙😀 green\n");
    }

    #[test]
    fn collapsed_context_excludes_both_change_rows() {
        let code = "x\n".repeat(40);
        let ranges = folds(&code, &[12..14, 60..62]);
        assert_eq!(ranges.len(), 3);
        for row in [6, 30] {
            assert!(
                !ranges
                    .iter()
                    .any(|r| r.start_line <= row && row <= r.end_line)
            );
        }
    }

    #[component]
    fn StripHarness() -> impl IntoElement {
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::theme::apply_ide_theme();
        let doc = Arc::new(fixture());
        load(&doc);
        let session = crate::projects::local::<Session>();
        view()
            .size_full()
            .flex_row()
            .child(strip(
                doc.ours.as_deref().unwrap(),
                &anchors(&doc, true),
                doc.clone(),
                0,
                component_ref::<Editor>(),
            ))
            .child(strip(
                doc.theirs.as_deref().unwrap(),
                &anchors(&doc, false),
                doc.clone(),
                2,
                component_ref::<Editor>(),
            ))
            .child(text(move || session.with(|s| s.text.replace('\n', " · "))))
    }

    #[test]
    fn clicking_the_second_hunk_does_not_change_the_first() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<StripHarness>(),
        ))
        .unwrap();
        app.wait_for("id:merge-ignore-0-1")?;
        app.press("id:merge-ignore-0-1")?;
        app.press("id:merge-accept-2-1")?;
        app.wait_for("⚙😀 red · ⚙😀 green · middle · ⚙😀 blue · ")?;
        app.press("id:merge-accept-0-0")?;
        app.wait_for("⚙😀 red · ⚙😀 red · middle · ⚙😀 blue · ")
    }
}
