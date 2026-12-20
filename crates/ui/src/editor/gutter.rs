//! Interactive marks share the editor's measured row geometry. The built-in
//! line numbers, fold controls, Git and breakpoint strips stay clickable.
mod git;

use std::{path::PathBuf, rc::Rc, sync::LazyLock, time::Duration};

use nsh_base::{
    ColorChannel, ColorPickerEvent, PopoverEvent, color_area, color_field, color_picker,
    color_slider,
    editor::{Editor, EditorApi, EditorEdit, EditorFoldRange, EditorPosition, EditorRange},
    theme,
};
use nsh_core::{element::ImageSrc, prelude::*};
use open_deveco_core::{FoldingRange, MediaKind, ResourceEntry};
use regex::Regex;

use crate::{
    controls::{button, hint_tooltip, lucide_icon, popup, primary_button, secondary_button},
    i18n::tr,
    icons::Lucide,
    services::app_services,
    store,
};

pub(crate) const WIDTH: f32 = 34.;
type Handle = ComponentRef<Editor>;

#[derive(Clone, PartialEq)]
struct Viewport {
    first: u32,
    last: u32,
    folded: Vec<EditorFoldRange>,
    offset: Point<Points>,
    row: Points,
    gutter: Points,
    caret: Points,
}

fn row(api: &EditorApi, line: u32) -> Option<Bounds<Points>> {
    let start = EditorPosition::new(line, 0);
    api.range_bounds(EditorRange::new(start, start))
        .first()
        .map(|r| r.bounds)
}

fn viewport(api: &EditorApi) -> Option<Viewport> {
    let visible = api.visible_range();
    let offset = api.scroll_offset();
    let bounds = row(api, visible.start.line)?;
    Some(Viewport {
        first: visible.start.line,
        last: visible.end.line,
        folded: api.folds(),
        offset,
        row: bounds.size.height,
        gutter: bounds.left() + offset.x,
        caret: api.caret_bounds()?.bounds.top(),
    })
}

#[derive(PartialEq)]
struct Document {
    path: PathBuf,
    text: SharedString,
    lines: Vec<usize>,
    revision: u64,
}

impl Document {
    fn new(path: PathBuf, text: SharedString, revision: u64) -> Self {
        let text = store::format::display(text);
        let lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Self {
            path,
            text,
            lines,
            revision,
        }
    }

    fn line(&self, line: u32) -> Option<&str> {
        let i = line as usize;
        let start = *self.lines.get(i)?;
        let end = self.lines.get(i + 1).copied().unwrap_or(self.text.len());
        Some(self.text[start..end].trim_end())
    }
}

// HarmonyOS stores alpha at the front, NSH's hex representation puts it last.
fn swatch(value: &str) -> Option<Hsla> {
    let hex = value.trim().strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => Hsla::parse_hex(hex).ok(),
        8 => Hsla::parse_hex(&format!("{}{}", &hex[2..], &hex[..2])).ok(),
        _ => None,
    }
}

fn literal(color: Hsla, explicit_alpha: bool) -> String {
    let hex = color.to_hex();
    if hex.len() == 9 {
        format!("#{}{}", &hex[7..], &hex[1..7])
    } else if explicit_alpha {
        format!("#FF{}", &hex[1..])
    } else {
        hex
    }
}

#[derive(Clone, PartialEq)]
struct Mark {
    path: PathBuf,
    line: u32,
    column: u32,
    text: String,
    entry: Option<ResourceEntry>,
}

static PREVIEW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r##"#[[:xdigit:]]{6}(?:[[:xdigit:]]{2})?\b|\$r\(\s*['"](app\.(?:color|media)\.[\w.-]+)['"]\s*\)"##).unwrap()
});

fn marker(path: &std::path::Path, line: u32, text: &str) -> Option<Mark> {
    PREVIEW.captures_iter(text).find_map(|found| {
        let token = found.get(0)?;
        let entry = match found.get(1) {
            Some(key) => Some(store::gutter::resource(
                path,
                &format!("$r('{}')", key.as_str()),
            )?),
            None => None,
        };
        Some(Mark {
            path: path.to_owned(),
            line,
            column: text[..token.start()].encode_utf16().count() as u32,
            text: token.as_str().to_owned(),
            entry,
        })
    })
}

