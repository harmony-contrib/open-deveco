//! Resolve links and decode images only within the owning workspace folder.
//! Both canonical path checks and all file I/O run on the blocking pool.
use super::resolve_project_path;
use crate::{
    controls::lucide_icon, editor::media::media_root, icons::Lucide, services::app_services, store,
};
use nsh_base::theme;
use nsh_core::{element::ImageSrc, prelude::*};
use open_deveco_core::{MediaKind, MediaPreview};
use std::path::{Path, PathBuf};

fn local(base: &Path, url: &str) -> Option<(PathBuf, PathBuf)> {
    let root = media_root(untracked(store::workspace_folders), base)?;
    let target = resolve_project_path(base, &root, url)?;
    Some((root, target))
}

fn checked_link(root: &Path, file: &Path, blocked: String) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let target = file.canonicalize().map_err(|e| e.to_string())?;
    if target.starts_with(root) && target.is_file() {
        Ok(target)
    } else {
        Err(blocked)
    }
}

pub(super) fn open_link(base: &Path, url: &str) {
    let url = url.trim();
    if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:") {
        drop(nsh_core::element::open_url(url.to_owned()));
        return;
    }
    let blocked = nsh_core::t!("markdown.blocked_path");
    let Some((root, file)) = local(base, url) else {
        store::set_status_custom(blocked);
        return;
    };
    let label = url.to_owned();
    spawn(async move {
        match blocking(move || checked_link(&root, &file, blocked))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r)
        {
            Ok(target) => store::open_diagnostic_location(target, 1, 1),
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
