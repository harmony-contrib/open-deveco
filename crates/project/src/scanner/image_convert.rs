//! Pure-Rust image conversion backend for the WebP/PNG conversion dialog.
//!
//! Files are decoded with bounded image limits, encoded in memory with
//! `image-webp` (lossy VP8 and lossless VP8L), and only written through the
//! staged no-clobber binary commit helper.

use std::{
    collections::BTreeSet,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
};

use super::changes::{BinaryChange, commit_bytes, invalid};
use image_webp::{ColorType, EncoderParams, WebPEncoder};
use open_deveco_core::{
    CoreResult, ImageConvertFailure, ImageConvertFormat, ImageConvertItem, ImageConvertOptions,
    ImageConvertPreview, ImageConvertReport, ImageConvertRequest, WebPEncodingMode,
};

const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DIMENSION: u32 = 16_384;
const MAX_ALLOC_BYTES: u64 = 256 * 1024 * 1024;
const SOURCE_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

fn io(error: impl ToString) -> open_deveco_core::CoreError {
    open_deveco_core::CoreError::ProcessFailed(error.to_string())
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn is_source_image(path: &Path) -> bool {
    let ext = extension(path);
    SOURCE_EXTENSIONS.contains(&ext.as_str())
}

fn is_convertible(path: &Path, format: ImageConvertFormat) -> bool {
    let ext = extension(path);
    is_source_image(path) && ext != format.extension()
}

struct SourcePlan {
    source: PathBuf,
    output: PathBuf,
}

struct Analysis {
    item: ImageConvertItem,
    bytes: Vec<u8>,
}

fn prepare_root(root: &Path) -> CoreResult<PathBuf> {
    root.canonicalize().map_err(io)
}

fn inside_root(root: &Path, path: &Path) -> bool {
    if path
        .symlink_metadata()
        .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return false;
    }
    path.canonicalize()
        .is_ok_and(|canonical| canonical.starts_with(root) && canonical.is_file())
}

fn file_failure(path: &Path, message: impl Into<String>) -> ImageConvertFailure {
    ImageConvertFailure {
        source: path.to_path_buf(),
        message: message.into(),
    }
}

fn plan(
    root: &Path,
    requested: &[PathBuf],
    format: ImageConvertFormat,
) -> CoreResult<(Vec<SourcePlan>, Vec<ImageConvertFailure>)> {
    if requested.is_empty() {
        return Err(invalid("No images selected"));
    }
    let root = prepare_root(root)?;
    let mut failures = Vec::new();
    let mut sources = BTreeSet::new();
    for raw in requested {
        let path = if raw.is_absolute() {
            raw.clone()
        } else {
            root.join(raw)
        };
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(err) => {
                failures.push(file_failure(&path, format!("Not found: {err}")));
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            failures.push(file_failure(&path, "Symlinks are not supported"));
            continue;
        }
        let canonical = match path.canonicalize() {
            Ok(canonical) => canonical,
            Err(err) => {
                failures.push(file_failure(&path, format!("Cannot resolve path: {err}")));
                continue;
            }
        };
        if !canonical.starts_with(&root) {
            failures.push(file_failure(&path, "Path is outside the project"));
            continue;
        }
        if canonical.is_dir() {
            let entries = match fs::read_dir(&canonical) {
                Ok(entries) => entries,
                Err(err) => {
                    failures.push(file_failure(
                        &canonical,
                        format!("Cannot read directory: {err}"),
                    ));
                    continue;
                }
            };
            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(err) => {
                        failures.push(file_failure(
                            &canonical,
                            format!("Cannot read directory entry: {err}"),
                        ));
                        continue;
                    }
                };
                let file = entry.path();
                let meta = match entry.metadata() {
                    Ok(meta) => meta,
                    Err(_) => continue,
                };
                if meta.file_type().is_symlink() || !meta.is_file() {
                    continue;
                }
                if is_convertible(&file, format)
                    && file
                        .symlink_metadata()
                        .is_ok_and(|meta| !meta.file_type().is_symlink())
                {
                    sources.insert(file);
                }
            }
        } else if canonical.is_file() {
            if !is_source_image(&canonical) {
                failures.push(file_failure(&canonical, "Unsupported image format"));
            } else if is_convertible(&canonical, format) {
                sources.insert(canonical);
            }
        } else {
            failures.push(file_failure(&canonical, "Not a regular file or directory"));
        }
    }

    let mut plans = Vec::new();
    let mut outputs = std::collections::HashSet::new();
    for source in sources {
        let output = source.with_extension(format.extension());
        let key = output.to_string_lossy().to_ascii_lowercase();
        if !outputs.insert(key) {
            failures.push(file_failure(
                &source,
                format!("Output path collision: {}", output.display()),
            ));
            continue;
        }
        if output.symlink_metadata().is_ok() {
            failures.push(file_failure(
                &source,
                format!("Target already exists: {}", output.display()),
            ));
            continue;
        }
        if !inside_root(&root, &source) {
            failures.push(file_failure(&source, "Invalid source image"));
            continue;
        }
        plans.push(SourcePlan { source, output });
    }
    Ok((plans, failures))
}