fn media(path: PathBuf) -> impl IntoElement {
    let root = store::current_project_root();
    let service = app_services().project;
    let source = signal(None::<ImageSrc>);
    let vector = MediaKind::from_path(&path) == Some(MediaKind::Svg);
    spawn(async move {
        let loaded = blocking(move || {
            if vector {
                service
                    .read_media_preview(&root, &path)
                    .map(|preview| preview.svg.as_deref().map(ImageSrc::svg_markup))
            } else {
                service
                    .resource_thumbnail(&root, &path)
                    .map(|t| Some(ImageSrc::rgba(t.width, t.height, t.rgba)))
            }
        })
        .await;
        match loaded {
            Ok(Ok(image)) => source.set(image),
            Ok(Err(err)) => log::debug!("Media thumbnail: {err}"),
            Err(err) => log::debug!("Media thumbnail task: {err}"),
        }
    });
    dynamic(move || match source.get() {
        Some(src) if vector => svg(src).size(px(14.)).into_element(),
        Some(src) => image(src)
            .size(px(14.))
            .object_fit(nsh_core::ResizeMode::Contain)
            .into_element(),
        None => lucide_icon(Lucide::Image, 14., || color(theme().muted_foreground)).into_element(),
    })
}

fn chip(value: Hsla) -> impl IntoElement {
    view()
        .size(px(13.))
        .rounded(px(2.))
        .border_1()
        .border_color(|| theme().muted_foreground)
        .bg(AdaptiveColor::new(value, value))
}

fn picker(mark: Mark, split: bool, handle: Handle, value: Hsla) -> impl IntoElement {
    let draft = signal(value);
    let opened = signal(false);
    let range = EditorRange::new(
        EditorPosition::new(mark.line, mark.column),
        EditorPosition::new(mark.line, mark.column + mark.text.len() as u32),
    );
    let alpha = mark.text.len() == 9;
    let expected = mark.text.clone();
    let close = move || opened.set(false);
    let apply = move || {
        close();
        if store::gutter::document(split).is_none_or(|(path, _, _)| path != mark.path) {
            return;
        }
        let Some(api) = handle.api::<EditorApi>() else {
            return;
        };
        let content = api.value();
        let pos = |column| open_deveco_core::TextPosition {
            line: mark.line,
            column,
        };
        let target = open_deveco_core::TextRange {
            start: pos(range.start.column),
            end: pos(range.end.column),
        };
        let Ok(bytes) = open_deveco_core::TextRange::byte_ranges(&content, [target]) else {
            return;
        };
        if content[bytes[0].clone()] != expected {
            return;
        }
        store::focus_group(split);
        api.focus();
        if draft.get_untracked() != value {
            api.edit(vec![EditorEdit::new(
                range,
                literal(draft.get_untracked(), alpha),
            )]);
        }
    };
    popup(Placement::Right)
        .open(move || Some(opened.get()))
        .on_open_change(move |e: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = e {
                draft.set(value);
                opened.set(*next);
            }
        })
        .trigger(
            button()
                .size(px(16.))
                .items_center()
                .justify_center()
                .accessibility_label(SharedString::from(mark.text.clone()))
                .tooltip(hint_tooltip(SharedString::from(mark.text)))
                .child(chip(value)),
        )
        .child(when(
            move || opened.get(),
            move || {
                view()
                    .flex_col()
                    .p_2()
                    .gap_1()
                    .child(
                        color_picker()
                            .value(move || Some(draft.get()))
                            .on_change(move |e: &ColorPickerEvent| {
                                if let ColorPickerEvent::Change(value, _) = e {
                                    draft.set(*value);
                                }
                            })
                            .child(color_area().w(px(202.)).h(px(112.)))
                            .child(
                                color_slider()
                                    .w(px(202.))
                                    .h(px(20.))
                                    .channel(ColorChannel::Hue),
                            )
                            .child(
                                color_slider()
                                    .w(px(202.))
                                    .h(px(20.))
                                    .channel(ColorChannel::Alpha),
                            )
                            .child(color_field().w(px(202.)).h(px(26.))),
                    )
                    .child(
                        view()
                            .flex_row()
                            .justify_end()
                            .gap_1()
                            .child(secondary_button(tr("modals.cancel"), close))
                            .child(primary_button(tr("modals.ok"), apply.clone())),
                    )
            },
        ))
}

