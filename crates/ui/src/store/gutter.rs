//! The gutter reads the same project index and immutable buffers as the editor.
//! Decoration requests never change the active document or publish an actions menu.
use super::{requests::Query, *};
use open_deveco_core::{TextPosition, TextRange};

pub(crate) fn document(split: impl Into<GroupId>) -> Option<(PathBuf, SharedString, u64)> {
    let split = split.into();
    state().with(|s| {
        let file = s.files.get(s.pane_index(split)?)?;
        Some((
            file.full_path.clone(),
            file.content.clone()?,
            s.preview_revision,
        ))
    })
}

fn lookup<'a>(entries: &'a [ResourceEntry], module: &str, expr: &str) -> Option<&'a ResourceEntry> {
    let qualified = expr.strip_prefix("$r('[").and_then(|s| s.split_once("]."));
    let canonical;
    let expr = if let Some((_, suffix)) = qualified {
        canonical = format!("$r('app.{suffix}");
        canonical.as_str()
    } else {
        expr
    };
    // ProjectService returns the index ordered by expression and qualifier.
    let first = entries.partition_point(|e| e.resource_expr.as_str() < expr);
    entries[first..]
        .iter()
        .take_while(|e| e.resource_expr == expr)
        .filter(|e| qualified.is_none_or(|(name, _)| name == e.module_name))
        .min_by_key(|e| (e.module_name != module, e.qualifier != "base"))
}

pub(crate) fn resource(path: &std::path::Path, expr: &str) -> Option<ResourceEntry> {
    state().with_untracked(|s| {
        let module = s
            .project
            .modules
            .iter()
            .filter(|m| path.starts_with(&m.root))
            .max_by_key(|m| m.root.components().count())
            .map_or("AppScope", |m| m.name.as_str());
        lookup(&s.resources, module, expr).cloned()
    })
}

pub(crate) fn lightbulb(split: impl Into<GroupId>) -> Signal<Option<TextRange>> {
    let group = split.into();
    let query = if group.is_primary() {
        Query::LightbulbPrimary
    } else {
        Query::LightbulbSplit
    };
    let request = computed(move || {
        if focused_group() != group || showing_actions() {
            return None;
        }
        let (path, text) = active_file_snapshot_in(group)?;
        if text.is_empty() || text.len() > 1024 * 1024 {
            return None;
        }
        let (line, mut column) = cursor_position();
        if line == 0 && text.starts_with('\u{feff}') {
            column += 1;
        }
        let pos = TextPosition { line, column };
        Some((
            path,
            text,
            TextRange {
                start: pos,
                end: pos,
            },
        ))
    });
    let available = signal(None);
    nsh_core::element::cleanup(move || query.cancel());
    effect(move || {
        let snapshot = request.get();
        untracked(|| {
            query.cancel();
            available.set(None);
            let Some((path, text, range)) = snapshot else {
                return;
            };
            let lsp = app_services().lsp;
            query.schedule(
                move |_, _| {
                    lsp.code_actions(&path, &text, range)
                        .map(|actions| !actions.is_empty())
                        .map_err(|e| e.to_string())
                },
                move |answer| match answer {
                    Ok(true) => available.set(Some(range)),
                    Ok(false) => {}
                    Err(e) => log::debug!("Code actions at caret: {e}"),
                },
            );
        });
    });
    available
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_uses_current_module_and_prefers_base_qualifier() {
        let expr = "$r('app.color.tint')";
        let entries = [("entry", "base"), ("feature", "base"), ("feature", "dark")].map(
            |(module, qualifier)| ResourceEntry {
                name: "tint".into(),
                kind: "color".into(),
                module_name: module.into(),
                qualifier: qualifier.into(),
                resource_expr: expr.into(),
                value: "#AA33BB".into(),
                file_path: "color.json".into(),
                line: 1,
            },
        );
        assert_eq!(lookup(&entries, "feature", expr), Some(&entries[1]));
        assert_eq!(
            lookup(&entries, "entry", "$r('[feature].color.tint')"),
            Some(&entries[1])
        );
        assert_eq!(
            lookup(&entries, "feature", "$r('[unknown].color.tint')"),
            None
        );
        assert_eq!(lookup(&entries, "feature", "$r('app.color.missing')"), None);
    }
}

// ---------------------------------------------------------------------------
// Persistent gutter providers. Parse results stay while a same-file buffer is
// edited and are replaced once the new revision finishes on the worker.

use open_deveco_core::{GutterNavigationMarker, GutterPreviewMarker, GutterTestMarker};

#[derive(Clone, Default, PartialEq)]
pub(crate) struct MarkerSet {
    pub path: PathBuf,
    pub tests: Vec<GutterTestMarker>,
    pub previews: Vec<GutterPreviewMarker>,
    pub navigation: Vec<GutterNavigationMarker>,
}