fn decode(path: &Path) -> CoreResult<image::RgbaImage> {
    let meta = fs::metadata(path).map_err(io)?;
    if meta.len() > MAX_SOURCE_BYTES {
        return Err(invalid("Image is too large"));
    }
    let mut reader = image::ImageReader::open(path)
        .map_err(io)?
        .with_guessed_format()
        .map_err(io)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_ALLOC_BYTES);
    reader.limits(limits);
    Ok(reader.decode().map_err(invalid)?.into_rgba8())
}

fn encode_png(image: &image::RgbaImage) -> CoreResult<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(invalid)?;
    Ok(cursor.into_inner())
}

fn encode_webp(image: &image::RgbaImage, options: &ImageConvertOptions) -> CoreResult<Vec<u8>> {
    let mut params = EncoderParams::default();
    params.use_lossy = options.mode == WebPEncodingMode::Lossy;
    params.lossy_quality = options.quality.min(100);
    let opaque = image.pixels().all(|pixel| pixel[3] == 255);
    let mut output = Vec::new();
    {
        let mut encoder = WebPEncoder::new(&mut output);
        encoder.set_params(params);
        if opaque {
            let mut rgb = Vec::with_capacity(image.width() as usize * image.height() as usize * 3);
            for pixel in image.pixels() {
                rgb.extend_from_slice(&pixel.0[..3]);
            }
            encoder
                .encode(&rgb, image.width(), image.height(), ColorType::Rgb8)
                .map_err(invalid)?;
        } else {
            encoder
                .encode(
                    image.as_raw(),
                    image.width(),
                    image.height(),
                    ColorType::Rgba8,
                )
                .map_err(invalid)?;
        }
    }
    Ok(output)
}

fn encode(image: &image::RgbaImage, options: &ImageConvertOptions) -> CoreResult<Vec<u8>> {
    match options.format {
        ImageConvertFormat::WebP => encode_webp(image, options),
        ImageConvertFormat::Png => encode_png(image),
    }
}

fn analyze(source: &Path, output: &Path, options: &ImageConvertOptions) -> CoreResult<Analysis> {
    let original_bytes = fs::metadata(source).map_err(io)?.len();
    let decoded = decode(source)?;
    let bytes = encode(&decoded, options)?;
    let converted_bytes = bytes.len() as u64;
    let skipped = options.skip_non_beneficial && converted_bytes >= original_bytes;
    Ok(Analysis {
        item: ImageConvertItem {
            source: source.to_path_buf(),
            output: output.to_path_buf(),
            original_bytes,
            converted_bytes,
            skipped,
        },
        bytes,
    })
}

fn finalize_totals(report: &mut ImageConvertReport) {
    report.total_original_bytes = report.items.iter().map(|item| item.original_bytes).sum();
    report.total_output_bytes = report
        .items
        .iter()
        .map(ImageConvertItem::effective_bytes)
        .sum();
}

