//! The gutter reads the same project index and immutable buffers as the editor.
//! Decoration requests never change the active document or publish an actions menu.
use super::{requests::Query, *};
use open_deveco_core::{TextPosition, TextRange};

pub(crate) fn document(split: bool) -> Option<(PathBuf, SharedString, u64)> {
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

pub(crate) fn lightbulb(split: bool) -> Signal<Option<TextRange>> {
    let query = if split {
        Query::LightbulbSplit
    } else {
        Query::LightbulbPrimary
    };
    let request = computed(move || {
        if split_focused() != split || showing_actions() {
            return None;
        }
        let (path, text) = active_file_snapshot()?;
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