fn icon(mark: Mark, split: bool, handle: Handle) -> AnyElement {
    if let Some(entry) = mark.entry {
        let glyph = if entry.kind == "media" {
            media(entry.file_path.clone()).into_element()
        } else if let Some(value) = swatch(&entry.value) {
            chip(value).into_element()
        } else {
            lucide_icon(Lucide::Palette, 14., || color(theme().muted_foreground)).into_element()
        };
        return button()
            .size(px(16.))
            .items_center()
            .justify_center()
            .accessibility_label(SharedString::from(mark.text.clone()))
            .tooltip(hint_tooltip(SharedString::from(mark.text)))
            .on_press(move || {
                store::focus_group(split);
                store::open_resource_entry(entry.clone());
            })
            .child(glyph)
            .into_element();
    }
    let Some(value) = swatch(&mark.text) else {
        return view().into_element();
    };
    picker(mark, split, handle, value).into_element()
}

fn visible_marks(doc: &Document, view: &Viewport, api: &EditorApi) -> Vec<(Mark, Points)> {
    let mut marks = vec![];
    let mut line = view.first;
    while line <= view.last {
        if let Some(fold) = view
            .folded
            .iter()
            .find(|f| f.start_line < line && line <= f.end_line)
        {
            line = fold.end_line + 1;
            continue;
        }
        let Some(text) = doc.line(line) else { break };
        if let Some(mark) = marker(&doc.path, line, text)
            && let Some(bounds) = row(api, line)
        {
            marks.push((mark, bounds.center().y - px(8.)));
        }
        line += 1;
    }
    marks
}

fn scopes(doc: &Document, folds: &[FoldingRange], first: u32) -> Vec<(u32, String)> {
    let mut scopes = folds
        .iter()
        .filter(|r| {
            r.start_line < first && first < r.end_line && r.kind.as_deref() != Some("comment")
        })
        .filter_map(|r| {
            let header = doc.line(r.start_line)?;
            let trimmed = header.trim();
            if trimmed.is_empty() || matches!(trimmed, "{" | "[" | "(") || trimmed.starts_with("//")
            {
                return None;
            }
            Some((r.start_line, header.chars().take(160).collect()))
        })
        .collect::<Vec<_>>();
    scopes.sort_unstable_by_key(|scope| scope.0);
    scopes.dedup_by_key(|scope| scope.0);
    if scopes.len() > 3 {
        scopes.drain(2..scopes.len() - 1);
    }
    scopes
}

fn sticky(
    split: bool,
    handle: Handle,
    headers: Vec<(u32, String)>,
    height: Points,
    gutter: Points,
) -> View {
    let mut stack = view()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .flex_col()
        .font_family(|| {
            store::editor_pref(|p| {
                if p.editor_font.is_empty() {
                    SharedString::from("monospace")
                } else {
                    SharedString::from(p.editor_font.clone())
                }
            })
        })
        .bg(|| crate::theme::role("editor-background"));
    if !headers.is_empty() {
        stack = stack
            .border_b_1()
            .border_color(|| theme().border)
            .shadow_sm();
    }
    let font = store::editor_pref(|p| height * (100. / f32::from(p.line_height_percent)));
    for (line, label) in headers {
        stack = stack.child(
            button()
                .w_full()
                .h(height)
                .flex_row()
                .items_center()
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || {
                    store::focus_group(split);
                    if let Some(api) = handle.api::<EditorApi>() {
                        api.focus();
                        api.go_to_line(line);
                        api.reveal_position(EditorPosition::new(line, 0), true);
                    }
                })
                .child(
                    text((line + 1).to_string())
                        .w(px(WIDTH) + gutter)
                        .pl_2()
                        .text_size(font)
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(label)
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(font)
                        .text_color(|| crate::theme::role("editor-foreground")),
                ),
        );
    }
    stack
}