#[derive(Clone, Default)]
struct MarkerState(std::collections::HashMap<GroupId, MarkerSet>);

pub(crate) fn markers(split: impl Into<GroupId>) -> MarkerSet {
    let split = split.into();
    crate::projects::local::<MarkerState>().with(|s| s.0.get(&split).cloned().unwrap_or_default())
}

fn same_document(split: GroupId, path: &std::path::Path, text: &str) -> bool {
    document(split).is_some_and(|(current, raw, _)| {
        current == path && crate::store::format::display(raw).as_str() == text
    })
}

fn merge_tests(mut items: Vec<GutterTestMarker>) -> Vec<GutterTestMarker> {
    items.sort_by_key(|m| (m.line, m.column, m.kind as u8));
    items.dedup_by(|a, b| {
        a.line == b.line && a.kind == b.kind && a.name == b.name && a.suite == b.suite
    });
    items.truncate(512);
    items
}

fn merge_previews(mut items: Vec<GutterPreviewMarker>) -> Vec<GutterPreviewMarker> {
    items.sort_by_key(|m| (m.line, m.column, m.kind as u8));
    items.dedup_by(|a, b| {
        a.line == b.line && a.kind == b.kind && a.component == b.component && a.title == b.title
    });
    items.truncate(256);
    items
}

fn merge_navigation(mut items: Vec<GutterNavigationMarker>) -> Vec<GutterNavigationMarker> {
    items.sort_by_key(|m| (m.line, m.column, m.kind as u8));
    let mut out: Vec<GutterNavigationMarker> = Vec::new();
    for item in items.drain(..) {
        if let Some(existing) = out
            .iter_mut()
            .find(|m| m.line == item.line && m.kind == item.kind)
        {
            for target in item.targets {
                if !existing
                    .targets
                    .iter()
                    .any(|t| t.file == target.file && t.range.start == target.range.start)
                {
                    existing.targets.push(target);
                }
            }
        } else {
            out.push(item);
        }
    }
    out.truncate(512);
    out
}

pub(crate) fn watch_markers(split: impl Into<GroupId>) {
    let split = split.into();
    let lane = if split.is_primary() {
        Query::GutterPrimary
    } else {
        Query::GutterSplit
    };
    let doc = computed(move || {
        let (path, text, _) = document(split)?;
        Some((path, crate::store::format::display(text)))
    });
    effect(move || {
        let snapshot = doc.get();
        untracked(|| {
            lane.cancel();
            let Some((path, text)) = snapshot else {
                crate::projects::local::<MarkerState>().update(|s| {
                    s.0.insert(split, MarkerSet::default());
                });
                return;
            };
            let previous = crate::projects::local::<MarkerState>()
                .with_untracked(|s| s.0.get(&split).cloned().unwrap_or_default());
            if previous.path != path {
                // A file switch must never show markers from the previous file.
                crate::projects::local::<MarkerState>().update(|s| {
                    s.0.insert(
                        split,
                        MarkerSet {
                            path: path.clone(),
                            ..Default::default()
                        },
                    );
                });
            }
            let services = app_services();
            let syntax = services.syntax.clone();
            let lsp = services.lsp.clone();
            let worker_path = path.clone();
            let worker_text = text.clone();
            let guard_path = path.clone();
            let guard_text = text.clone();
            lane.schedule(
                move |_, ticket| {
                    let mut tests = syntax
                        .gutter_tests(&worker_path, &worker_text)
                        .unwrap_or_else(|e| {
                            log::debug!("Gutter tests: {e}");
                            Vec::new()
                        });
                    if let Ok(extra) = lsp.gutter_tests(&worker_path, &worker_text) {
                        tests.extend(extra);
                    }
                    let mut previews = syntax
                        .gutter_previews(&worker_path, &worker_text)
                        .unwrap_or_else(|e| {
                            log::debug!("Gutter previews: {e}");
                            Vec::new()
                        });
                    if let Ok(extra) = lsp.gutter_previews(&worker_path, &worker_text) {
                        previews.extend(extra);
                    }
                    let navigation = lsp
                        .gutter_navigation(&worker_path, &worker_text)
                        .unwrap_or_else(|e| {
                            log::debug!("Gutter navigation: {e}");
                            Vec::new()
                        });
                    if ticket.cancelled() {
                        return Err("superseded gutter query".into());
                    }
                    Ok(MarkerSet {
                        path: worker_path,
                        tests: merge_tests(tests),
                        previews: merge_previews(previews),
                        navigation: merge_navigation(navigation),
                    })
                },
                move |result| {
                    if let Ok(set) = result
                        && same_document(split, &guard_path, &guard_text)
                    {
                        crate::projects::local::<MarkerState>().update(|s| {
                            s.0.insert(split, set);
                        });
                    }
                },
            );
        });
    });
}
