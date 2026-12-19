//! Offline ArkUI snapshots. Never extract user-controlled ZIP paths to disk.
use open_deveco_core::{CoreError, CoreResult, UiInspectorSnapshot};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAX_TOTAL: u64 = 96 * 1024 * 1024;
const MAX_JSON: u64 = 16 * 1024 * 1024;
const MAX_LAYERS: usize = 1024;
const MAX_PIXELS: u64 = 32 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Archive<T> {
    version: u32,
    screenshot: bool,
    layers: Vec<String>,
    snapshot: T,
}

fn invalid(e: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(format!("ArkUI snapshot: {e}"))
}

fn validate(frame: &UiInspectorSnapshot) -> CoreResult<()> {
    if frame.nodes.is_empty()
        || frame.nodes.len() + frame.rs_nodes.len() > 100_000
        || frame.layers.len() > MAX_LAYERS
        || frame.events.len() > 2048
        || u64::from(frame.screen_width) * u64::from(frame.screen_height) > MAX_PIXELS
        || frame.screen_width.max(frame.screen_height) > 32768
    {
        return Err(invalid("invalid frame size"));
    }
    for nodes in [&frame.nodes, &frame.rs_nodes] {
        let mut depth = 0;
        for n in nodes {
            if n.depth > depth
                || n.depth > 512
                || n.rect.is_some_and(|r| {
                    [r.left, r.top, r.right, r.bottom]
                        .iter()
                        .any(|p| p.unsigned_abs() > 1_000_000)
                })
            {
                return Err(invalid("invalid node hierarchy or bounds"));
            }
            depth = n.depth + 1;
        }
    }
    Ok(())
}

/// Validate image header and encoded body before it reaches the UI renderer.
pub(super) fn png(bytes: &[u8]) -> CoreResult<(u32, u32)> {
    let decoder =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let (w, h) = decoder.into_dimensions().map_err(invalid)?;
    if w.max(h) > 32768 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(invalid("image exceeds inspector limits"));
    }
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png).map_err(invalid)?;
    Ok((w, h))
}

pub(crate) fn save(path: &Path, frame: &UiInspectorSnapshot) -> CoreResult<()> {
    validate(frame)?;
    let metadata = serde_json::to_vec(&Archive {
        version: 1,
        screenshot: frame.screenshot_png.is_some(),
        layers: frame.layers.keys().cloned().collect(),
        snapshot: frame,
    })
    .map_err(invalid)?;
    if metadata.len() as u64 > MAX_JSON {
        return Err(invalid("layout metadata too large"));
    }
    let mut tmp = tempfile::NamedTempFile::new_in(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )
    .map_err(invalid)?;
    let mut zip = ZipWriter::new(tmp.as_file_mut());
    let mut remaining = MAX_TOTAL;
    let mut entry = |name: &str, data: &[u8]| -> CoreResult<()> {
        remaining = remaining
            .checked_sub(data.len() as u64)
            .ok_or_else(|| invalid("archive too large"))?;
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .map_err(invalid)?;
        zip.write_all(data).map_err(invalid)
    };
    entry("layout.json", &metadata)?;
    if let Some(data) = &frame.screenshot_png {
        entry("screen.png", data)?;
    }
    for (idx, bytes) in frame.layers.values().enumerate() {
        entry(&format!("layers/{idx}.png"), bytes)?;
    }
    zip.finish().map_err(invalid)?;
    tmp.persist(path).map_err(invalid)?;
    Ok(())
}

pub(crate) fn load(path: &Path) -> CoreResult<UiInspectorSnapshot> {
    let file = File::open(path).map_err(invalid)?;
    if file.metadata().map_err(invalid)?.len() > MAX_TOTAL + 1024 * 1024 {
        return Err(invalid("archive too large"));
    }
    let mut zip = ZipArchive::new(file).map_err(invalid)?;
    if zip.len() > MAX_LAYERS + 2 {
        return Err(invalid("too many archive entries"));
    }
    let mut remaining = MAX_TOTAL;
    let mut pixels = MAX_PIXELS * 3;
    let mut entry = |name: &str, limit: u64| -> CoreResult<Vec<u8>> {
        let mut stream = zip.by_name(name).map_err(invalid)?;
        let limit = remaining.min(limit);
        if stream.size() > limit {
            return Err(invalid("oversized archive entry"));
        }
        let mut data = Vec::new();
        (&mut stream)
            .take(limit + 1)
            .read_to_end(&mut data)
            .map_err(invalid)?;
        if data.len() as u64 != stream.size() {
            return Err(invalid("archive size mismatch"));
        }
        remaining -= data.len() as u64;
        if name.ends_with(".png") {
            let (w, h) = png(&data)?;
            pixels = pixels
                .checked_sub(u64::from(w) * u64::from(h))
                .ok_or_else(|| invalid("too many decoded pixels"))?;
        }
        Ok(data)
    };
    let Archive {
        version,
        screenshot,
        layers,
        mut snapshot,
    } = serde_json::from_slice::<Archive<UiInspectorSnapshot>>(&entry("layout.json", MAX_JSON)?)
        .map_err(invalid)?;
    if version != 1 || layers.len() > MAX_LAYERS {
        return Err(invalid("unsupported snapshot format"));
    }
    validate(&snapshot)?;
    if screenshot {
        snapshot.screenshot_png = Some(entry("screen.png", MAX_TOTAL)?);
    }
    for (index, id) in layers.into_iter().enumerate() {
        if snapshot
            .layers
            .insert(id, entry(&format!("layers/{index}.png"), MAX_TOTAL)?)
            .is_some()
        {
            return Err(invalid("duplicate layer ID"));
        }
    }
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{StateBindingEntry, UiInspectorNode};
    #[test]
    fn a_complete_offline_frame_roundtrips_and_bad_input_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("review.arkli");
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let node = UiInspectorNode {
            id: "42".into(),
            memory_bytes: Some(8192),
            pixel_map: Some((10, 20)),
            ..Default::default()
        };
        let mut frame = UiInspectorSnapshot {
            nodes: vec![node.clone()],
            rs_nodes: vec![node],
            screen_width: 2,
            screen_height: 3,
            bindings: vec![StateBindingEntry {
                owner_id: "2".into(),
                name: "count".into(),
                decorator: "@State".into(),
                value: "3".into(),
                component_ids: vec!["42".into()],
            }],
            screenshot_png: Some(png.get_ref().clone()),
            layers: [("42".into(), png.into_inner())].into(),
            ..Default::default()
        };
        save(&path, &frame).unwrap();
        assert_eq!(load(&path).unwrap(), frame);
        frame.nodes[0].depth = 2;
        assert!(save(&path, &frame).is_err());
        assert_eq!(load(&path).unwrap().nodes[0].depth, 0);
        std::fs::write(&path, b"not a snapshot").unwrap();
        assert!(load(&path).is_err());
    }
}
