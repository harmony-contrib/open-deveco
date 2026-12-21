//! Document overlays are computed from a bounded snapshot on the worker.
//! Keep byte / UTF-16 conversion, action ownership and NSH rendering separate.
use std::{
    collections::BTreeMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    controls::{FloatingMenuItem, button, lucide_icon},
    icons::Lucide,
    services::app_services,
    store,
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
    plugin::{Annotation, Catalog, Extension, PluginService, Request},
};

use super::{EditorTarget, Target, commands::run_lens, controller::catalog};

const POINT: &str = "ui.editorAnnotations";
const LIMIT: usize = 256;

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
    target: EditorTarget,
    generation: u64,
    path: PathBuf,
    text: SharedString,
    providers: Vec<String>,
    grammar: Option<(String, String)>,
}

impl Document {
    fn active() -> Option<Self> {
        let c = catalog();
        if store::current_screen() != store::AppScreen::Workspace || !super::source_open() {
            return None;
        }
        let file = store::plugin_file(store::active_file_index()?)?;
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
            target: EditorTarget::active(),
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
                serde_json::from_value::<Vec<Annotation>>(response.data["annotations"].take())
                    .map_err(|e| e.to_string())
            });
            match response {
                Ok(items) => {
                    for item in items.into_iter().take(LIMIT) {
                        overlays.annotate(item, &ext.plugin_id, &positions, &c);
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
    marks: Vec<(EditorRange, u32, bool)>,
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

    fn annotate(&mut self, a: Annotation, owner: &str, positions: &Positions<'_>, c: &Catalog) {
        let start = EditorPosition::new(a.line, a.column);
        if !positions.contains(start) {
            return;
        }
        match a.kind.as_str() {
            "decoration" | "gutter" => {
                let end = match (a.end_line, a.end_column) {
                    (Some(line), Some(col)) => EditorPosition::new(line, col),
                    (None, None) if a.kind == "gutter" => start,
                    _ => return,
                };
                if end < start
                    || (end == start && a.kind == "decoration")
                    || !positions.contains(end)
                {
                    return;
                }
                let rgb = a
                    .color
                    .strip_prefix('#')
                    .filter(|s| s.len() == 6)
                    .and_then(|s| u32::from_str_radix(s, 16).ok())
                    .unwrap_or(0x188080);
                if self.marks.len() < LIMIT {
                    self.marks
                        .push((EditorRange::new(start, end), rgb, a.kind == "gutter"));
                }
            }
            "lens" => (),
            _ => return,
        }
        if !a.title.trim().is_empty() {
            self.lens(
                Lens {
                    position: start,
                    owner: owner.into(),
                    command: a.command,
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
struct State {
    serial: u64,
    overlays: Arc<Overlays>,
    doc: Option<Document>,
}

#[derive(Clone, Default, PartialEq)]
struct Enabled(std::collections::BTreeSet<String>);

pub(super) fn watch() {
    // Share one context across visible blocks and re-evaluate enable_when
    // when a command's selection requirement changes.
    let available = computed(|| {
        if crate::projects::local::<State>().with(|s| s.overlays.lenses.is_empty()) {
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
    let active = computed(Document::active);
    effect(move || {
        let doc = active.get();
        untracked(|| {
            crate::projects::local::<State>().update(|state| {
                state.serial += 1;
                state.doc = doc.clone();
                state.overlays = Arc::default();
            });
            let Some(doc) = doc else {
                store::cancel_annotations();
                return;
            };
            let generation = doc.generation;
            let syntax = app_services().syntax;
            store::request_annotations(
                move |service| doc.collect(service, syntax.as_ref()),
                move |answer| match answer {
                    Ok(overlays) if super::controller::generation_is_current(generation) => {
                        crate::projects::local::<State>()
                            .update(|s| s.overlays = Arc::new(overlays))
                    }
                    Ok(_) => (),
                    Err(error) => log::warn!("Editor overlays: {error}"),
                },
            );
        });
    });
}

fn current(serial: u64) -> bool {
    crate::projects::local::<State>()
        .with_untracked(|s| s.serial == serial && s.doc.is_some() && s.doc == Document::active())
}

pub(crate) fn decorations() -> Vec<EditorDecoration> {
    crate::projects::local::<State>().with(|s| {
        s.overlays
            .marks
            .iter()
            .map(|(range, color, gutter)| {
                let mut decoration = EditorDecoration::default();
                decoration.range = *range;
                if *gutter {
                    let mut mark = EditorGutterMark::default();
                    mark.style = Some(StyleRefinement::default().bg(rgb(*color)).into());
                    decoration.gutter = Some(mark);
                } else {
                    decoration.style =
                        Some(StyleRefinement::default().text_color(rgb(*color)).into());
                }
                decoration
            })
            .collect()
    })
}

pub(crate) fn blocks() -> Vec<EditorBlock> {
    crate::projects::local::<State>().with(|s| {
        s.overlays
            .lenses
            .keys()
            .map(|line| EditorBlock::above(format!("lens:{}:{line}", s.serial), *line, px(24.0)))
            .collect()
    })
}

pub(crate) fn render(block: &EditorBlock) -> AnyElement {
    let snapshot = crate::projects::local::<State>().get_untracked();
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
                        if current(serial)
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

fn selection_item(serial: u64, title: String, range: EditorRange) -> FloatingMenuItem {
    FloatingMenuItem::action(Some(Lucide::ArrowUpRight), title, None, false, move || {
        if current(serial)
            && let Some((_, api)) = EditorTarget::active().api()
            && api.value() == store::format::display(store::active_content()).as_str()
        {
            api.set_selections(vec![EditorSelection::new(range.start, range.end)]);
            api.focus();
        }
    })
}

pub(super) fn menu(position: EditorPosition) -> Vec<FloatingMenuItem> {
    let s = crate::projects::local::<State>().get_untracked();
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
        items.push(selection_item(s.serial, title, *range));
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
}
