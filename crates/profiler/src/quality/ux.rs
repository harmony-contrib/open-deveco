use super::report::Run;
use open_deveco_core::{
    AppAnalyzerCategory, QualityRule as Rule, QualitySource, UiInspectorNode, UiRect, UxViolation,
};
use std::{collections::HashSet, path::Path};

pub(super) fn attr<'a>(node: &'a UiInspectorNode, keys: &[&str]) -> Option<&'a str> {
    node.attributes
        .iter()
        .filter(|(k, _)| keys.iter().any(|s| k.eq_ignore_ascii_case(s)))
        .map(|(_, v)| v.trim())
        .find(|v| !v.is_empty() && *v != "null")
}

fn source(node: &UiInspectorNode, root: &Path) -> Option<QualitySource> {
    if !root.is_absolute() {
        return None;
    }
    let location = attr(
        node,
        &["source", "sourceLocation", "debugLine", "$debugLine"],
    )?;
    let mut fields = location.rsplitn(3, ':');
    let column = fields.next()?.parse::<usize>().ok()?.max(1);
    let line = fields.next()?.parse::<usize>().ok()?.max(1);
    let source = Path::new(fields.next()?);
    // Device traces can record the ordinary drive path while the local
    // canonical project root uses the Windows verbatim prefix.
    let source = if source.is_absolute() && !source.starts_with(root) {
        let workspace = open_deveco_core::path::canonicalize_clean(root).ok()?;
        source.strip_prefix(workspace).ok()?
    } else {
        source
    };
    if source
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let path = root.join(source).canonicalize().ok()?;
    if !path.is_file()
        || !matches!(
            path.extension()?.to_str()?,
            "ets" | "ts" | "js" | "hml" | "cpp" | "rs"
        )
    {
        return None;
    }
    Some(QualitySource {
        path: path.strip_prefix(root).ok()?.to_owned(),
        line,
        column,
    })
}

fn luminance(color: &str) -> Option<f64> {
    let hex = color.strip_prefix('#')?;
    if !hex.is_ascii() {
        return None;
    }
    let rgb = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 => hex.to_owned(),
        8 if hex[..2].eq_ignore_ascii_case("ff") => hex[2..].to_owned(),
        _ => return None,
    };
    let channel = |i| {
        let v = u8::from_str_radix(&rgb[i..i + 2], 16).ok()? as f64 / 255.;
        Some(if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        })
    };
    Some(0.2126 * channel(0)? + 0.7152 * channel(2)? + 0.0722 * channel(4)?)
}

fn contrast(n: &UiInspectorNode) -> Option<f64> {
    let a = luminance(attr(n, &["fontColor", "textColor", "color"])?)?;
    let b = luminance(attr(n, &["backgroundColor", "background"])?)?;
    Some((a.max(b) + 0.05) / (a.min(b) + 0.05))
}

pub(super) fn valid(r: UiRect) -> bool {
    r.left < r.right && r.top < r.bottom
}

fn outside(a: UiRect, b: UiRect) -> bool {
    a.left < b.left || a.top < b.top || a.right > b.right || a.bottom > b.bottom
}

fn stretched(n: &UiInspectorNode, r: UiRect) -> Option<bool> {
    if !attr(n, &["objectFit", "imageFit"])?.eq_ignore_ascii_case("fill") {
        return None;
    }
    let w = attr(n, &["sourceWidth", "intrinsicWidth"])?
        .parse::<u32>()
        .ok()?;
    let h = attr(n, &["sourceHeight", "intrinsicHeight"])?
        .parse::<u32>()
        .ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    let ratio =
        (r.right as f64 - r.left as f64) * h as f64 / ((r.bottom as f64 - r.top as f64) * w as f64);
    Some((ratio - 1.).abs() > 0.05)
}

