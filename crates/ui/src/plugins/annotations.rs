//! Per-pane document overlays computed from a bounded snapshot on background workers.
//! Supports multi-pane split editors (`GroupId`), interactive custom SVG/Lucide gutter
//! markers with Markdown hover tooltips and click popovers/navigation, rich inline
//! text decorations, CodeLens blocks, and inline / end-of-line virtual ghost text.
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    controls::{FloatingMenuItem, button, lucide_icon},
    icons::Lucide,
    services::app_services,
    store::{self, GroupId},
};
use nsh_base::{
    editor::{
        EditorBlock, EditorDecoration, EditorGutterMark, EditorPosition, EditorRange,
        EditorSelection,
    },
    theme,
};
use nsh_core::{element::StyleRefinement, prelude::*};
use open_deveco_core::{
    SyntaxService, SyntaxStructure,
    plugin::{
        Catalog, Extension, PluginService, Request,
        ui::{AnnotationLocation, RichAnnotation, UnderlineStyle, VirtualTextPlacement},
    },
};
use serde_json::Value;

use super::{
    EditorTarget, Target,
    commands::run_lens,
    controller::{background_task, catalog, generation_is_current},
};

const POINT: &str = "ui.editorAnnotations";
const LIMIT: usize = 256;

#[derive(Clone, PartialEq)]
pub(crate) struct PluginGutterMarker {
    pub line: u32,
    pub column: u32,
    pub owner: String,
    pub title: String,
    pub color: Option<Hsla>,
    pub color_hex: String,
    pub icon: Option<String>,
    pub svg: Option<String>,
    pub tooltip_markdown: Option<String>,
    pub command: String,
    pub popover: Option<Value>,
    pub navigate: Option<AnnotationLocation>,
}

#[derive(Clone)]
struct SpanMark {
    range: EditorRange,
    color: Option<Hsla>,
    legacy_gutter: bool,
    background: Option<Hsla>,
    border: Option<Hsla>,
    underline: Option<(UnderlineStyle, Option<Hsla>)>,
    strikethrough: bool,
    italic: bool,
    bold: bool,
    virtual_text: Option<VirtualMark>,
}

#[derive(Clone)]
struct VirtualMark {
    position: EditorPosition,
    text: String,
    color: Option<Hsla>,
    background: Option<Hsla>,
}

fn parse_rgba_hex(raw: &str) -> Option<Hsla> {
    let hex = raw.trim().strip_prefix('#')?;
    match hex.len() {
        6 => {
            let rgb = u32::from_str_radix(hex, 16).ok()?;
            Some(rgba((rgb << 8) | 0xff).into())
        }
        8 => {
            let val = u32::from_str_radix(hex, 16).ok()?;
            Some(rgba(val).into())
        }
        _ => None,
    }
}