pub(crate) fn estimate(
    root: &Path,
    request: &ImageConvertRequest,
) -> CoreResult<ImageConvertReport> {
    let (plans, failures) = plan(root, &request.paths, request.options.format)?;
    let mut report = ImageConvertReport {
        failures,
        ..Default::default()
    };
    for SourcePlan { source, output } in plans {
        match analyze(&source, &output, &request.options) {
            Ok(analysis) => report.items.push(analysis.item),
            Err(error) => report
                .failures
                .push(file_failure(&source, error.to_string())),
        }
    }
    finalize_totals(&mut report);
    Ok(report)
}

pub(crate) fn convert(
    root: &Path,
    request: &ImageConvertRequest,
) -> CoreResult<ImageConvertReport> {
    let canonical_root = prepare_root(root)?;
    let (plans, failures) = plan(&canonical_root, &request.paths, request.options.format)?;
    let mut report = ImageConvertReport {
        failures,
        ..Default::default()
    };
    for SourcePlan { source, output } in plans {
        let analysis = match analyze(&source, &output, &request.options) {
            Ok(analysis) => analysis,
            Err(error) => {
                report
                    .failures
                    .push(file_failure(&source, error.to_string()));
                continue;
            }
        };
        if analysis.item.skipped {
            report.items.push(analysis.item);
            continue;
        }
        match commit_bytes(
            &canonical_root,
            &[BinaryChange {
                path: output.clone(),
                original: None,
                next: analysis.bytes,
            }],
        ) {
            Ok(()) => {
                report.converted_files.push(output);
                report.items.push(analysis.item);
            }
            Err(error) => report
                .failures
                .push(file_failure(&source, error.to_string())),
        }
    }
    finalize_totals(&mut report);
    Ok(report)
}

