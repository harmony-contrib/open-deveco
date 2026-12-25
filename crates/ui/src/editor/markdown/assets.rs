//! Resolve links and decode images only within the owning workspace folder.
//! Both canonical path checks and all file I/O run on the blocking pool.
use super::{
    AnchorRegistry, MarkdownLinkTarget, clear_pending_anchor, find_heading_target,
    is_external_link, missing_anchor_message, normalize_anchor, request_pending_anchor,
    resolve_markdown_link, resolve_project_path, same_document_path,
};
use crate::{
    controls::lucide_icon, editor::media::media_root, icons::Lucide, services::app_services, store,
};
use nsh_base::theme;
use nsh_core::{element::ImageSrc, prelude::*};
use open_deveco_core::{MediaKind, MediaPreview};
use std::path::{Path, PathBuf};

fn resolve_markdown_root(folders: Vec<PathBuf>, base: &Path) -> Option<(PathBuf, PathBuf)> {
    if let Some(root) = media_root(folders.clone(), base) {
        return Some((root, base.to_path_buf()));
    }
    let norm_base = open_deveco_core::path::normalize_workspace_path(base);
    let root = folders
        .into_iter()
        .map(|folder| open_deveco_core::path::normalize_workspace_path(&folder))
        .filter(|folder| norm_base.starts_with(folder))
        .max_by_key(|folder| folder.components().count())?;
    Some((root, norm_base))
}

fn local(base: &Path, url: &str) -> Option<(PathBuf, PathBuf)> {
    let (root, resolved_base) = resolve_markdown_root(untracked(store::workspace_folders), base)?;
    let target = resolve_project_path(&resolved_base, &root, url)?;
    Some((root, target))
}

fn checked_link(root: &Path, file: &Path, blocked: String) -> Result<PathBuf, String> {
    let root = open_deveco_core::path::canonicalize_clean(root).map_err(|e| e.to_string())?;
    let target = open_deveco_core::path::canonicalize_clean(file).map_err(|e| e.to_string())?;
    if target.starts_with(root) && target.is_file() {
        Ok(target)
    } else {
        Err(blocked)
    }
}

fn read_target_anchor(
    open_content: Option<String>,
    target: &Path,
    anchor: &str,
) -> Result<Option<(String, usize)>, String> {
    let source = match open_content {
        Some(text) => text,
        None => std::fs::read_to_string(target).map_err(|e| e.to_string())?,
    };
    find_heading_target(&source, anchor)
}

pub(super) fn open_link(base: &Path, url: &str, anchors: AnchorRegistry) {
    let trimmed = url.trim();
    if is_external_link(trimmed) {
        drop(nsh_core::element::open_url(trimmed.to_owned()));
        return;
    }
    if let Some(fragment) = trimmed.strip_prefix('#') {
        let anchor = normalize_anchor(fragment);
        anchors.jump(&anchor, trimmed);
        return;
    }
    let blocked = nsh_core::t!("markdown.blocked_path");
    let Some((root, resolved_base)) =
        resolve_markdown_root(untracked(store::workspace_folders), base)
    else {
        store::set_status_custom(blocked);
        return;
    };
    let Some(MarkdownLinkTarget::ProjectFile { path: file, anchor }) =
        resolve_markdown_link(&resolved_base, &root, trimmed)
    else {
        store::set_status_custom(blocked);
        return;
    };
    let label = trimmed.to_owned();
    let base_owned = base.to_path_buf();
    spawn(async move {
        let file_lookup = file.clone();
        match blocking(move || checked_link(&root, &file, blocked))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r)
        {
            Ok(target) => {
                if same_document_path(&target, &base_owned) {
                    match anchor {
                        Some(anchor) => anchors.jump(&anchor, &label),
                        None => anchors.scroll_top(),
                    }
                    return;
                }
                let Some(anchor) = anchor else {
                    clear_pending_anchor();
                    store::open_diagnostic_location(target, 1, 1);
                    return;
                };
                if anchor.is_empty() {
                    store::set_status_custom(missing_anchor_message(&label));
                    return;
                }
                let open_content = store::search_content(&target)
                    .or_else(|| store::search_content(&file_lookup))
                    .map(|text| text.to_string());
                let read_target = target.clone();
                let anchor_lookup = anchor.clone();
                match blocking(move || {
                    read_target_anchor(open_content, &read_target, &anchor_lookup)
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r)
                {
                    Ok(Some((slug, line))) => {
                        request_pending_anchor(target.clone(), slug);
                        store::open_diagnostic_location(target, line as u32, 1);
                    }
                    Ok(None) => store::set_status_custom(missing_anchor_message(&label)),
                    Err(error) => store::set_status_custom(format!("{label}: {error}")),
                }
            }
            Err(error) => store::set_status_custom(format!("{label}: {error}")),
        }
    });
}

#[derive(Clone, PartialEq)]
struct Picture {
    source: ImageSrc,
    vector: bool,
    width: f32,
    height: f32,
}