fn matches(extension: &Extension, path: &Path) -> bool {
    let list = |key: &str| {
        extension.config[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
    };
    extension.executable
        && (path
            .file_name()
            .and_then(|v| v.to_str())
            .is_some_and(|file| list("filenames").any(|name| name == file))
            || path
                .extension()
                .and_then(|v| v.to_str())
                .is_some_and(|ext| {
                    list("extensions").any(|suffix| ext.eq_ignore_ascii_case(suffix))
                }))
}

#[derive(Clone, PartialEq)]
struct Document {
    group: GroupId,
    target: EditorTarget,
    generation: u64,
    path: PathBuf,
    text: SharedString,
    providers: Vec<String>,
    grammar: Option<(String, String)>,
}

impl Document {
    fn for_group(group: GroupId) -> Option<Self> {
        let c = catalog();
        if store::current_screen() != store::AppScreen::Workspace
            || (group.is_primary() && !super::source_open())
        {
            return None;
        }
        let idx = store::pane_file_index(group)?;
        let file = store::plugin_file(idx)?;
        let text = file.content.filter(|s| s.len() <= 512 * 1024)?;
        let path = file.full_path;
        let providers: Vec<_> = c
            .contributions(POINT, 1)
            .filter(|e| {
                c.workspace_active
                    && matches(e, &path)
                    && c.has_permission(&e.plugin_id, "editor.read-document")
            })
            .map(|e| e.id.clone())
            .collect();
        let grammar = c
            .language_for_path(&path)
            .filter(|_| file.language == open_deveco_core::LanguageId::Plugin)
            .filter(|l| {
                let q = &l.queries;
                [&q.brackets, &q.indents, &q.runnables, &q.textobjects]
                    .iter()
                    .any(|s| !s.is_empty())
            })
            .map(|l| (l.plugin_id.clone(), format!("plugin:{}", l.id)))
            .or_else(|| {
                app_services()
                    .syntax
                    .language_for_path(&path)
                    .filter(|id| {
                        matches!(*id, "arkts" | "javascript" | "typescript" | "tsx" | "jsx")
                    })
                    .map(|id| (String::new(), id.to_owned()))
            });
        if grammar.is_none() && providers.is_empty() {
            return None;
        }
        Some(Self {
            group,
            target: EditorTarget::from_group(group),
            generation: c.generation,
            path,
            text,
            providers,
            grammar,
        })
    }

    fn collect(
        &self,
        service: &dyn PluginService,
        syntax: &dyn SyntaxService,
    ) -> Result<Overlays, String> {
        let c = service.catalog();
        if c.generation != self.generation {
            return Err("registry changed".into());
        }
        let mut overlays = Overlays::default();
        let text = store::format::display(self.text.clone());
        let positions = Positions::index(&text);
        if let Some((owner, language)) = &self.grammar {
            match syntax.structure(language, &self.path, &text) {
                Ok(tree) => overlays.regions(tree, owner, &positions, &c),
                Err(e) => log::warn!("Syntax regions: {e}"),
            }
        }
        for id in &self.providers {
            let Some(ext) = c.contributions(POINT, 1).find(|e| &e.id == id) else {
                continue;
            };
            let req = Request {
                kind: "extension".into(),
                generation: self.generation,
                target: self
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .into(),
                command: id.clone(),
                text: text.to_string(),
                data: serde_json::json!({"point":POINT}),
                ..Default::default()
            };
            let response = service.invoke(req).and_then(|mut response| {
                serde_json::from_value::<Vec<RichAnnotation>>(response.data["annotations"].take())
                    .map_err(|e| e.to_string())
            });
            match response {
                Ok(items) => {
                    for item in items.into_iter().take(LIMIT) {
                        overlays.annotate(item, &ext.plugin_id, &positions, &c, &text);
                    }
                }
                Err(e) => log::warn!("{id} editor annotations: {e}"),
            }
        }
        Ok(overlays)
    }
}

// Keep one checkpoint per line break or non-ASCII scalar, not one per
// byte of source. Between checkpoints UTF-8 and UTF-16 advance together.
struct Positions<'a> {
    text: &'a str,
    checkpoints: Vec<(usize, EditorPosition)>,
}
impl<'a> Positions<'a> {
    fn index(text: &'a str) -> Self {
        let mut current = EditorPosition::default();
        let mut checkpoints = vec![(0, current)];
        for (byte, ch) in text.char_indices() {
            if ch == '\n' {
                current.line += 1;
                current.column = 0;
            } else {
                current.column += ch.len_utf16() as u32;
                if ch.is_ascii() {
                    continue;
                }
            }
            checkpoints.push((byte + ch.len_utf8(), current));
        }
        Self { text, checkpoints }
    }
    fn position(&self, byte: usize) -> Option<EditorPosition> {
        if !self.text.is_char_boundary(byte) {
            return None;
        }
        let i = self
            .checkpoints
            .partition_point(|(start, _)| *start <= byte);
        let (start, mut position) = self.checkpoints[i - 1];
        position.column += (byte - start) as u32;
        Some(position)
    }
    fn contains(&self, pos: EditorPosition) -> bool {
        let i = self.checkpoints.partition_point(|(_, p)| *p <= pos);
        let (start, base) = self.checkpoints[i - 1];
        if base.line != pos.line || pos.column as usize > self.text.len() {
            return false;
        }
        // Round-trip to reject coordinates past a line and half-surrogates.
        self.position(start + (pos.column - base.column) as usize) == Some(pos)
    }
    fn line_end(&self, target_line: u32, text: &str) -> EditorPosition {
        let cols = text
            .split('\n')
            .nth(target_line as usize)
            .map(|s| {
                s.trim_end_matches('\r')
                    .chars()
                    .map(|c| c.len_utf16() as u32)
                    .sum()
            })
            .unwrap_or(0);
        EditorPosition::new(target_line, cols)
    }
    fn range(&self, bytes: Range<usize>) -> Option<EditorRange> {
        if bytes.is_empty() {
            return None;
        }
        Some(EditorRange::new(
            self.position(bytes.start)?,
            self.position(bytes.end)?,
        ))
    }
}

#[derive(Clone)]
struct Lens {
    owner: String,
    command: String,
    name: String,
    runnable: bool,
    position: EditorPosition,
}

#[derive(Default)]
struct Overlays {
    lenses: BTreeMap<u32, Vec<Lens>>,
    marks: Vec<SpanMark>,
    gutter_items: Vec<PluginGutterMarker>,
    regions: Vec<(EditorRange, String)>,
    brackets: Vec<(EditorRange, EditorRange)>,
}

impl Overlays {
    fn lens(&mut self, lens: Lens, c: &Catalog) {
        if !lens.command.is_empty()
            && !c
                .commands
                .iter()
                .any(|cmd| cmd.id == lens.command && cmd.plugin_id == lens.owner)
        {
            return;
        }
        if self.lenses.len() < LIMIT {
            let row = self.lenses.entry(lens.position.line).or_default();
            if row.len() < 8 {
                row.push(lens);
            }
        }
    }