pub(crate) fn preview(
    root: &Path,
    source: &Path,
    options: &ImageConvertOptions,
) -> CoreResult<ImageConvertPreview> {
    let root = prepare_root(root)?;
    let source = if source.is_absolute() {
        source.to_path_buf()
    } else {
        root.join(source)
    };
    if !inside_root(&root, &source) {
        return Err(invalid("Invalid source image"));
    }
    let source = source.canonicalize().map_err(io)?;
    if !is_convertible(&source, options.format) {
        return Err(invalid("Unsupported image format"));
    }
    let output = source.with_extension(options.format.extension());
    let analysis = analyze(&source, &output, options)?;
    let decoded = image::ImageReader::new(Cursor::new(analysis.bytes.as_slice()))
        .with_guessed_format()
        .map_err(io)?
        .decode()
        .map_err(invalid)?
        .into_rgba8();
    Ok(ImageConvertPreview {
        item: analysis.item,
        width: decoded.width(),
        height: decoded.height(),
        rgba: decoded.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::ImageConvertFormat::{Png, WebP};
    use open_deveco_core::{ImageConvertOptions, ImageConvertRequest, WebPEncodingMode};

    fn pattern_png(width: u32, height: u32, seed: u32) -> Vec<u8> {
        let mut image = image::RgbaImage::new(width, height);
        let mut state = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        for pixel in image.pixels_mut() {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let r = (state >> 16) as u8;
            let g = (state >> 8) as u8;
            let b = state as u8;
            *pixel = image::Rgba([r, g, b, 255]);
        }
        encode_png(&image).unwrap()
    }

    fn webp_bytes(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut output = Vec::new();
        WebPEncoder::new(&mut output)
            .encode(rgba, width, height, ColorType::Rgba8)
            .unwrap();
        output
    }

    fn options(format: ImageConvertFormat) -> ImageConvertOptions {
        ImageConvertOptions {
            format,
            mode: WebPEncodingMode::Lossy,
            quality: 60,
            skip_non_beneficial: false,
        }
    }

    #[test]
    fn lossy_and_lossless_webp_decode_and_quality_changes_size() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let media = root.join("resources/base/media");
        fs::create_dir_all(&media).unwrap();
        let root = root.canonicalize().unwrap();
        let media = root.join("resources/base/media");
        let source = media.join("noise.png");
        fs::write(&source, pattern_png(64, 64, 7)).unwrap();

        let mut low = options(WebP);
        low.quality = 10;
        let low_estimate = estimate(
            &root,
            &ImageConvertRequest {
                paths: vec![source.clone()],
                options: low.clone(),
            },
        )
        .unwrap();
        assert!(
            low_estimate.failures.is_empty(),
            "{:?}",
            low_estimate.failures
        );
        assert_eq!(low_estimate.items.len(), 1);
        let low_size = low_estimate.items[0].converted_bytes;
        assert_eq!(low_estimate.items[0].output, media.join("noise.webp"));
        assert!(!low_estimate.items[0].skipped);

        let mut high = low.clone();
        high.quality = 95;
        let estimate_high = estimate(
            &root,
            &ImageConvertRequest {
                paths: vec![source.clone()],
                options: high,
            },
        )
        .unwrap();
        let high_size = estimate_high.items[0].converted_bytes;
        assert!(low_size <= high_size, "low={low_size} high={high_size}");

        let lossless = ImageConvertOptions {
            mode: WebPEncodingMode::Lossless,
            ..low
        };
        let report = convert(
            &root,
            &ImageConvertRequest {
                paths: vec![source.clone()],
                options: lossless,
            },
        )
        .unwrap();
        assert!(report.failures.is_empty(), "{:?}", report.failures);
        assert_eq!(report.converted_files, vec![media.join("noise.webp")]);
        let written = fs::read(media.join("noise.webp")).unwrap();
        assert_eq!(&written[0..4], b"RIFF");
        assert_eq!(&written[8..12], b"WEBP");
        let decoded = image::load_from_memory(&written).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (64, 64));
        assert_eq!(report.total_original_bytes, calculate_len(&source));
        assert_eq!(report.total_output_bytes, written.len() as u64);
    }

    fn calculate_len(path: &Path) -> u64 {
        fs::metadata(path).unwrap().len()
    }

    #[test]
    fn lossy_webp_preserves_alpha_in_extended_container() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let source = root.join("alpha.png");
        let mut image = image::RgbaImage::new(4, 4);
        for (x, y, pixel) in image.enumerate_pixels_mut() {
            *pixel = image::Rgba([
                x as u8 * 40,
                y as u8 * 50,
                200,
                if x == 0 { 0 } else { 255 },
            ]);
        }
        fs::write(&source, encode_png(&image).unwrap()).unwrap();
        let report = convert(
            &root,
            &ImageConvertRequest {
                paths: vec![source],
                options: ImageConvertOptions {
                    format: WebP,
                    mode: WebPEncodingMode::Lossy,
                    quality: 70,
                    skip_non_beneficial: false,
                },
            },
        )
        .unwrap();
        assert!(report.failures.is_empty(), "{:?}", report.failures);
        let decoded = image::open(root.join("alpha.webp")).unwrap().into_rgba8();
        assert_eq!(decoded.get_pixel(0, 0)[3], 0);
        assert_eq!(decoded.get_pixel(1, 0)[3], 255);
    }

    #[test]
    fn batch_directory_expands_images_and_blocks_collisions_and_existing_targets() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let media = root.join("resources/base/media");
        fs::create_dir_all(&media).unwrap();
        let root = root.canonicalize().unwrap();
        let media = root.join("resources/base/media");
        fs::write(media.join("a.png"), pattern_png(16, 16, 1)).unwrap();
        let mut jpeg = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            16,
            16,
            image::Rgba([10, 20, 30, 255]),
        ))
        .write_to(&mut Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
        .unwrap();
        fs::write(media.join("b.jpg"), &jpeg).unwrap();
        let existing_webp = webp_bytes(4, 4, &[9u8; 4 * 4 * 4]);
        fs::write(media.join("c.webp"), &existing_webp).unwrap();
        fs::write(media.join("notes.txt"), b"not an image").unwrap();
        fs::write(media.join("dup.png"), pattern_png(8, 8, 2)).unwrap();
        fs::write(media.join("dup.jpg"), &jpeg).unwrap();

        let request = ImageConvertRequest {
            paths: vec![media.clone()],
            options: options(WebP),
        };
        let report = convert(&root, &request).unwrap();
        let outputs: Vec<_> = report
            .items
            .iter()
            .map(|item| item.output.clone())
            .collect();
        assert!(outputs.contains(&media.join("a.webp")));
        assert!(outputs.contains(&media.join("b.webp")));
        assert!(!outputs.iter().any(|path| path.ends_with("c.webp")));
        assert!(!outputs.iter().any(|path| path.ends_with("notes.webp")));
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure.message.contains("collision"))
        );
        assert!(media.join("a.webp").is_file());
        assert_eq!(fs::read(media.join("c.webp")).unwrap(), existing_webp);

        let again = convert(&root, &request).unwrap();
        assert!(again.items.is_empty());
        assert!(
            again
                .failures
                .iter()
                .any(|failure| failure.message.contains("already exists"))
        );
    }

    #[test]
    fn png_target_converts_webp_and_jpeg() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let webp = root.join("icon.webp");
        fs::write(&webp, webp_bytes(3, 2, &[255u8; 3 * 2 * 4])).unwrap();
        let jpeg_path = root.join("photo.jpg");
        let mut jpeg = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            5,
            4,
            image::Rgba([30, 60, 90, 255]),
        ))
        .write_to(&mut Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
        .unwrap();
        fs::write(&jpeg_path, jpeg).unwrap();
        let report = convert(
            &root,
            &ImageConvertRequest {
                paths: vec![webp.clone(), jpeg_path],
                options: ImageConvertOptions {
                    format: Png,
                    ..options(Png)
                },
            },
        )
        .unwrap();
        assert!(report.failures.is_empty(), "{:?}", report.failures);
        let output = root.join("icon.png");
        assert!(output.is_file());
        let bytes = fs::read(&output).unwrap();
        assert_eq!(&bytes[0..8], b"\x89PNG\r\n\x1a\n");
        let decoded = image::open(&output).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (3, 2));
        let photo = root.join("photo.png");
        assert!(photo.is_file());
        let decoded = image::open(&photo).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (5, 4));
    }

    #[test]
    fn skip_non_beneficial_keeps_the_original_and_does_not_write() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let source = root.join("tiny.webp");
        // A minimal solid WebP is smaller than its PNG encoding.
        fs::write(&source, webp_bytes(4, 4, &[240u8; 4 * 4 * 4])).unwrap();
        let original = fs::metadata(&source).unwrap().len();

        let mut skip = options(Png);
        skip.skip_non_beneficial = true;
        let estimate_report = estimate(
            &root,
            &ImageConvertRequest {
                paths: vec![source.clone()],
                options: skip.clone(),
            },
        )
        .unwrap();
        assert!(
            estimate_report.failures.is_empty(),
            "{:?}",
            estimate_report.failures
        );
        assert!(estimate_report.items[0].skipped);
        assert_eq!(estimate_report.total_output_bytes, original);
        assert_eq!(estimate_report.saved_bytes(), 0);
        let converted = convert(
            &root,
            &ImageConvertRequest {
                paths: vec![source.clone()],
                options: skip,
            },
        )
        .unwrap();
        assert!(converted.items[0].skipped);
        assert!(converted.converted_files.is_empty());
        assert!(!root.join("tiny.png").exists());

        let mut keep = options(Png);
        keep.skip_non_beneficial = false;
        let converted = convert(
            &root,
            &ImageConvertRequest {
                paths: vec![source],
                options: keep,
            },
        )
        .unwrap();
        assert!(!converted.items[0].skipped);
        assert_eq!(converted.converted_files, vec![root.join("tiny.png")]);
        assert!(root.join("tiny.png").is_file());
    }

    #[test]
    fn outside_paths_are_rejected_and_preview_decodes_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let outside = dir.path().join("outside.png");
        fs::write(&outside, pattern_png(4, 3, 3)).unwrap();
        let report = estimate(
            &root,
            &ImageConvertRequest {
                paths: vec![outside],
                options: options(WebP),
            },
        )
        .unwrap();
        assert!(report.items.is_empty());
        assert_eq!(report.failures.len(), 1);
        assert!(report.failures[0].message.contains("outside"));

        let source = root.join("inner.png");
        fs::write(&source, pattern_png(4, 3, 4)).unwrap();
        let preview = preview(&root, &source, &options(WebP)).unwrap();
        assert_eq!((preview.width, preview.height), (4, 3));
        assert_eq!(preview.rgba.len(), 4 * 3 * 4);
        assert_eq!(preview.item.output, root.join("inner.webp"));
    }
}