fn picture(preview: MediaPreview) -> Option<Picture> {
    let width = preview.width.max(1) as f32;
    let height = preview.height.max(1) as f32;
    let scale = (480. / width).min(320. / height).min(1.);
    let source = match preview.kind {
        MediaKind::Svg => ImageSrc::svg_markup(&preview.svg?),
        MediaKind::Raster => ImageSrc::rgba(preview.width, preview.height, preview.rgba?),
    };
    Some(Picture {
        source,
        vector: preview.kind == MediaKind::Svg,
        width: width * scale,
        height: height * scale,
    })
}

pub(super) fn inline_image(base: &Path, image_node: &markdown::mdast::Image) -> AnyElement {
    let label = if image_node.alt.is_empty() {
        &image_node.url
    } else {
        &image_node.alt
    };
    let label = SharedString::from(label.clone());
    let loaded = signal(None::<Result<Picture, String>>);
    if let Some((root, file)) = local(base, &image_node.url) {
        let project = app_services().project;
        let invalid = nsh_core::t!("markdown.image_error");
        spawn(async move {
            let result = blocking(move || {
                // The project service checks canonical containment, regular
                // file type and decode limits before returning pixel data.
                let preview = project
                    .read_media_preview(&root, &file)
                    .map_err(|e| e.to_string())?;
                picture(preview).ok_or(invalid)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            loaded.set(Some(result));
        });
    } else {
        loaded.set(Some(Err(nsh_core::t!("markdown.blocked_path"))));
    }
    dynamic(move || {
        let value = loaded.get();
        if let Some(Ok(p)) = value {
            let mut frame = view()
                .w(px(p.width))
                .h(px(p.height))
                .max_w(relative(1.))
                .accessible(true)
                .label(label.clone());
            frame = if p.vector {
                frame.child(svg(p.source).size_full())
            } else {
                frame.child(image(p.source).size_full().object_fit(ResizeMode::Contain))
            };
            return frame.into_element();
        }
        let explanation = match value {
            Some(Err(error)) => format!("{label} — {error}"),
            _ => label.to_string(),
        };
        view()
            .px_2()
            .py_1()
            .rounded(px(4.))
            .bg(|| theme().muted)
            .flex_row()
            .items_center()
            .gap_1()
            .child(lucide_icon(Lucide::FileImage, 13., || {
                color(theme().muted_foreground)
            }))
            .child(
                text(explanation)
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .into_element()
    })
    .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_project_owns_markdown_images_and_links() {
        let docs = Path::new("second/docs");
        let base = docs.join("guide.md");
        let root = media_root(vec!["first".into(), "second".into(), docs.into()], &base).unwrap();
        assert_eq!(root, docs);
        assert_eq!(
            resolve_project_path(&base, &root, "logo.png"),
            Some(docs.join("logo.png"))
        );
        assert!(resolve_project_path(&base, &root, "../outside.png").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_cannot_open_a_file_outside_the_owning_folder() {
        let folder = tempfile::tempdir().unwrap();
        let docs = folder.path().join("docs");
        let secret = folder.path().join("private.md");
        std::fs::create_dir(&docs).unwrap();
        std::fs::write(&secret, "private").unwrap();
        let alias = docs.join("alias.md");
        std::os::unix::fs::symlink(secret, &alias).unwrap();
        assert_eq!(
            checked_link(&docs, &alias, "blocked".into()).unwrap_err(),
            "blocked"
        );
    }

    #[test]
    fn checked_link_returns_clean_canonical_path_and_matches_markdown_root() {
        let dir = tempfile::tempdir().unwrap();
        let clean_root = open_deveco_core::path::canonicalize_clean(dir.path()).unwrap();
        let docs = clean_root.join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        let guide = docs.join("guide.md");
        std::fs::write(&guide, "# Guide\n").unwrap();

        let opened = checked_link(&clean_root, &guide, "blocked".into()).unwrap();
        assert_eq!(opened, guide);
        assert!(
            !opened.to_string_lossy().starts_with(r"\\?\"),
            "checked_link must not leak Windows verbatim prefix: {opened:?}"
        );
        let (root, base) = resolve_markdown_root(vec![clean_root.clone()], &opened).unwrap();
        assert_eq!(root, clean_root);
        assert_eq!(base, guide);

        #[cfg(windows)]
        {
            let verbatim = PathBuf::from(format!(r"\\?\{}", guide.display()));
            let (win_root, win_base) =
                resolve_markdown_root(vec![clean_root.clone()], &verbatim).unwrap();
            assert_eq!(win_root, clean_root);
            assert_eq!(win_base, guide);
        }
    }

    #[test]
    fn previews_require_valid_data_and_preserve_aspect_ratio() {
        let mut preview = MediaPreview {
            kind: MediaKind::Svg,
            width: 960,
            height: 120,
            byte_len: 0,
            rgba: None,
            svg: None,
        };
        assert!(picture(preview.clone()).is_none());
        preview.svg = Some("<svg width='960' height='120' />".to_owned());
        let p = picture(preview).unwrap();
        assert_eq!((p.width, p.height, p.vector), (480., 60., true));
    }
}