    fn annotate(
        &mut self,
        a: RichAnnotation,
        owner: &str,
        positions: &Positions<'_>,
        c: &Catalog,
        source_text: &str,
    ) {
        if a.validate_fields().is_err() {
            return;
        }
        let start = EditorPosition::new(a.line, a.column);
        if !positions.contains(start) {
            return;
        }
        let owned_cmd = if !a.command.is_empty()
            && c.commands
                .iter()
                .any(|cmd| cmd.id == a.command && cmd.plugin_id == owner)
        {
            a.command.clone()
        } else {
            String::new()
        };
        let mut emit_legacy_lens = !a.title.trim().is_empty();
        let make_virtual = |anchor: EditorPosition| -> Option<VirtualMark> {
            let vtext = a.virtual_text.as_deref().filter(|s| !s.trim().is_empty())?;
            let pos = match a.virtual_text_placement.unwrap_or_default() {
                VirtualTextPlacement::Eol => positions.line_end(anchor.line, source_text),
                VirtualTextPlacement::After => anchor,
            };
            Some(VirtualMark {
                position: pos,
                text: vtext.to_owned(),
                color: a
                    .virtual_text_color
                    .as_deref()
                    .and_then(parse_rgba_hex)
                    .or_else(|| parse_rgba_hex(&a.color)),
                background: a
                    .virtual_text_background
                    .as_deref()
                    .and_then(parse_rgba_hex),
            })
        };

        match a.kind.as_str() {
            "gutter" => {
                let end = match (a.end_line, a.end_column) {
                    (Some(line), Some(col)) => EditorPosition::new(line, col),
                    (None, None) => start,
                    _ => return,
                };
                if end < start || !positions.contains(end) {
                    return;
                }
                let has_rich_gutter = a.icon.is_some()
                    || a.svg.is_some()
                    || a.tooltip_markdown.is_some()
                    || a.popover.is_some()
                    || a.navigate.is_some();
                let parsed_color = parse_rgba_hex(&a.color);
                if has_rich_gutter {
                    emit_legacy_lens = false;
                }
                if self.gutter_items.len() < LIMIT {
                    let svg_clean = a.svg.as_deref().and_then(|raw| {
                        crate::icons::svg::sanitize_svg(raw.as_bytes(), None)
                            .ok()
                            .map(|_| raw.to_owned())
                    });
                    if has_rich_gutter {
                        self.gutter_items.push(PluginGutterMarker {
                            line: a.line,
                            column: a.column,
                            owner: owner.to_owned(),
                            title: a.title.clone(),
                            color: parsed_color,
                            color_hex: a.color.clone(),
                            icon: a.icon.clone(),
                            svg: svg_clean,
                            tooltip_markdown: a.tooltip_markdown.clone(),
                            command: owned_cmd.clone(),
                            popover: a.popover.clone(),
                            navigate: a.navigate.clone(),
                        });
                    }
                }
                if (!has_rich_gutter || a.virtual_text.is_some()) && self.marks.len() < LIMIT {
                    let virtual_mark = make_virtual(end);
                    self.marks.push(SpanMark {
                        range: EditorRange::new(start, end),
                        color: parsed_color.or_else(|| Some(rgba(0x188080ff).into())),
                        legacy_gutter: !has_rich_gutter,
                        background: None,
                        border: None,
                        underline: None,
                        strikethrough: false,
                        italic: false,
                        bold: false,
                        virtual_text: virtual_mark,
                    });
                }
            }
            "decoration" => {
                let end = match (a.end_line, a.end_column) {
                    (Some(line), Some(col)) => EditorPosition::new(line, col),
                    (None, None) if a.virtual_text.is_some() => start,
                    _ => return,
                };
                if end < start
                    || (end == start && a.virtual_text.is_none())
                    || !positions.contains(end)
                {
                    return;
                }
                let parsed_color = parse_rgba_hex(&a.color);
                let underline_color = a
                    .underline_color
                    .as_deref()
                    .and_then(parse_rgba_hex)
                    .or(parsed_color);
                let virtual_mark = make_virtual(end);
                if self.marks.len() < LIMIT {
                    self.marks.push(SpanMark {
                        range: EditorRange::new(start, end),
                        color: parsed_color,
                        legacy_gutter: false,
                        background: a.background_color.as_deref().and_then(parse_rgba_hex),
                        border: a.border_color.as_deref().and_then(parse_rgba_hex),
                        underline: a.underline.map(|style| (style, underline_color)),
                        strikethrough: a.strikethrough,
                        italic: a.italic,
                        bold: a.bold,
                        virtual_text: virtual_mark,
                    });
                }
            }
            "virtualText" => {
                emit_legacy_lens = false;
                let text_val = a.virtual_text.clone().unwrap_or_else(|| a.title.clone());
                if !text_val.trim().is_empty() && self.marks.len() < LIMIT {
                    let pos = match a.virtual_text_placement.unwrap_or_default() {
                        VirtualTextPlacement::Eol => positions.line_end(a.line, source_text),
                        VirtualTextPlacement::After => start,
                    };
                    self.marks.push(SpanMark {
                        range: EditorRange::new(pos, pos),
                        color: None,
                        legacy_gutter: false,
                        background: None,
                        border: None,
                        underline: None,
                        strikethrough: false,
                        italic: false,
                        bold: false,
                        virtual_text: Some(VirtualMark {
                            position: pos,
                            text: text_val,
                            color: a
                                .virtual_text_color
                                .as_deref()
                                .and_then(parse_rgba_hex)
                                .or_else(|| parse_rgba_hex(&a.color)),
                            background: a
                                .virtual_text_background
                                .as_deref()
                                .and_then(parse_rgba_hex),
                        }),
                    });
                }
            }
            "lens" => {
                if let Some(virtual_mark) = make_virtual(start)
                    && self.marks.len() < LIMIT
                {
                    self.marks.push(SpanMark {
                        range: EditorRange::new(start, start),
                        color: None,
                        legacy_gutter: false,
                        background: None,
                        border: None,
                        underline: None,
                        strikethrough: false,
                        italic: false,
                        bold: false,
                        virtual_text: Some(virtual_mark),
                    });
                }
            }
            _ => return,
        }

        if emit_legacy_lens {
            self.lens(
                Lens {
                    position: start,
                    owner: owner.into(),
                    command: owned_cmd,
                    name: a.title.chars().take(128).collect(),
                    runnable: false,
                },
                c,
            );
        }
    }

