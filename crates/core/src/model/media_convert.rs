use std::path::PathBuf;

/// Target container for the image conversion batch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageConvertFormat {
    #[default]
    WebP,
    Png,
}

impl ImageConvertFormat {
    /// Output file extension without a leading dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::WebP => "webp",
            Self::Png => "png",
        }
    }
}

/// WebP encoder mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WebPEncodingMode {
    #[default]
    Lossy,
    Lossless,
}

/// Options shared by an image conversion estimate, preview and write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageConvertOptions {
    pub format: ImageConvertFormat,
    pub mode: WebPEncodingMode,
    /// Lossy WebP quality from 0 to 100.
    pub quality: u8,
    /// Skip writing an output that is not smaller than the original.
    pub skip_non_beneficial: bool,
}

impl Default for ImageConvertOptions {
    fn default() -> Self {
        Self {
            format: ImageConvertFormat::WebP,
            mode: WebPEncodingMode::Lossy,
            quality: 80,
            skip_non_beneficial: true,
        }
    }
}

/// Paths selected in the project tree or passed by the conversion dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageConvertRequest {
    /// Absolute paths inside the project root. Directories expand to their
    /// directly contained PNG/JPEG/WebP files.
    pub paths: Vec<PathBuf>,
    pub options: ImageConvertOptions,
}

/// One converted (or intentionally skipped) image row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageConvertItem {
    pub source: PathBuf,
    pub output: PathBuf,
    pub original_bytes: u64,
    /// Size of the encoded candidate; meaningful even when `skipped` keeps the
    /// original file.
    pub converted_bytes: u64,
    /// The conversion was not beneficial and the original file is kept.
    pub skipped: bool,
}

impl ImageConvertItem {
    /// Bytes the output will occupy once the batch is applied.
    pub fn effective_bytes(&self) -> u64 {
        if self.skipped {
            self.original_bytes
        } else {
            self.converted_bytes
        }
    }

    /// Bytes saved by this item (negative when the output would grow and
    /// skipping is disabled).
    pub fn saved_bytes(&self) -> i64 {
        self.original_bytes as i64 - self.effective_bytes() as i64
    }
}

/// A path that could not be planned or converted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageConvertFailure {
    pub source: PathBuf,
    pub message: String,
}

/// Result of an estimate or a batch conversion.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageConvertReport {
    pub items: Vec<ImageConvertItem>,
    pub failures: Vec<ImageConvertFailure>,
    /// Sum of the original sizes of `items`.
    pub total_original_bytes: u64,
    /// Sum of the effective output sizes of `items` (skipped items keep their
    /// original size).
    pub total_output_bytes: u64,
    /// Files actually written by a conversion batch.
    pub converted_files: Vec<PathBuf>,
}

impl ImageConvertReport {
    pub fn saved_bytes(&self) -> u64 {
        self.total_original_bytes
            .saturating_sub(self.total_output_bytes)
    }

    /// Saved percentage of the original bytes, clamped to `0..=100`.
    pub fn savings_percent(&self) -> f32 {
        if self.total_original_bytes == 0 {
            return 0.0;
        }
        (self.saved_bytes() as f32 / self.total_original_bytes as f32 * 100.0).clamp(0.0, 100.0)
    }

    /// True when every planned item is skipped or no item exists.
    pub fn has_writable_items(&self) -> bool {
        self.items.iter().any(|item| !item.skipped)
    }
}

/// Decoded candidate output for the dialog's before/after preview.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageConvertPreview {
    pub item: ImageConvertItem,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
