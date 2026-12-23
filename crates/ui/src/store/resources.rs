//! Open helpers for the resource visualization windows.
use std::path::PathBuf;

use open_deveco_core::ImageConvertFormat;

pub fn open_resource_table(kind: &str, directory: Option<PathBuf>) {
    crate::windows::resources::open_table(directory, kind);
}

pub fn open_layered_icon(media_dir: Option<PathBuf>) {
    crate::windows::resources::open_layered_icon(media_dir);
}

pub fn open_image_convert(root: PathBuf, paths: Vec<PathBuf>, format: ImageConvertFormat) {
    crate::windows::resources::open_image_convert(root, paths, format);
}