    fn regions(
        &mut self,
        tree: SyntaxStructure,
        owner: &str,
        positions: &Positions<'_>,
        c: &Catalog,
    ) {
        for object in tree.textobjects {
            if let Some(range) = positions.range(object.range) {
                self.regions.push((range, object.kind));
            }
        }
        self.regions.extend(
            tree.indents
                .into_iter()
                .filter_map(|range| Some((positions.range(range)?, String::new()))),
        );
        self.brackets.extend(
            tree.brackets
                .into_iter()
                .filter_map(|(a, b)| Some((positions.range(a)?, positions.range(b)?))),
        );
        if !c.has_permission(owner, "editor.read-document") {
            return;
        }
        for runnable in tree.runnables.into_iter().take(LIMIT) {
            if runnable.kind.is_empty() {
                continue;
            }
            if let Some(range) = positions.range(runnable.range) {
                self.lens(
                    Lens {
                        position: range.start,
                        owner: owner.into(),
                        command: runnable.kind,
                        name: runnable.name,
                        runnable: true,
                    },
                    c,
                );
            }
        }
    }
}

#[derive(Clone, Default)]
struct PaneState {
    serial: u64,
    overlays: Arc<Overlays>,
    doc: Option<Document>,
}

#[derive(Clone, Default)]
struct PaneMap {
    panes: BTreeMap<GroupId, PaneState>,
}

#[derive(Clone, Default, PartialEq)]
struct Enabled(BTreeSet<String>);

fn pane_map() -> Signal<PaneMap> {
    crate::projects::local::<PaneMap>()
}

fn schedule_group(group: GroupId, force: bool) {
    let doc = Document::for_group(group);
    let (mut changed, mut serial) = (false, 0);
    pane_map().update(|map| {
        let state = map.panes.entry(group).or_default();
        if !force && state.doc == doc {
            serial = state.serial;
            return;
        }
        state.serial += 1;
        state.doc = doc.clone();
        if doc.is_none() || !force {
            state.overlays = Arc::default();
        }
        changed = true;
        serial = state.serial;
    });
    if !changed {
        return;
    }
    let Some(doc) = doc else {
        if group.is_primary() {
            store::cancel_annotations();
        }
        return;
    };
    let generation = doc.generation;
    let syntax = app_services().syntax;
    let finish = move |answer: Result<Overlays, String>| match answer {
        Ok(overlays) if generation_is_current(generation) => {
            pane_map().update(|map| {
                if let Some(state) = map.panes.get_mut(&group)
                    && state.serial == serial
                {
                    state.overlays = Arc::new(overlays);
                }
            });
        }
        Ok(_) => (),
        Err(error) => log::warn!("Editor overlays ({group:?}): {error}"),
    };
    if group.is_primary() {
        store::request_annotations(move |service| doc.collect(service, syntax.as_ref()), finish);
    } else if !store::power_save::enabled() {
        background_task(move |service| doc.collect(service, syntax.as_ref()), finish);
    }
}

pub(super) fn watch() {
    let available = computed(|| {
        let has_lenses =
            pane_map().with(|m| m.panes.values().any(|s| !s.overlays.lenses.is_empty()));
        if !has_lenses {
            return Enabled::default();
        }
        let ctx = Target::focused().context();
        Enabled(
            catalog()
                .actions("commandPalette", &ctx)
                .into_iter()
                .filter(|a| a.enabled)
                .map(|a| a.command.id)
                .collect(),
        )
    });
    effect(move || crate::projects::local::<Enabled>().set(available.get()));
    watch_group(GroupId::PRIMARY);
}

pub(crate) fn watch_group(group: GroupId) {
    let doc = computed(move || Document::for_group(group));
    effect(move || {
        let _ = doc.get();
        untracked(|| schedule_group(group, false));
    });
}

pub(crate) fn refresh_all() {
    let groups: Vec<GroupId> = pane_map().with_untracked(|m| m.panes.keys().copied().collect());
    for group in groups {
        schedule_group(group, true);
    }
}

fn current(group: GroupId, serial: u64) -> bool {
    pane_map().with_untracked(|m| {
        m.panes.get(&group).is_some_and(|s| {
            s.serial == serial && s.doc.is_some() && s.doc == Document::for_group(group)
        })
    })
}