pub(super) fn inspect(run: &mut Run<'_>, root: &Path, density: Option<f64>) {
    use Rule::*;
    let mut counts = [None; 6];
    let rules = [Touch, Accessibility, Overlap, Clipping, Contrast, Stretch];
    for (page, screen) in run.report.pages.iter().enumerate() {
        let viewport = UiRect {
            left: 0,
            top: 0,
            right: screen.screen_width as i32,
            bottom: screen.screen_height as i32,
        };
        let mut parents = Vec::<usize>::new();
        let mut siblings = Vec::new();
        let mut overlaps = HashSet::new();
        for (index, n) in screen.nodes.iter().enumerate() {
            parents.truncate(n.depth);
            let parent = parents.last().copied();
            parents.push(index);
            if n.visible
                && (n.clickable || !n.text.is_empty())
                && let Some(r) = n.rect.filter(|r| valid(*r))
            {
                siblings.push((parent, index, r));
            }
        }
        siblings.sort_by_key(|(parent, _, r)| (*parent, r.left));
        for (i, (parent, a, r)) in siblings.iter().enumerate() {
            for (other, b, s) in &siblings[i + 1..] {
                if parent != other || s.left >= r.right {
                    break;
                }
                if s.top < r.bottom && s.bottom > r.top {
                    overlaps.insert(*a);
                    overlaps.insert(*b);
                }
            }
        }
        parents.clear();
        for (index, n) in screen.nodes.iter().enumerate() {
            parents.truncate(n.depth);
            let parent = parents.last().map(|&p| &screen.nodes[p]);
            parents.push(index);
            if !n.visible {
                continue;
            }
            let rect = n.rect.filter(|r| valid(*r));
            let mut assess = |i: usize, bad: bool| {
                *counts[i].get_or_insert(0usize) += usize::from(bad);
                if bad {
                    run.report.violations.push(UxViolation {
                        page,
                        node: index,
                        rule: rules[i],
                        component: n.widget_type.clone(),
                        rect: rect.unwrap_or_default(),
                        source: source(n, root),
                    });
                }
            };
            if n.clickable {
                assess(
                    1,
                    attr(
                        n,
                        &[
                            "accessibilityText",
                            "accessibility-text",
                            "contentDescription",
                            "description",
                        ],
                    )
                    .is_none(),
                );
                if let (Some(r), Some(d)) = (rect, density) {
                    assess(
                        0,
                        (r.right as f64 - r.left as f64) < 48. * d
                            || (r.bottom as f64 - r.top as f64) < 48. * d,
                    );
                }
            }
            if let Some(r) = rect {
                if n.clickable || !n.text.is_empty() {
                    assess(2, overlaps.contains(&index));
                }
                if valid(viewport) {
                    let clipped = parent.is_some_and(|p| {
                        attr(p, &["clip", "clipToBounds"]) == Some("true")
                            && p.rect.is_some_and(|q| valid(q) && outside(r, q))
                    });
                    assess(
                        3,
                        outside(r, viewport)
                            || clipped
                            || attr(n, &["isEllipsized", "textTruncated", "isTextOverflow"])
                                == Some("true"),
                    );
                }
                if let Some(bad) = stretched(n, r) {
                    assess(5, bad)
                }
            }
            if !n.text.is_empty()
                && let Some(ratio) = contrast(n)
            {
                assess(4, ratio < 4.5);
            }
        }
    }
    for (rule, count) in rules.into_iter().zip(counts) {
        run.check(AppAnalyzerCategory::Ux, rule, count.map(|v| v as f64), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_must_stay_inside_the_project_and_label_aliases_can_supply_text() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        std::fs::write(root.join("Page.ets"), "").unwrap();
        let mut node = UiInspectorNode {
            attributes: vec![
                ("accessibilityText".into(), String::new()),
                ("description".into(), "Save".into()),
                ("$debugLine".into(), "Page.ets:4:2".into()),
            ],
            ..Default::default()
        };
        assert_eq!(
            attr(&node, &["accessibilityText", "description"]),
            Some("Save")
        );
        let location = source(&node, &root).unwrap();
        assert_eq!(location.path, Path::new("Page.ets"));
        assert_eq!((location.line, location.column), (4, 2));
        let workspace = open_deveco_core::path::normalize_workspace_path(&root);
        for dir in [&workspace, &root] {
            node.attributes[2].1 = format!("{}:4:2", dir.join("Page.ets").display());
            assert_eq!(source(&node, &root).unwrap(), location);
        }
        assert!(source(&node, Path::new("")).is_none());
        node.attributes[2].1 = "../Page.ets:4:2".into();
        assert!(source(&node, &root).is_none());
    }
}