pub(crate) fn overlay(split: bool, handle: Handle, focused: Signal<bool>) -> impl IntoElement {
    let viewport_state = signal(None::<Viewport>);
    // EditorApi reports scroll and visible rows via snapshot reads only.
    // Check geometry independently of the (debounced) document requests.
    let _poll = set_interval(Duration::from_millis(32), move || {
        let next = handle.api::<EditorApi>().and_then(|api| viewport(&api));
        if viewport_state.with_untracked(|current| *current != next) {
            viewport_state.set(next);
        }
    });
    let file = computed(move || store::gutter::document(split));
    let doc = computed(move || {
        file.get()
            .map(|(path, text, revision)| Rc::new(Document::new(path, text, revision)))
    });
    let marks = computed(move || {
        let (Some(doc), Some(view), Some(api)) =
            (doc.get(), viewport_state.get(), handle.api::<EditorApi>())
        else {
            return vec![];
        };
        visible_marks(&doc, &view, &api)
    });
    let bulb = store::gutter::lightbulb(split);
    let folds = computed(move || store::pane_folds(split));
    let headers = computed(move || {
        let view = viewport_state.get()?;
        let doc = doc.get()?;
        let mut headers = scopes(&doc, &folds.get(), view.first);
        if store::split_focused() == split && view.caret >= px(0.) && view.row > px(0.) {
            headers.truncate((view.caret.0 / view.row.0) as usize);
        }
        Some((headers, view.row, view.gutter))
    });
    view()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .pointer_events(PointerEvents::BoxNone)
        .child(git::layer(split, handle, focused, viewport_state, doc))
        .child(each(
            move || marks.get(),
            |(mark, _)| mark.line,
            move |item, _| {
                let mark = computed(move || item.with(|(mark, _)| mark.clone()));
                view()
                    .absolute()
                    .left(px(1.))
                    .top(move || item.with(|(_, y)| *y))
                    .child(dynamic(move || icon(mark.get(), split, handle)))
            },
        ))
        .child(dynamic(move || {
            let Some(range) = bulb.get() else {
                return view().into_element();
            };
            let Some(visible) = viewport_state.get() else {
                return view().into_element();
            };
            if !(visible.first..=visible.last).contains(&range.start.line) {
                return view().into_element();
            }
            button()
                .test_id("editor-lightbulb")
                .accessibility_label(tr("modals.code_actions_title"))
                .absolute()
                .left(px(17.))
                .top(visible.caret + visible.row / 2. - px(8.))
                .size(px(16.))
                .rounded(px(3.))
                .items_center()
                .justify_center()
                .tooltip(hint_tooltip(tr("modals.code_actions_title")))
                .bg(|| theme().popover)
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || {
                    store::focus_group(split);
                    store::request_code_actions(range);
                })
                .child(lucide_icon(Lucide::Lightbulb, 15., || {
                    color(crate::theme::warning())
                }))
                .into_element()
        }))
        .child(dynamic(move || {
            let Some((headers, height, gutter)) = headers.get() else {
                return view();
            };
            sticky(split, handle, headers, height, gutter)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_markers_keep_utf16_columns_and_arkui_alpha_order() {
        let path = std::path::Path::new("Page.ets");
        let mark = marker(path, 5, "🍊 '#80556677'").unwrap();
        assert_eq!(mark.column, 4);
        assert_eq!(literal(swatch(&mark.text).unwrap(), true), "#80556677");
        assert_eq!(literal(swatch("#FF223344").unwrap(), false), "#223344");
        assert!(marker(path, 2, "#1234567").is_none());
        assert!(PREVIEW.is_match("$r( \"app.media.logo\" )"));
    }

    #[test]
    fn sticky_scopes_only_include_enclosing_open_headers() {
        let text = "struct Page {\n  build() {\n    Column() {\n      Text('x')\n    }\n  }\n}";
        let doc = Document::new("Page.ets".into(), text.into(), 0);
        let folds = [(0, 6), (1, 5), (2, 4)].map(|(start_line, end_line)| FoldingRange {
            start_line,
            end_line,
            kind: None,
        });
        assert!(scopes(&doc, &folds, 0).is_empty());
        assert_eq!(scopes(&doc, &folds, 3).len(), 3);
        assert_eq!(scopes(&doc, &folds, 5), [(0, "struct Page {".to_owned())]);
    }
}