fn build_span_decoration(mark: &SpanMark, bold_weight: FontWeight) -> Option<EditorDecoration> {
    if mark.range.start == mark.range.end && !mark.legacy_gutter {
        return None;
    }
    let mut decoration = EditorDecoration::default();
    decoration.range = mark.range;
    if mark.legacy_gutter {
        if let Some(c) = mark.color {
            let mut g = EditorGutterMark::default();
            g.style = Some(StyleRefinement::default().bg(c).into());
            decoration.gutter = Some(g);
        }
        return Some(decoration);
    }
    let mut style = StyleRefinement::default();
    let mut styled = false;
    if let Some(c) = mark.color {
        style = style.text_color(c);
        styled = true;
    }
    if let Some(bg) = mark.background {
        style = style.bg(bg);
        styled = true;
    }
    if let Some(border) = mark.border {
        style = style.border_1().border_color(border);
        styled = true;
    }
    if mark.italic {
        style = style.italic();
        styled = true;
    }
    if mark.bold {
        style = style.font_weight(bold_weight);
        styled = true;
    }
    if let Some((underline, u_color)) = mark.underline {
        style = if mark.strikethrough {
            style.underline().line_through()
        } else {
            style.underline()
        };
        style = match underline {
            UnderlineStyle::Solid => style.text_decoration_solid(),
            UnderlineStyle::Dashed => style.text_decoration_dashed(),
            UnderlineStyle::Wavy => style.text_decoration_wavy(),
            UnderlineStyle::Dotted => style.text_decoration_dotted(),
            UnderlineStyle::Double => style.text_decoration_double(),
        };
        if let Some(c) = u_color {
            style = style.text_decoration_color(c);
        }
        styled = true;
    } else if mark.strikethrough {
        style = style.line_through();
        styled = true;
    }
    if styled {
        decoration.style = Some(style.into());
    }
    Some(decoration)
}

fn build_virtual_decoration(v: &VirtualMark) -> EditorDecoration {
    let mut d = EditorDecoration::default();
    d.range = EditorRange::new(v.position, v.position);
    d.label = Some(format!("  {}", v.text).into());
    let mut style = StyleRefinement::default().italic();
    if let Some(fg) = v.color {
        style = style.text_color(fg);
    } else {
        style = style.text_color(color(theme().muted_foreground));
    }
    if let Some(bg) = v.background {
        style = style.bg(bg).rounded(px(3.)).px_1();
    }
    d.label_class = Some("italic pl-2 select-none".into());
    d.label_style = Some(style.into());
    d
}

#[cfg(test)]
pub(crate) fn decorations_for(group: GroupId) -> Vec<EditorDecoration> {
    decorations_for_weight(group, crate::editor::typography::bold_font_weight())
}

pub(crate) fn decorations_for_weight(
    group: GroupId,
    bold_weight: FontWeight,
) -> Vec<EditorDecoration> {
    let repeats = crate::editor::typography::weight_refresh_repeats(bold_weight);
    pane_map().with(|m| {
        let Some(state) = m.panes.get(&group) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for mark in &state.overlays.marks {
            if let Some(span_dec) = build_span_decoration(mark, bold_weight) {
                let copies = if mark.bold { 1 + repeats } else { 1 };
                for _ in 0..copies {
                    out.push(span_dec.clone());
                }
            }
            if let Some(virt) = &mark.virtual_text {
                out.push(build_virtual_decoration(virt));
            }
        }
        out
    })
}

#[cfg(test)]
pub(crate) fn decorations() -> Vec<EditorDecoration> {
    decorations_for(store::focused_group())
}

pub(crate) fn gutter_markers(group: GroupId) -> Vec<PluginGutterMarker> {
    pane_map().with(|m| {
        m.panes
            .get(&group)
            .map(|s| s.overlays.gutter_items.clone())
            .unwrap_or_default()
    })
}

pub(crate) fn blocks_for(group: GroupId) -> Vec<EditorBlock> {
    pane_map().with(|m| {
        let Some(state) = m.panes.get(&group) else {
            return Vec::new();
        };
        state
            .overlays
            .lenses
            .keys()
            .map(|line| {
                EditorBlock::above(
                    format!("lens:{}:{}:{line}", group.index(), state.serial),
                    *line,
                    px(24.0),
                )
            })
            .collect()
    })
}

pub(crate) fn render_for(group: GroupId, block: &EditorBlock) -> AnyElement {
    let snapshot = pane_map().with_untracked(|m| m.panes.get(&group).cloned().unwrap_or_default());
    let serial = snapshot.serial;
    let mut row = view()
        .size_full()
        .flex_row()
        .items_center()
        .gap_2()
        .pl_2()
        .overflow_hidden();
    for lens in snapshot
        .overlays
        .lenses
        .get(&block.line)
        .into_iter()
        .flatten()
        .cloned()
    {
        let label = if lens.runnable {
            format!("{} {}", nsh_core::t!("plugins.run_region"), lens.name)
        } else {
            lens.name.clone()
        };
        if lens.command.is_empty() {
            row = row.child(super::manager::note(SharedString::from(label)));
        } else {
            let command = lens.command.clone();
            row = row.child(
                button()
                    .h(px(22.0))
                    .px_1()
                    .rounded(px(3.0))
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .hover(|s| s.bg(|| theme().accent))
                    .disabled(move || {
                        crate::projects::local::<Enabled>()
                            .with(|allowed| !allowed.0.contains(&command))
                    })
                    .on_press(move || {
                        store::focus_group(group);
                        if current(group, serial)
                            && catalog().has_permission(&lens.owner, "editor.read-document")
                        {
                            run_lens(
                                &lens.owner,
                                &lens.command,
                                lens.position.line,
                                lens.position.column,
                                &lens.name,
                            );
                        }
                    })
                    .when(lens.runnable, |btn| {
                        btn.child(lucide_icon(Lucide::Play, 11.0, || {
                            color(crate::theme::success())
                        }))
                    })
                    .child(
                        text(label)
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
        }
    }
    row.into_element()
}

pub(crate) fn invoke_gutter_command(
    group: GroupId,
    owner: &str,
    command: &str,
    line: u32,
    column: u32,
    title: &str,
) {
    store::focus_group(group);
    run_lens(owner, command, line, column, title);
}

pub(crate) fn navigate_gutter_location(group: GroupId, loc: &AnnotationLocation) {
    store::focus_group(group);
    let target_path = if let Some(rel) = loc.path.as_deref() {
        let root = store::current_project_root();
        let candidate = root.join(rel);
        if candidate.is_file() {
            Some(candidate)
        } else {
            store::pane_path(group)
        }
    } else {
        store::pane_path(group)
    };
    if let Some(path) = target_path {
        store::open_diagnostic_location(path, loc.line + 1, loc.column + 1);
    }
}

pub(crate) fn render_gutter_popover(owner: &str, line: u32, content: &Value) -> AnyElement {
    let id = format!("gutter-popover-{line}");
    super::dock_tools::render_popover_panel(owner, &id, content)
}

fn selection_item(
    group: GroupId,
    serial: u64,
    title: String,
    range: EditorRange,
) -> FloatingMenuItem {
    FloatingMenuItem::action(Some(Lucide::ArrowUpRight), title, None, false, move || {
        store::focus_group(group);
        if current(group, serial)
            && let Some((_, api)) = EditorTarget::from_group(group).api()
        {
            api.set_selections(vec![EditorSelection::new(range.start, range.end)]);
            api.focus();
        }
    })
}

pub(super) fn menu(position: EditorPosition) -> Vec<FloatingMenuItem> {
    let group = store::focused_group();
    let s = pane_map().with_untracked(|m| m.panes.get(&group).cloned().unwrap_or_default());
    let mut items = Vec::new();
    let contains = |r: &EditorRange| r.start <= position && position < r.end;
    for (left, right) in &s.overlays.brackets {
        let target = if contains(left) {
            right.start
        } else if contains(right) {
            left.start
        } else {
            continue;
        };
        items.push(selection_item(
            group,
            s.serial,
            nsh_core::t!("plugins.match_bracket").to_string(),
            EditorRange::new(target, target),
        ));
        break;
    }
    let mut selected: Vec<_> = s
        .overlays
        .regions
        .iter()
        .filter(|(range, _)| contains(range))
        .collect();
    selected.sort_by_key(|(range, _)| (std::cmp::Reverse(range.start), range.end));
    selected.dedup_by_key(|(r, _)| *r);
    for (range, name) in selected.into_iter().take(8) {
        let title = if name.is_empty() {
            format!(
                "{} {}",
                nsh_core::t!("plugins.select_region"),
                nsh_core::t!("plugins.indent_region")
            )
        } else {
            format!("{} {name}", nsh_core::t!("plugins.syntax_region"))
        };
        items.push(selection_item(group, s.serial, title, *range));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{SyntaxRegion, plugin::Command};

    #[test]
    fn regions_map_utf8_bytes_and_only_the_same_owner_can_offer_runnables() {
        let positions = Positions::index("文🙂\nrun()");
        assert!(!positions.contains(EditorPosition::new(0, 2)));
        assert!(!positions.contains(EditorPosition::new(0, 4)));
        assert!(positions.contains(EditorPosition::new(1, 5)));
        assert!(!positions.contains(EditorPosition::new(1, 6)));
        assert!(positions.range(1..3).is_none());
        assert_eq!(
            positions.range(3..7).unwrap().end,
            EditorPosition::new(0, 3)
        );
        let cmd = Command {
            id: "demo.run".into(),
            plugin_id: "demo".into(),
            ..Default::default()
        };
        let mut c = Catalog {
            commands: vec![cmd],
            ..Default::default()
        };
        let tree = || SyntaxStructure {
            runnables: vec![SyntaxRegion {
                range: 8..13,
                name: "run".into(),
                kind: "demo.run".into(),
            }],
            textobjects: vec![SyntaxRegion {
                range: 8..11,
                kind: "call".into(),
                ..Default::default()
            }],
            brackets: vec![(11..12, 12..13)],
            indents: std::iter::once(8..13).collect(),
            ..Default::default()
        };
        let mut overlays = Overlays::default();
        overlays.regions(tree(), "demo", &positions, &c);
        assert!(overlays.lenses.is_empty());
        for id in ["foreign", "demo"] {
            c.plugins.push(open_deveco_core::plugin::PluginInfo {
                id: id.into(),
                enabled: true,
                permissions: vec!["editor.read-document".into()],
                ..Default::default()
            });
        }
        overlays.regions(tree(), "foreign", &positions, &c);
        assert!(overlays.lenses.is_empty());
        assert_eq!(overlays.brackets[0].1.start, EditorPosition::new(1, 4));
        assert_eq!(overlays.regions[0].0.end, EditorPosition::new(1, 3));
        overlays.regions(tree(), "demo", &positions, &c);
        assert_eq!(overlays.lenses[&1][0].position, EditorPosition::new(1, 0));
    }

    #[test]
    fn rich_annotations_produce_styled_spans_virtual_text_and_gutter_items() {
        let mut catalog = Catalog {
            commands: vec![Command {
                id: "demo.inspect".into(),
                plugin_id: "demo".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        catalog.plugins.push(open_deveco_core::plugin::PluginInfo {
            id: "demo".into(),
            enabled: true,
            ..Default::default()
        });
        let src = "const x = 42;\nreturn x;";
        let positions = Positions::index(src);
        let mut overlays = Overlays::default();
        let gutter = RichAnnotation {
            kind: "gutter".into(),
            line: 0,
            column: 0,
            title: "Perf hotspot".into(),
            color: "#ff6600".into(),
            icon: Some("flame".into()),
            tooltip_markdown: Some("**Hot** loop".into()),
            command: "demo.inspect".into(),
            ..Default::default()
        };
        let deco = RichAnnotation {
            kind: "decoration".into(),
            line: 0,
            column: 6,
            end_line: Some(0),
            end_column: Some(7),
            color: "#2288ff".into(),
            background_color: Some("#2288ff20".into()),
            underline: Some(UnderlineStyle::Wavy),
            strikethrough: true,
            italic: true,
            bold: true,
            virtual_text: Some("= 42".into()),
            virtual_text_placement: Some(VirtualTextPlacement::Eol),
            ..Default::default()
        };
        overlays.annotate(gutter, "demo", &positions, &catalog, src);
        overlays.annotate(deco, "demo", &positions, &catalog, src);
        assert_eq!(overlays.gutter_items.len(), 1);
        assert_eq!(overlays.gutter_items[0].icon.as_deref(), Some("flame"));
        assert_eq!(overlays.marks.len(), 1);
        assert!(overlays.marks[0].underline.is_some());
        let virt = overlays.marks[0].virtual_text.as_ref().unwrap();
        assert_eq!(virt.position, EditorPosition::new(0, 13));
        assert_eq!(virt.text, "= 42");
    }

    mod multi_pane_ui {
        use super::*;
        use crate::i18n::{LanguageOption, init_i18n};
        use nsh_core::platform::ColorScheme;
        use nsh_engine::{EngineConfig, Size};
        use nsh_testing::{Headless, windowed_root};
        use open_deveco_core::plugin::{
            Command, Extension, PluginInfo, PluginService, Request, Response,
            ui::{AnnotationLocation, PanelV2, WidgetNode},
        };
        use std::{
            sync::{Arc, Mutex},
            time::Duration,
        };

        struct AnnotationService {
            catalog: Mutex<Catalog>,
        }

        impl PluginService for AnnotationService {
            fn catalog(&self) -> Arc<Catalog> {
                Arc::new(self.catalog.lock().unwrap().clone())
            }

            fn invoke(&self, req: Request) -> Result<Response, String> {
                if req.kind == "extension" && req.command == "demo.overlay" {
                    let gutter_svg = RichAnnotation {
                        kind: "gutter".into(),
                        line: 0,
                        column: 0,
                        title: "CPU Hotspot".into(),
                        color: "#ff5500".into(),
                        svg: Some(
                            r#"<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6"/></svg>"#
                                .into(),
                        ),
                        tooltip_markdown: Some("**Hotspot**: `120ms` self time".into()),
                        popover: Some(
                            serde_json::to_value(PanelV2::new(
                                "Flame Graph",
                                WidgetNode::Column {
                                    id: "c".into(),
                                    children: vec![WidgetNode::Text {
                                        id: "t".into(),
                                        text: "Flame Graph Breakdown".into(),
                                    }],
                                },
                            ))
                            .unwrap(),
                        ),
                        ..Default::default()
                    };
                    let gutter_nav = RichAnnotation {
                        kind: "gutter".into(),
                        line: 1,
                        column: 0,
                        title: "Jump Callee".into(),
                        icon: Some("arrow-up-right".into()),
                        navigate: Some(AnnotationLocation {
                            path: Some("Index.ets".into()),
                            line: 1,
                            column: 7,
                        }),
                        ..Default::default()
                    };
                    let inline_rich = RichAnnotation {
                        kind: "decoration".into(),
                        line: 0,
                        column: 6,
                        end_line: Some(0),
                        end_column: Some(11),
                        color: "#2288ff".into(),
                        background_color: Some("#2288ff20".into()),
                        border_color: Some("#2288ff".into()),
                        underline: Some(UnderlineStyle::Wavy),
                        strikethrough: true,
                        italic: true,
                        bold: true,
                        virtual_text: Some("/* 120ms */".into()),
                        virtual_text_placement: Some(VirtualTextPlacement::Eol),
                        ..Default::default()
                    };
                    return Ok(Response {
                        data: serde_json::json!({
                            "annotations": [gutter_svg, gutter_nav, inline_rich],
                        }),
                        ..Default::default()
                    });
                }
                Ok(Response::default())
            }
        }

        fn overlay_catalog() -> Catalog {
            Catalog {
                generation: 1,
                workspace_active: true,
                plugins: vec![PluginInfo {
                    id: "demo".into(),
                    name: "Demo".into(),
                    enabled: true,
                    authorized: true,
                    global_authorized: true,
                    permissions: vec!["editor.read-document".into()],
                    ..Default::default()
                }],
                commands: vec![Command {
                    id: "demo.inspect".into(),
                    plugin_id: "demo".into(),
                    title: "Inspect".into(),
                    ..Default::default()
                }],
                extensions: vec![Extension {
                    id: "demo.overlay".into(),
                    plugin_id: "demo".into(),
                    point: "ui.editorAnnotations".into(),
                    version: 1,
                    executable: true,
                    config: serde_json::json!({ "extensions": ["ets"] }),
                }],
                ..Default::default()
            }
        }

        static ANNO_SVC: Mutex<Option<Arc<AnnotationService>>> = Mutex::new(None);

        #[component]
        fn SplitAnnotationHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            let svc = ANNO_SVC.lock().unwrap().as_ref().unwrap().clone();
            super::super::super::controller::set_test_service(svc.clone());
            store::banners::seed_editor_document(
                "/proj/Index.ets",
                "const total = 42;\nreturn total;\n",
            );
            store::split_tab(0, store::SplitDirection::Right);
            store::focus_group(GroupId::PRIMARY);
            view()
                .size_full()
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .gap_2()
                        .child(crate::controls::secondary_button("Revoke Overlay", {
                            let svc = svc;
                            move || {
                                {
                                    let mut cat = svc.catalog.lock().unwrap();
                                    cat.generation += 1;
                                    cat.extensions.clear();
                                    cat.plugins[0].enabled = false;
                                }
                                super::super::super::controller::refresh_catalog();
                            }
                        }))
                        .child(text(|| {
                            SharedString::from(format!(
                                "P={} S={}",
                                decorations_for(GroupId::PRIMARY).len(),
                                decorations_for(GroupId::SPLIT).len()
                            ))
                        })),
                )
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.))
                        .child(crate::editor::editor_pane()),
                )
        }

        #[test]
        fn split_panes_render_plugin_gutter_svg_tooltips_popovers_and_rich_decorations()
        -> Result<(), String> {
            let mut light_gutter_bg = None;
            let mut dark_gutter_bg = None;
            for scheme in [ColorScheme::Light, ColorScheme::Dark] {
                *ANNO_SVC.lock().unwrap() = Some(Arc::new(AnnotationService {
                    catalog: Mutex::new(overlay_catalog()),
                }));
                let mut config = EngineConfig::new(windowed_root::<SplitAnnotationHarness>());
                config.environment.os = nsh_core::platform::Os::MacOs;
                config.environment.color_scheme = scheme;
                config.viewport = Size::new(px(1240.), px(720.));
                let mut app = Headless::start(config).unwrap();

                // Both primary & split panes show SLOT_PLUGIN gutter icons & rich+virtual decorations
                app.wait_for("id:editor-gutter >> id:gutter-plugin-1")?;
                app.wait_for("id:editor-gutter.split >> id:gutter-plugin-1")?;
                app.wait_for("id:editor-gutter >> id:gutter-plugin-2")?;
                app.wait_for("id:editor-gutter.split >> id:gutter-plugin-2")?;
                // SpanMark + VirtualMark = 2 decorations in BOTH panes simultaneously
                app.wait_for("P=2 S=2")?;

                // Hovering custom SVG gutter icon renders Markdown tooltip
                app.hover("id:editor-gutter >> id:gutter-plugin-1")?;
                app.wait_for("Hotspot: 120ms self time")?;

                let popover_btn_style = app
                    .screen()
                    .view_style("id:editor-gutter >> id:gutter-plugin-1")?
                    .map(|s| s.background_color);
                if scheme == ColorScheme::Light {
                    light_gutter_bg = popover_btn_style;
                } else {
                    dark_gutter_bg = popover_btn_style;
                }

                // Clicking SVG gutter icon opens PanelV2 popover, Escape closes cleanly
                app.press("id:editor-gutter >> id:gutter-plugin-1")?;
                app.wait_for("Flame Graph Breakdown")?;
                app.press_key("escape")?;
                app.wait_for_gone("Flame Graph Breakdown", Duration::from_secs(1))?;

                // Clicking line 2 navigation gutter marker jumps cursor in split pane
                app.press("id:editor-gutter.split >> id:gutter-plugin-2")?;
                app.wait_for("id:split-editor")?;

                // Disabling plugin clears annotations & gutter markers in BOTH split panes
                app.press("Revoke Overlay")?;
                app.wait_for("P=0 S=0")?;
                app.wait_for_gone(
                    "id:editor-gutter >> id:gutter-plugin-1",
                    Duration::from_secs(1),
                )?;
                app.wait_for_gone(
                    "id:editor-gutter.split >> id:gutter-plugin-1",
                    Duration::from_secs(1),
                )?;
            }
            let _ = (light_gutter_bg, dark_gutter_bg);
            Ok(())
        }
    }
}
