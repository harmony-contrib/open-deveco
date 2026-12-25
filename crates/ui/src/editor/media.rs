//! Editor media preview: raster images and SVG documents rendered inside the
//! main editor area with zoom, background, grid, pixel readout and metadata.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use nsh_base::theme;
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use open_deveco_core::{MediaKind, MediaPreview};

use crate::controls::{button, hint_tooltip, icon_button, lucide_icon, scope_chip, spinner_icon};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

/// Minimum continuous zoom factor (10%).
pub(crate) const MIN_ZOOM: f32 = 0.10;
/// Maximum continuous zoom factor (1600%).
pub(crate) const MAX_ZOOM: f32 = 16.0;
/// Zoom at which the pixel grid appears automatically (600%).
pub(crate) const GRID_MIN_SCALE: f32 = 6.0;

/// Media preview zoom modes.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum MediaZoom {
    #[default]
    Fit,
    Actual,
    Double,
    /// Continuous zoom used by the wheel and +/- buttons.
    Custom(f32),
}

impl MediaZoom {
    pub(crate) fn scale(self, fit: f32) -> f32 {
        let raw = match self {
            Self::Fit => fit,
            Self::Actual => 1.0,
            Self::Double => 2.0,
            Self::Custom(scale) => scale,
        };
        clamp_zoom(raw)
    }
}

pub(crate) fn clamp_zoom(scale: f32) -> f32 {
    if !scale.is_finite() {
        return 1.0;
    }
    scale.clamp(MIN_ZOOM, MAX_ZOOM)
}

pub(crate) fn wheel_zoom_scale(current: f32, delta_y: f32) -> f32 {
    if delta_y == 0.0 || !delta_y.is_finite() {
        return clamp_zoom(current);
    }
    let factor = (-delta_y * 0.0025).exp();
    clamp_zoom(current * factor)
}

pub(crate) fn zoom_step_scale(current: f32, direction: i32) -> f32 {
    let factor = if direction > 0 { 1.25 } else { 0.8 };
    clamp_zoom(current * factor)
}

pub(crate) fn grid_visible(override_value: Option<bool>, scale: f32) -> bool {
    override_value.unwrap_or(scale >= GRID_MIN_SCALE)
}

/// Canvas backdrop behind the transparent image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaBackground {
    #[default]
    Checkerboard,
    White,
    Black,
}

fn tid<const SPLIT: bool>(single: &'static str, split: &'static str) -> &'static str {
    if SPLIT { split } else { single }
}

const MAX_DIGEST_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
struct DiskStamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
    // Hash small/medium images so same-length overwrites within coarse mtime resolution invalidate.
    digest: Option<u64>,
}

impl DiskStamp {
    fn capture(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        let len = meta.len();
        let modified = meta.modified().ok();
        let digest = (len <= MAX_DIGEST_BYTES)
            .then(|| std::fs::read(path).ok().map(|bytes| fnv1a64(&bytes)))
            .flatten();
        Some(Self {
            len,
            modified,
            digest,
        })
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[derive(Clone)]
struct LoadedMedia {
    path: PathBuf,
    revision: u64,
    stamp: Option<DiskStamp>,
    preview: Result<Arc<MediaPreview>, String>,
}

#[derive(Clone, PartialEq, Eq)]
struct PendingMedia {
    path: PathBuf,
    revision: u64,
    stamp: Option<DiskStamp>,
}

#[derive(Clone, Default)]
struct MediaState<const SPLIT: bool> {
    loaded: Option<LoadedMedia>,
    pending: Option<PendingMedia>,
    zoom: MediaZoom,
    background: MediaBackground,
    grid: Option<bool>,
    generation: u64,
}

#[derive(Clone, Default)]
struct HoverState<const SPLIT: bool>(Option<(u32, u32)>);

fn state<const SPLIT: bool>() -> Signal<MediaState<SPLIT>> {
    crate::projects::local::<MediaState<SPLIT>>()
}

fn hover_state<const SPLIT: bool>() -> Signal<HoverState<SPLIT>> {
    crate::projects::local::<HoverState<SPLIT>>()
}

pub(crate) fn reset_workspace() {
    reset::<false>();
    reset::<true>();
}

fn reset<const SPLIT: bool>() {
    state::<SPLIT>().update(|s| {
        *s = MediaState {
            generation: s.generation + 1,
            ..Default::default()
        }
    });
    hover_state::<SPLIT>().update(|h| h.0 = None);
}

fn request_current<const SPLIT: bool>(path: &Path, generation: u64) -> bool {
    state::<SPLIT>().with_untracked(|s| {
        s.generation == generation
            && s.pending
                .as_ref()
                .is_some_and(|pending| pending.path.as_path() == path)
    })
}

fn invalidate_in<const SPLIT: bool>(matches: impl Fn(&Path) -> bool) {
    state::<SPLIT>().update(|s| {
        let mut invalidated = false;
        if s.loaded
            .as_ref()
            .is_some_and(|loaded| matches(&loaded.path))
        {
            s.loaded = None;
            invalidated = true;
        }
        if s.pending
            .as_ref()
            .is_some_and(|pending| matches(&pending.path))
        {
            s.pending = None;
            invalidated = true;
        }
        if invalidated {
            s.generation += 1;
        }
    });
    hover_state::<SPLIT>().update(|h| h.0 = None);
}

pub(crate) fn invalidate_pane_path(split: bool, path: &Path) {
    if split {
        invalidate_in::<true>(|candidate| candidate == path);
    } else {
        invalidate_in::<false>(|candidate| candidate == path);
    }
}

pub(crate) fn invalidate_paths(paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    invalidate_in::<false>(|candidate| paths.iter().any(|p| p == candidate));
    invalidate_in::<true>(|candidate| paths.iter().any(|p| p == candidate));
}

#[cfg(test)]
pub(crate) fn check_window_isolation(visit: &mut impl FnMut(&mut dyn FnMut(u64))) {
    let mode = |id| {
        if id == 0 {
            MediaZoom::Double
        } else {
            MediaZoom::Actual
        }
    };
    let background_for = |id| {
        if id == 0 {
            MediaBackground::White
        } else {
            MediaBackground::Black
        }
    };
    let file = Path::new("logo.png");
    visit(&mut |id| {
        set_zoom::<false>(mode(id));
        set_zoom::<true>(mode(1 - id));
        set_background::<false>(background_for(id));
        set_background::<true>(background_for(1 - id));
        state::<false>().update(|s| {
            s.pending = Some(PendingMedia {
                path: file.into(),
                revision: 0,
                stamp: None,
            });
            s.grid = Some(id == 0);
        });
    });
    visit(&mut |id| {
        assert_eq!(zoom::<false>(), mode(id));
        assert_eq!(zoom::<true>(), mode(1 - id));
        assert_eq!(background::<false>(), background_for(id));
        assert_eq!(background::<true>(), background_for(1 - id));
        assert_eq!(state::<false>().with_untracked(|s| s.grid), Some(id == 0));
        let generation = state::<false>().with_untracked(|s| s.generation);
        assert!(request_current::<false>(file, generation));
        reset_workspace();
        state::<false>().update(|s| {
            s.pending = Some(PendingMedia {
                path: file.into(),
                revision: 0,
                stamp: None,
            });
        });
        assert!(!request_current::<false>(file, generation));
        assert_eq!(zoom::<false>(), MediaZoom::Fit);
        assert_eq!(zoom::<true>(), MediaZoom::Fit);
        assert_eq!(background::<false>(), MediaBackground::Checkerboard);
        assert_eq!(background::<true>(), MediaBackground::Checkerboard);
        assert_eq!(state::<false>().with_untracked(|s| s.grid), None);
        reset_workspace();
    });
}

pub(crate) fn zoom<const SPLIT: bool>() -> MediaZoom {
    state::<SPLIT>().with(|s| s.zoom)
}

pub(crate) fn set_zoom<const SPLIT: bool>(next: MediaZoom) {
    state::<SPLIT>().update(|s| s.zoom = next);
}

#[cfg(test)]
pub(crate) fn background<const SPLIT: bool>() -> MediaBackground {
    state::<SPLIT>().with(|s| s.background)
}

pub(crate) fn set_background<const SPLIT: bool>(next: MediaBackground) {
    state::<SPLIT>().update(|s| s.background = next);
}

fn zoom_by_wheel<const SPLIT: bool>(delta_y: f32, fit: f32) {
    let current = zoom::<SPLIT>().scale(fit);
    set_zoom::<SPLIT>(MediaZoom::Custom(wheel_zoom_scale(current, delta_y)));
    hover_state::<SPLIT>().update(|h| h.0 = None);
}

fn zoom_by_step<const SPLIT: bool>(direction: i32, fit: f32) {
    let current = zoom::<SPLIT>().scale(fit);
    set_zoom::<SPLIT>(MediaZoom::Custom(zoom_step_scale(current, direction)));
    hover_state::<SPLIT>().update(|h| h.0 = None);
}

fn toggle_grid<const SPLIT: bool>(fit: f32) {
    let scale = zoom::<SPLIT>().scale(fit);
    let visible = state::<SPLIT>().with(|s| grid_visible(s.grid, scale));
    state::<SPLIT>().update(|s| s.grid = Some(!visible));
}

pub(super) fn media_root(folders: Vec<PathBuf>, path: &Path) -> Option<PathBuf> {
    folders
        .into_iter()
        .filter(|folder| path.starts_with(folder))
        .max_by_key(|folder| folder.components().count())
}

fn ensure_loaded<const SPLIT: bool>(path: &Path, retry_errors: bool) {
    let requested = path.to_path_buf();
    let revision = store::preview_revision();
    let stamp = DiskStamp::capture(&requested);
    let should_load = state::<SPLIT>().with_untracked(|s| {
        let fresh_loaded = s.loaded.as_ref().is_some_and(|loaded| {
            loaded.path == requested
                && loaded.revision == revision
                && loaded.stamp == stamp
                && (loaded.preview.is_ok() || !retry_errors)
        });
        let same_pending = s.pending.as_ref().is_some_and(|pending| {
            pending.path == requested && pending.revision == revision && pending.stamp == stamp
        });
        !fresh_loaded && !same_pending
    });
    if !should_load {
        return;
    }
    let pending_entry = PendingMedia {
        path: requested.clone(),
        revision,
        stamp: stamp.clone(),
    };
    state::<SPLIT>().update(|s| {
        s.generation += 1;
        // A rapid switch back to the previous image or stale revision must supersede prior work.
        s.loaded = None;
        s.pending = Some(pending_entry);
    });
    hover_state::<SPLIT>().update(|h| h.0 = None);
    let generation = state::<SPLIT>().with_untracked(|s| s.generation);
    // A second workspace folder may own the file. Only supply roots from
    // this window; the project service checks the canonical path again.
    let root = media_root(untracked(store::workspace_folders), path)
        .unwrap_or_else(|| untracked(store::current_project_root));
    let project = app_services().project;
    let target = requested.clone();
    crate::plugins::background_task(
        move |_| {
            project
                .read_media_preview(&root, &target)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if !request_current::<SPLIT>(&requested, generation) {
                return;
            }
            hover_state::<SPLIT>().update(|h| h.0 = None);
            state::<SPLIT>().update(|s| {
                s.pending = None;
                s.loaded = Some(LoadedMedia {
                    path: requested,
                    revision,
                    stamp,
                    preview: result.map(Arc::new),
                });
            });
        },
    );
}

fn current_preview<const SPLIT: bool>() -> Option<LoadedMedia> {
    state::<SPLIT>().with(|s| s.loaded.clone())
}

pub(crate) fn pixel_from_position(
    position_x: f32,
    position_y: f32,
    scale: f32,
    width: u32,
    height: u32,
) -> Option<(u32, u32)> {
    if !scale.is_finite() || scale <= 0.0 || width == 0 || height == 0 {
        return None;
    }
    if position_x < 0.0 || position_y < 0.0 {
        return None;
    }
    let x = (position_x / scale).floor() as i64;
    let y = (position_y / scale).floor() as i64;
    if x < 0 || y < 0 || x >= i64::from(width) || y >= i64::from(height) {
        return None;
    }
    Some((x as u32, y as u32))
}

pub(crate) fn pixel_at(rgba: &[u8], width: u32, height: u32, x: u32, y: u32) -> Option<[u8; 4]> {
    if x >= width || y >= height {
        return None;
    }
    let offset = (y as usize)
        .checked_mul(width as usize)?
        .checked_add(x as usize)?;
    let start = offset.checked_mul(4)?;
    let pixel = rgba.get(start..start.checked_add(4)?)?;
    Some([pixel[0], pixel[1], pixel[2], pixel[3]])
}

pub(crate) fn format_aarrggbb([r, g, b, a]: [u8; 4]) -> String {
    format!("#{a:02X}{r:02X}{g:02X}{b:02X}")
}

pub(crate) fn format_rgba([r, g, b, a]: [u8; 4]) -> String {
    format!("rgba({r}, {g}, {b}, {:.2})", f32::from(a) / 255.0)
}

pub(crate) fn grid_line_offsets(cells: u32, scale: f32) -> Vec<f32> {
    if !scale.is_finite() || scale <= 0.0 || cells <= 1 {
        return Vec::new();
    }
    let count = cells.min(1024) as usize;
    (1..count).map(|index| index as f32 * scale).collect()
}

/// Extract the SVG viewport size from `width`/`height` or `viewBox`.
pub(crate) fn svg_dimensions(svg: &str) -> (u32, u32) {
    let parse_attr = |name: &str| -> Option<f32> {
        let idx = svg.find(&format!("{name}="))?;
        let rest = &svg[idx + name.len() + 1..];
        let quote = rest.chars().next()?;
        let end = rest[1..].find(quote)?;
        let raw = &rest[1..1 + end];
        let number: String = raw
            .trim()
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        number.parse::<f32>().ok().filter(|value| *value > 0.0)
    };
    if let (Some(width), Some(height)) = (parse_attr("width"), parse_attr("height")) {
        return (width.round() as u32, height.round() as u32);
    }
    if let Some(idx) = svg.find("viewBox=") {
        let rest = &svg[idx + "viewBox=".len()..];
        let quote = rest.chars().find(|c| *c == '"' || *c == '\'');
        if let Some(q) = quote
            && let Some(end) = rest.find(q).and_then(|start| rest[start + 1..].find(q))
        {
            let parts: Vec<f32> = rest[1..1 + end]
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter_map(|part| part.parse().ok())
                .collect();
            if parts.len() == 4 && parts[2] > 0.0 && parts[3] > 0.0 {
                return (parts[2].round() as u32, parts[3].round() as u32);
            }
            if parts.len() == 2 {
                return (parts[0].round() as u32, parts[1].round() as u32);
            }
        }
    }
    (300, 150)
}

fn checkerboard(width: f32, height: f32) -> impl IntoElement {
    // Keep a single paint node at every zoom level. Cap the number of
    // squares for very large images without stretching each tile.
    canvas(move || {
        let step = 12f32.max(width.max(height) / 32.);
        let mut grid = Painter::new()
            .fill_color(color(crate::theme::role("transparency-a")))
            .fill_rect(0., 0., width, height)
            .fill_color(color(crate::theme::role("transparency-b")));
        for row in 0..(height / step).ceil() as usize {
            for col in ((row + 1) % 2..(width / step).ceil() as usize).step_by(2) {
                let (x, y) = (col as f32 * step, row as f32 * step);
                grid = grid.fill_rect(x, y, step.min(width - x), step.min(height - y));
            }
        }
        grid
    })
    .absolute()
    .inset_0()
    .size_full()
}

fn backdrop<const SPLIT: bool>(
    background: MediaBackground,
    width: f32,
    height: f32,
) -> impl IntoElement {
    let layer = view()
        .test_id(tid::<SPLIT>("media.backdrop", "media.split.backdrop"))
        .absolute()
        .inset_0()
        .size_full();
    match background {
        MediaBackground::Checkerboard => layer.child(checkerboard(width, height)),
        MediaBackground::White => layer.bg(AdaptiveColor::from(rgb(0xffffff))),
        MediaBackground::Black => layer.bg(AdaptiveColor::from(rgb(0x000000))),
    }
}

fn pixel_grid<const SPLIT: bool>(
    columns: u32,
    rows: u32,
    width: f32,
    height: f32,
    scale: f32,
) -> impl IntoElement {
    canvas(move || {
        let line = color(theme().muted_foreground).opacity(0.42);
        let mut grid = Painter::new().fill_color(line);
        for x in grid_line_offsets(columns, scale) {
            grid = grid.fill_rect(x, 0.0, 1.0, height);
        }
        for y in grid_line_offsets(rows, scale) {
            grid = grid.fill_rect(0.0, y, width, 1.0);
        }
        grid
    })
    .test_id(tid::<SPLIT>(
        "media.grid-overlay",
        "media.split.grid-overlay",
    ))
    .absolute()
    .inset_0()
    .size_full()
    .pointer_events(nsh_core::PointerEvents::None)
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / 1024.0 / 1024.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn swatch_button<const SPLIT: bool>(
    value: MediaBackground,
    label_key: &'static str,
    swatch: Option<u32>,
    test_key: &'static str,
) -> impl IntoElement {
    let active = move || state::<SPLIT>().with(|s| s.background == value);
    let swatch_view = match swatch {
        Some(hex) => view()
            .size(px(11.0))
            .rounded(px(2.0))
            .border_1()
            .border_color(|| theme().border)
            .bg(AdaptiveColor::from(rgb(hex)))
            .into_element(),
        None => {
            lucide_icon(Lucide::LayoutGrid, 13.0, || color(theme().muted_foreground)).into_element()
        }
    };
    button()
        .test_id(test_key)
        .accessibility_label(tr(label_key))
        .tooltip(hint_tooltip(tr(label_key)))
        .selected(active)
        .cursor_pointer()
        .w(px(22.0))
        .h(px(22.0))
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .border_1()
        .border_color(move || {
            if active() {
                theme().ring
            } else {
                theme().border
            }
        })
        .bg(move || {
            if active() {
                theme().accent
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().accent.opacity(0.65)))
        .active(|s| s.opacity(0.82))
        .on_press(move || set_background::<SPLIT>(value))
        .child(swatch_view)
}

fn toolbar<const SPLIT: bool>(
    path: &Path,
    preview: Option<&MediaPreview>,
    fit: Signal<f32>,
) -> impl IntoElement {
    let available = preview.is_some();
    let kind_label = match preview.map(|preview| preview.kind) {
        Some(MediaKind::Svg) => "media.kind_svg",
        Some(MediaKind::Raster) => "media.kind_image",
        None if MediaKind::from_path(path) == Some(MediaKind::Svg) => "media.kind_svg",
        None => "media.kind_image",
    };
    let raster = preview.is_some_and(|preview| preview.kind == MediaKind::Raster);
    let info = preview
        .map(|preview| {
            format!(
                "{} × {} · {}",
                preview.width,
                preview.height,
                format_bytes(preview.byte_len)
            )
        })
        .unwrap_or_default();
    let room = signal(350f32);
    let grid_active = move || {
        let scale = zoom::<SPLIT>().scale(fit.get());
        state::<SPLIT>().with(|s| grid_visible(s.grid, scale))
    };
    let grid_toggle = move || toggle_grid::<SPLIT>(fit.get_untracked());
    let grid_label = tr("media.grid");
    view()
        .test_id(tid::<SPLIT>(
            "media.zoom-toolbar",
            "media.split.zoom-toolbar",
        ))
        .disabled(!available)
        .disabled_style(|s| s.opacity(0.45))
        .w_full()
        .min_w(px(0.0))
        .h(px(34.0))
        .flex_shrink(0.)
        .px_1p5()
        .flex_row()
        .items_center()
        .gap_1p5()
        .border_b_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .on_layout(move |b: &Bounds<Points>| room.set(b.size.width.0))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(
                    text(tr(kind_label))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(SharedString::from(info))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            view()
                .flex_shrink(0.)
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_0p5()
                        .child(swatch_button::<SPLIT>(
                            MediaBackground::Checkerboard,
                            "media.bg_checker",
                            None,
                            tid::<SPLIT>("media.bg.checker", "media.split.bg.checker"),
                        ))
                        .child(swatch_button::<SPLIT>(
                            MediaBackground::White,
                            "media.bg_white",
                            Some(0xffffff),
                            tid::<SPLIT>("media.bg.white", "media.split.bg.white"),
                        ))
                        .child(swatch_button::<SPLIT>(
                            MediaBackground::Black,
                            "media.bg_black",
                            Some(0x000000),
                            tid::<SPLIT>("media.bg.black", "media.split.bg.black"),
                        )),
                )
                .child(when(
                    move || raster,
                    move || {
                        icon_button(Lucide::LayoutGrid, grid_label, grid_active, grid_toggle)
                            .test_id(tid::<SPLIT>("media.grid", "media.split.grid"))
                    },
                ))
                .child(
                    icon_button(
                        Lucide::Minus,
                        tr("media.zoom_out"),
                        || false,
                        move || zoom_by_step::<SPLIT>(-1, fit.get_untracked()),
                    )
                    .disabled(!available)
                    .test_id(tid::<SPLIT>("media.zoom_out", "media.split.zoom_out")),
                )
                .child(
                    icon_button(
                        Lucide::Maximize,
                        tr("media.fit"),
                        move || zoom::<SPLIT>() == MediaZoom::Fit,
                        move || set_zoom::<SPLIT>(MediaZoom::Fit),
                    )
                    .disabled(!available)
                    .test_id(tid::<SPLIT>("media.fit", "media.split.fit")),
                )
                .child(
                    icon_button(
                        Lucide::Scan,
                        tr("media.actual"),
                        move || zoom::<SPLIT>() == MediaZoom::Actual,
                        move || set_zoom::<SPLIT>(MediaZoom::Actual),
                    )
                    .disabled(!available)
                    .test_id(tid::<SPLIT>("media.actual", "media.split.actual")),
                )
                .child(
                    icon_button(
                        Lucide::ZoomIn,
                        tr("media.double"),
                        move || zoom::<SPLIT>() == MediaZoom::Double,
                        move || set_zoom::<SPLIT>(MediaZoom::Double),
                    )
                    .disabled(!available)
                    .test_id(tid::<SPLIT>("media.double", "media.split.double")),
                )
                .child(
                    icon_button(
                        Lucide::Plus,
                        tr("media.zoom_in"),
                        || false,
                        move || zoom_by_step::<SPLIT>(1, fit.get_untracked()),
                    )
                    .disabled(!available)
                    .test_id(tid::<SPLIT>("media.zoom_in", "media.split.zoom_in")),
                )
                .child(when(
                    move || available && room.get() >= 200.,
                    move || {
                        view()
                            .h(px(20.0))
                            .px_1p5()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .bg(|| theme().muted)
                            .child(
                                text(move || {
                                    SharedString::from(format!(
                                        "{:.0}%",
                                        zoom::<SPLIT>().scale(fit.get()) * 100.0
                                    ))
                                })
                                .test_id(tid::<SPLIT>(
                                    "media.zoom-percent",
                                    "media.split.zoom-percent",
                                ))
                                .text_size(px(11.0))
                                .text_color(|| theme().muted_foreground),
                            )
                    },
                )),
        )
}

fn hover_status<const SPLIT: bool>(preview: Arc<MediaPreview>) -> impl IntoElement {
    view()
        .test_id(tid::<SPLIT>("media.status-bar", "media.split.status-bar"))
        .h(px(24.0))
        .w_full()
        .flex_shrink_0()
        .px_2()
        .flex_row()
        .items_center()
        .gap_2()
        .border_t_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .child(dynamic(move || {
            let Some((x, y)) = hover_state::<SPLIT>().with(|hover| hover.0) else {
                return text(tr("media.hover_hint"))
                    .text_size(px(11.0))
                    .text_color(|| theme().muted_foreground)
                    .into_element();
            };
            let pixel = preview
                .rgba
                .as_deref()
                .and_then(|rgba| pixel_at(rgba, preview.width, preview.height, x, y));
            let Some(pixel) = pixel else {
                return view().into_element();
            };
            let hex = format_aarrggbb(pixel);
            let css = format_rgba(pixel);
            let readout = format!("({x}, {y})  {hex}  {css}");
            let copy_value = hex.clone();
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(SharedString::from(readout))
                        .test_id(tid::<SPLIT>(
                            "media.pixel-readout",
                            "media.split.pixel-readout",
                        ))
                        .text_size(px(11.5))
                        .font_family("monospace")
                        .text_color(|| theme().foreground),
                )
                .child(
                    icon_button(
                        Lucide::Copy,
                        tr("media.copy_color"),
                        || false,
                        move || {
                            store::copy_text_to_clipboard(
                                &nsh_core::t!("media.copy_color"),
                                copy_value.clone(),
                            )
                        },
                    )
                    .test_id(tid::<SPLIT>("media.copy-color", "media.split.copy-color")),
                )
                .into_element()
        }))
}

fn viewer_view<const SPLIT: bool>(
    path: PathBuf,
    preview: Arc<MediaPreview>,
    fit: Signal<f32>,
) -> impl IntoElement {
    let base_w = preview.width.max(1) as f32;
    let base_h = preview.height.max(1) as f32;
    let preview_width = preview.width;
    let preview_height = preview.height;
    let raster = preview.kind == MediaKind::Raster;
    let viewport = signal((0f32, 0f32));
    let hover_preview = preview.clone();
    effect(move || {
        let (width, height) = viewport.get();
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let avail_w = (width - 48.0).max(40.0);
        let avail_h = (height - 48.0).max(40.0);
        let fit_scale = (avail_w / base_w).min(avail_h / base_h).min(4.0);
        if (fit.get_untracked() - fit_scale).abs() > 0.001 {
            fit.set(fit_scale);
        }
    });
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(toolbar::<SPLIT>(&path, Some(preview.as_ref()), fit))
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .on_layout(move |bounds: &Bounds<Points>| {
                    viewport.set((bounds.size.width.0, bounds.size.height.0));
                })
                .child(
                    scroll()
                        .horizontal()
                        .w_full()
                        .h(move || {
                            let (_, view_h) = viewport.get();
                            let height = base_h * zoom::<SPLIT>().scale(fit.get());
                            px(view_h.max(height + 24.))
                        })
                        .flex_shrink(0.)
                        .child(
                            view()
                                .w(move || {
                                    let (view_w, _) = viewport.get();
                                    let width = base_w * zoom::<SPLIT>().scale(fit.get());
                                    px(view_w.max(width + 24.))
                                })
                                .h_full()
                                .flex_shrink(0.)
                                .p_3()
                                .items_center()
                                .justify_center()
                                .child(dynamic(move || {
                                    let scale = zoom::<SPLIT>().scale(fit.get());
                                    let width = base_w * scale;
                                    let height = base_h * scale;
                                    let backdrop_mode = state::<SPLIT>().with(|s| s.background);
                                    let grid_on = raster
                                        && state::<SPLIT>().with(|s| grid_visible(s.grid, scale));
                                    let image_view = match preview.kind {
                                        MediaKind::Svg => svg(ImageSrc::svg_markup(
                                            preview.svg.as_deref().unwrap_or_default(),
                                        ))
                                        .w(px(width))
                                        .h(px(height))
                                        .into_element(),
                                        MediaKind::Raster => {
                                            let rgba = preview.rgba.clone().unwrap_or_default();
                                            image(ImageSrc::rgba(
                                                preview.width,
                                                preview.height,
                                                rgba,
                                            ))
                                            .w(px(width))
                                            .h(px(height))
                                            .into_element()
                                        }
                                    };
                                    let mut surface = view()
                                        .test_id(tid::<SPLIT>(
                                            "media.surface",
                                            "media.split.surface",
                                        ))
                                        .relative()
                                        .w(px(width))
                                        .h(px(height))
                                        .rounded(px(4.0))
                                        .overflow_hidden()
                                        .on_wheel(move |event: &nsh_core::WheelEvent| {
                                            let delta = event.delta.points(px(32.)).y.0;
                                            if delta != 0.0 {
                                                zoom_by_wheel::<SPLIT>(delta, fit.get_untracked());
                                            }
                                        })
                                        .on_mouse_move(move |event: &nsh_core::MouseEvent| {
                                            if !raster {
                                                return;
                                            }
                                            if let Some(pixel) = pixel_from_position(
                                                event.position.x.0,
                                                event.position.y.0,
                                                scale,
                                                preview_width,
                                                preview_height,
                                            ) {
                                                hover_state::<SPLIT>().update(|hover| {
                                                    if hover.0 != Some(pixel) {
                                                        hover.0 = Some(pixel);
                                                    }
                                                });
                                            }
                                        })
                                        .on_mouse_leave(move |_: &nsh_core::MouseEvent| {
                                            hover_state::<SPLIT>().update(|hover| hover.0 = None);
                                        })
                                        .child(backdrop::<SPLIT>(backdrop_mode, width, height))
                                        .child(
                                            view().absolute().left_0().top_0().child(image_view),
                                        );
                                    if grid_on {
                                        surface = surface.child(pixel_grid::<SPLIT>(
                                            preview.width,
                                            preview.height,
                                            width,
                                            height,
                                            scale,
                                        ));
                                    }
                                    surface.into_element()
                                })),
                        ),
                ),
        )
        .child(hover_status::<SPLIT>(hover_preview))
}

/// Render the media preview for a raster or SVG path.
pub fn media_preview_view(path: &Path) -> impl IntoElement {
    preview::<false>(path)
}

pub(super) fn preview<const SPLIT: bool>(path: &Path) -> impl IntoElement {
    let requested = path.to_path_buf();
    let load_path = path.to_path_buf();
    let retry_errors = signal(true);
    // Trigger the async load from an effect so rendering stays a pure read.
    effect(move || {
        let retry = retry_errors.get_untracked();
        retry_errors.set(false);
        ensure_loaded::<SPLIT>(&load_path, retry);
    });
    let fit = signal(1.0f32);
    dynamic(move || {
        let Some(loaded) = current_preview::<SPLIT>().filter(|loaded| loaded.path == requested)
        else {
            return view()
                .test_id(tid::<SPLIT>("media.loading", "media.split.loading"))
                .w_full()
                .h_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(spinner_icon(14.0, || color(theme().ring)))
                .child(text(tr("media.loading")).text_color(|| theme().muted_foreground))
                .into_element();
        };
        let preview = match &loaded.preview {
            Ok(preview) => preview.clone(),
            Err(err) => {
                return view()
                    .w_full()
                    .h_full()
                    .flex_col()
                    .child(toolbar::<SPLIT>(&loaded.path, None, fit))
                    .child(
                        view()
                            .test_id(tid::<SPLIT>("media.error", "media.split.error"))
                            .flex_1()
                            .w_full()
                            .min_w(px(0.0))
                            .items_center()
                            .justify_center()
                            .flex_col()
                            .gap_2()
                            .p_6()
                            .child(lucide_icon(Lucide::CircleExclamationPoint, 28., || {
                                color(theme().destructive)
                            }))
                            .child(
                                text(tr("media.image_error"))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(|| theme().foreground),
                            )
                            .child(
                                text(tr("media.repair_hint"))
                                    .min_w(px(0.0))
                                    .whitespace_normal()
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            )
                            .child(
                                text(SharedString::from(err.clone()))
                                    .min_w(px(0.0))
                                    .whitespace_normal()
                                    .text_size(px(12.0))
                                    .text_color(|| theme().destructive),
                            ),
                    )
                    .into_element();
            }
        };
        viewer_view::<SPLIT>(loaded.path.clone(), preview, fit).into_element()
    })
}

/// SVG editor mode bar: Code, Split or Preview.
pub(crate) fn svg_toolbar(mode: Signal<super::markdown::PreviewMode>) -> impl IntoElement {
    view()
        .h(px(28.))
        .w_full()
        .px_2()
        .flex_row()
        .items_center()
        .justify_between()
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text(tr("media.svg_title"))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    scope_chip(
                        tr("media.svg_code"),
                        move || mode.get() == super::markdown::PreviewMode::Editor,
                        move || mode.set(super::markdown::PreviewMode::Editor),
                    )
                    .test_id("media.svg.mode-code"),
                )
                .child(
                    scope_chip(
                        tr("media.svg_split"),
                        move || mode.get() == super::markdown::PreviewMode::Split,
                        move || mode.set(super::markdown::PreviewMode::Split),
                    )
                    .test_id("media.svg.mode-split"),
                )
                .child(
                    scope_chip(
                        tr("media.svg_preview"),
                        move || mode.get() == super::markdown::PreviewMode::Preview,
                        move || mode.set(super::markdown::PreviewMode::Preview),
                    )
                    .test_id("media.svg.mode-preview"),
                ),
        )
}

/// Live SVG vector preview rendered from the pane's editable source buffer.
pub(super) fn svg_live_preview<const SPLIT: bool>() -> impl IntoElement {
    let source = computed(move || store::pane_content(SPLIT));
    let fit = signal(1.0f32);
    dynamic(move || {
        let content = source.get();
        let markup = content.as_str();
        if markup.trim().is_empty() {
            return view()
                .test_id(tid::<SPLIT>("svg-preview", "svg.split-preview"))
                .flex_1()
                .w_full()
                .h_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .items_center()
                .justify_center()
                .child(
                    text(tr("media.svg_empty"))
                        .text_size(px(12.0))
                        .text_color(|| theme().muted_foreground),
                )
                .into_element();
        }
        let (width, height) = svg_dimensions(markup);
        let preview = Arc::new(MediaPreview {
            kind: MediaKind::Svg,
            width,
            height,
            byte_len: markup.len() as u64,
            rgba: None,
            svg: Some(markup.to_owned()),
        });
        let path = store::pane_path(SPLIT).unwrap_or_else(|| PathBuf::from("icon.svg"));
        view()
            .test_id(tid::<SPLIT>("svg-preview", "svg.split-preview"))
            .flex_1()
            .w_full()
            .h_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .child(viewer_view::<SPLIT>(path, preview, fit))
            .into_element()
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use nsh_base::button;
    use nsh_engine::{EngineConfig, Points, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreError, CoreResult, Diagnostic, LanguageId, LayeredIconRequest,
        LayeredIconResult, LogRecordLevel, LogService, LspService, MediaPreview, OutlineSymbol,
        ProjectInfo, ProjectService, ProjectTreeItem, RecentProjectRecord, ResourceEntry,
        ToolchainSettings,
    };

    use super::*;
    use crate::i18n::LanguageOption;
    use crate::services::set_app_services;

    #[test]
    fn media_uses_the_nearest_root_in_this_window_only() {
        let folders = vec!["first".into(), "second/icons".into(), "second".into()];
        let icon = Path::new("second/icons/image.png");
        assert_eq!(
            media_root(folders.clone(), icon),
            Some("second/icons".into())
        );
        assert_eq!(
            media_root(folders.clone(), Path::new("second/logo.svg")),
            Some("second".into())
        );
        assert_eq!(
            media_root(folders, Path::new("second-copy/image.png")),
            None
        );
        assert_eq!(media_root(vec!["first".into()], icon), None);
    }

    #[test]
    fn continuous_zoom_and_grid_math_clamp_to_viewer_limits() {
        assert_eq!(clamp_zoom(0.01), MIN_ZOOM);
        assert_eq!(clamp_zoom(99.0), MAX_ZOOM);
        assert!((MediaZoom::Actual.scale(0.3) - 1.0).abs() < f32::EPSILON);
        assert!((MediaZoom::Double.scale(0.3) - 2.0).abs() < f32::EPSILON);
        assert!((MediaZoom::Custom(5.5).scale(0.3) - 5.5).abs() < f32::EPSILON);
        assert!(wheel_zoom_scale(1.0, -32.0) > 1.0);
        assert!(wheel_zoom_scale(1.0, 32.0) < 1.0);
        assert_eq!(wheel_zoom_scale(1.0, 0.0), 1.0);
        assert_eq!(wheel_zoom_scale(MAX_ZOOM, -1000.0), MAX_ZOOM);
        assert!(zoom_step_scale(1.0, 1) > 1.0);
        assert!(zoom_step_scale(1.0, -1) < 1.0);
        assert!(!grid_visible(None, 5.99));
        assert!(grid_visible(None, 6.0));
        assert!(!grid_visible(Some(false), 6.0));
        assert!(grid_visible(Some(true), 1.0));
    }

    #[test]
    fn pixel_readout_and_grid_boundaries_are_consistent() {
        assert_eq!(pixel_from_position(12.0, 8.0, 4.0, 6, 4), Some((3, 2)));
        assert_eq!(pixel_from_position(0.0, 0.0, 4.0, 6, 4), Some((0, 0)));
        assert_eq!(pixel_from_position(24.0, 0.0, 4.0, 6, 4), None);
        assert_eq!(pixel_from_position(-1.0, 0.0, 4.0, 6, 4), None);
        let rgba = [
            0x12, 0x34, 0x56, 0xff, 0xaa, 0xbb, 0xcc, 0x80, 1, 2, 3, 4, 5, 6, 7, 8,
        ];
        assert_eq!(pixel_at(&rgba, 2, 2, 0, 0), Some([0x12, 0x34, 0x56, 0xff]));
        assert_eq!(pixel_at(&rgba, 2, 2, 1, 0), Some([0xaa, 0xbb, 0xcc, 0x80]));
        assert_eq!(pixel_at(&rgba, 2, 2, 1, 1), Some([5, 6, 7, 8]));
        assert_eq!(pixel_at(&rgba, 2, 2, 2, 0), None);
        assert_eq!(format_aarrggbb([0x12, 0x34, 0x56, 0xff]), "#FF123456");
        assert_eq!(
            format_rgba([0x12, 0x34, 0x56, 0xff]),
            "rgba(18, 52, 86, 1.00)"
        );
        assert_eq!(format_rgba([0, 0, 0, 0]), "rgba(0, 0, 0, 0.00)");
        assert_eq!(grid_line_offsets(4, 6.0), vec![6.0, 12.0, 18.0]);
        assert!(grid_line_offsets(0, 6.0).is_empty());
        assert!(grid_line_offsets(1, 6.0).is_empty());
    }

    #[test]
    fn svg_dimensions_read_width_height_or_viewbox() {
        assert_eq!(
            svg_dimensions("<svg xmlns='http://www.w3.org/2000/svg' width='24' height='16'></svg>"),
            (24, 16)
        );
        assert_eq!(
            svg_dimensions("<svg viewBox='0 0 120.5 60.2'></svg>"),
            (121, 60)
        );
        assert_eq!(svg_dimensions("<svg></svg>"), (300, 150));
    }

    struct MockMedia {
        preview: Result<MediaPreview, String>,
        writes: Arc<std::sync::Mutex<Vec<PathBuf>>>,
    }

    impl LspService for MockMedia {
        fn name(&self) -> &'static str {
            "mock-lsp"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, content: &str) -> CoreResult<String> {
            Ok(content.to_owned())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
    }

    impl ProjectService for MockMedia {
        fn name(&self) -> &'static str {
            "mock-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                name: "MediaTest".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
                arkui_x: None,
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &Path) -> CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(&self, path: &Path, _: &str) -> CoreResult<()> {
            self.writes.lock().unwrap().push(path.to_path_buf());
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn read_media_preview(&self, _: &Path, _: &Path) -> CoreResult<MediaPreview> {
            self.preview.clone().map_err(CoreError::InvalidInput)
        }
        fn create_layered_icon(
            &self,
            _: &Path,
            req: &LayeredIconRequest,
        ) -> CoreResult<LayeredIconResult> {
            Ok(LayeredIconResult {
                config_path: req.media_dir.join("icon.json"),
                files: Vec::new(),
            })
        }
    }

    impl LogService for MockMedia {
        fn name(&self) -> &'static str {
            "mock-log"
        }
        fn level(&self) -> LogRecordLevel {
            LogRecordLevel::Error
        }
        fn set_level(&self, _: LogRecordLevel) {}
        fn log_dir(&self) -> PathBuf {
            PathBuf::from("/tmp/logs")
        }
        fn current_log_file(&self) -> PathBuf {
            PathBuf::from("/tmp/logs/open-deveco.log")
        }
        fn write(&self, _: LogRecordLevel, _: &str, _: &str) -> CoreResult<bool> {
            Ok(false)
        }
        fn recent_lines(&self, _: usize) -> CoreResult<Vec<String>> {
            Ok(Vec::new())
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    fn install(preview: Result<MediaPreview, String>) -> Restore {
        let prev = app_services();
        let restore = Restore(prev.clone());
        let mock = Arc::new(MockMedia {
            preview,
            writes: Arc::new(std::sync::Mutex::new(Vec::new())),
        });
        let stub = Arc::new(crate::services::test_services());
        set_app_services(AppServices {
            ai: None,
            tests: prev.tests,
            plugins: Arc::new(open_deveco_core::plugin::NoPlugins),
            plugin_tools: Arc::new(open_deveco_core::plugin::NoTools),
            syntax: Arc::new(open_deveco_core::NoSyntax),
            lsp: mock.clone(),
            project: mock.clone(),
            sdk: prev.sdk,
            build: prev.build,
            device: prev.device,
            dap: prev.dap,
            preview: prev.preview,
            profiler: prev.profiler,
            terminal: prev.terminal,
            log: mock,
            cj: stub.cj.clone(),
            rs: stub.rs.clone(),
            cpp: stub.cpp.clone(),
        });
        restore
    }

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let path = PathBuf::from("/proj/res/base/media/logo.png");
        view()
            .w(px(900.0))
            .h(px(560.0))
            .child(media_preview_view(&path))
    }

    #[component]
    fn ErrorHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let path = PathBuf::from("/proj/res/base/media/broken.png");
        view()
            .w(px(900.0))
            .h(px(560.0))
            .child(media_preview_view(&path))
    }

    fn rgb_preview() -> MediaPreview {
        MediaPreview {
            kind: MediaKind::Raster,
            width: 6,
            height: 4,
            byte_len: 96,
            rgba: Some(vec![255; 6 * 4 * 4]),
            svg: None,
        }
    }

    #[test]
    fn raster_preview_renders_metadata_and_zoom_controls() -> Result<(), String> {
        let _restore = install(Ok(rgb_preview()));
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = Size::new(Points(900.0), Points(560.0));
        let mut app = Headless::start(config).expect("headless media preview should start");
        app.wait_for("6 × 4 · 96 B")?;
        app.wait_for("id:media.fit")?;
        app.press("id:media.actual")?;
        app.wait_for("id:media.double")?;
        Ok(())
    }

    #[test]
    fn viewer_supports_wheel_zoom_grid_background_and_pixel_readout() -> Result<(), String> {
        let _restore = install(Ok(rgb_preview()));
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(900.0), Points(560.0));
        let mut app = Headless::start(config).expect("headless media preview should start");
        app.wait_for("id:media.surface")?;
        // 100% is exactly 6 × 4; wheel over the image zooms continuously.
        app.press("id:media.actual")?;
        app.wait_for("100%")?;
        app.wheel("id:media.surface", point(px(0.), px(-30.)))?;
        app.wait_for("108%")?;
        // White/black backgrounds are selectable and the automatic grid shows at >= 600%.
        assert!(!app.screen().matches("id:media.grid-overlay")?);
        app.press("id:media.bg.black")?;
        assert!(app.screen().selected("id:media.bg.black")?);
        app.press("id:media.bg.white")?;
        assert!(app.screen().selected("id:media.bg.white")?);
        app.press("id:media.double")?;
        for _ in 0..5 {
            app.press("id:media.zoom_in")?;
        }
        app.wait_for("id:media.grid-overlay")?;
        app.press("id:media.grid")?;
        app.wait_for_gone(
            "id:media.grid-overlay",
            std::time::Duration::from_millis(500),
        )?;
        // Hover at the image center reads pixel (3, 2) on the white fixture.
        app.press("id:media.fit")?;
        app.hover("id:media.surface")?;
        app.wait_for("text:/\\(3, 2\\)/")?;
        app.wait_for("text:/#FFFFFFFF/")?;
        app.wait_for("text:/rgba\\(255, 255, 255, 1\\.00\\)/")?;
        app.press("id:media.copy-color")?;
        assert_eq!(app.screen().clipboard(), Some("#FFFFFFFF"));
        Ok(())
    }

    #[component]
    fn SplitHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/app-icon.png");
        store::open_diagnostic_location(path.clone(), 1, 1);
        store::split_tab(
            store::active_file_index().unwrap(),
            store::SplitDirection::Down,
        );
        view()
            .w(px(900.))
            .h(px(560.))
            .flex_col()
            .child(view().w_full().h(px(270.)).child(media_preview_view(&path)))
            .child(super::super::pane::split_editor_view())
    }

    #[test]
    fn split_and_primary_show_independent_zoom_controls() -> Result<(), String> {
        let _restore = install(Ok(rgb_preview()));
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SplitHarness>());
        config.viewport = Size::new(Points(900.), Points(560.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:media.actual")?;
        app.wait_for("id:media.split.double")?;
        app.press("id:media.actual")?;
        app.press("id:media.split.double")?;
        app.wait_for("100%")?;
        app.wait_for("200%")
    }

    #[component]
    fn SaveHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let path = PathBuf::from("/tmp/open-deveco-media-save-test/logo.png");
        view()
            .w(px(900.0))
            .h(px(560.0))
            .flex_col()
            .child(
                button()
                    .test_id("media.open")
                    .on_press(move || {
                        crate::store::open_diagnostic_location(path.clone(), 1, 1);
                    })
                    .child("Open"),
            )
            .child(
                button()
                    .test_id("media.save")
                    .on_press(crate::store::save_active_file)
                    .child("Save"),
            )
            .child(
                button()
                    .test_id("media.format")
                    .on_press(crate::store::format_active_file)
                    .child("Format"),
            )
    }

    #[test]
    fn saving_or_formatting_a_media_tab_never_writes_the_buffer_back() -> Result<(), String> {
        let dir = std::env::temp_dir().join("open-deveco-media-save-test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("logo.png"), b"png").unwrap();
        let prev = app_services();
        let restore = Restore(prev.clone());
        let writes = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mock = Arc::new(MockMedia {
            preview: Ok(rgb_preview()),
            writes: writes.clone(),
        });
        let stub = Arc::new(crate::services::test_services());
        set_app_services(AppServices {
            ai: None,
            tests: prev.tests,
            plugins: Arc::new(open_deveco_core::plugin::NoPlugins),
            plugin_tools: Arc::new(open_deveco_core::plugin::NoTools),
            syntax: Arc::new(open_deveco_core::NoSyntax),
            lsp: mock.clone(),
            project: mock.clone(),
            sdk: prev.sdk,
            build: prev.build,
            device: prev.device,
            dap: prev.dap,
            preview: prev.preview,
            profiler: prev.profiler,
            terminal: prev.terminal,
            log: mock,
            cj: stub.cj.clone(),
            rs: stub.rs.clone(),
            cpp: stub.cpp.clone(),
        });
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SaveHarness>());
        config.viewport = Size::new(Points(900.0), Points(560.0));
        let mut app = Headless::start(config).expect("headless media save harness should start");
        app.wait_for("id:media.open")?;
        app.press("id:media.open")?;
        app.press("id:media.save")?;
        app.press("id:media.format")?;
        assert!(
            writes.lock().unwrap().is_empty(),
            "media tabs must not write placeholder content back"
        );
        drop(restore);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn damaged_media_reports_the_backend_error() -> Result<(), String> {
        let _restore = install(Err("unsupported image".into()));
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ErrorHarness>());
        config.viewport = Size::new(Points(900.0), Points(560.0));
        let mut app = Headless::start(config).expect("headless media preview should start");
        app.wait_for("Image not loaded")?;
        app.wait_for("invalid input: unsupported image")?;
        assert!(!app.screen().enabled("id:media.fit")?);
        assert!(!app.screen().enabled("id:media.zoom-toolbar")?);
        Ok(())
    }

    #[component]
    fn SvgDesignHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::highlighter::register_ide_languages();
        store::seed_dirty_project_file("icon.svg");
        store::update_active_content(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"12\" height=\"8\"><rect width=\"12\" height=\"8\" fill=\"red\"/></svg>"
                .into(),
        );
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("svg.update")
                    .on_press(|| {
                        store::update_active_content(
                            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><rect width=\"40\" height=\"20\" fill=\"blue\"/></svg>"
                                .into(),
                        );
                    })
                    .child("Update"),
            )
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn svg_editor_switches_code_split_preview_and_updates_live() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SvgDesignHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(980.0), Points(570.0));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:svg-preview")?;
        app.wait_for("id:workspace-editor")?;
        app.wait_for("text:/12 × 8/")?;
        app.press("id:svg.update")?;
        app.wait_for("text:/40 × 20/")?;
        app.press("id:media.svg.mode-code")?;
        app.wait_for_gone("id:svg-preview", std::time::Duration::from_secs(1))?;
        app.wait_for("id:workspace-editor")?;
        app.press("id:media.svg.mode-preview")?;
        app.wait_for_gone("id:workspace-editor", std::time::Duration::from_secs(1))?;
        app.wait_for("id:svg-preview")?;
        app.press("id:media.svg.mode-split")?;
        app.wait_for("id:workspace-editor")?;
        app.wait_for("id:svg-preview")?;
        Ok(())
    }

    struct DecodeGate {
        expected: String,
        state: std::sync::Mutex<(bool, bool, bool)>,
        cvar: std::sync::Condvar,
    }

    struct DiskMediaService {
        root: PathBuf,
        gate: Arc<std::sync::Mutex<Option<Arc<DecodeGate>>>>,
    }

    impl DiskMediaService {
        fn parse_test_image(raw: &str) -> Result<MediaPreview, String> {
            let mut parts = raw.split_whitespace();
            if parts.next() != Some("IMG") {
                return Err("corrupt image".into());
            }
            let width: u32 = parts
                .next()
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| "corrupt image".to_owned())?;
            let height: u32 = parts
                .next()
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| "corrupt image".to_owned())?;
            let rgba = vec![255; (width as usize) * (height as usize) * 4];
            Ok(MediaPreview {
                kind: MediaKind::Raster,
                width,
                height,
                byte_len: rgba.len() as u64,
                rgba: Some(rgba),
                svg: None,
            })
        }
    }

    impl LspService for DiskMediaService {
        fn name(&self) -> &'static str {
            "disk-media-lsp"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, content: &str) -> CoreResult<String> {
            Ok(content.to_owned())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
    }

    impl ProjectService for DiskMediaService {
        fn name(&self) -> &'static str {
            "disk-media-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                name: "DiskMedia".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
                arkui_x: None,
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            let mut items = Vec::new();
            if let Ok(entries) = std::fs::read_dir(root) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file() {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        items.push(ProjectTreeItem {
                            relative_path: name.clone(),
                            name,
                            parent_relative_path: None,
                            depth: 0,
                            is_dir: false,
                            language: None,
                            directory_role: None,
                            module_kind: None,
                            modified_ms: None,
                        });
                    }
                }
            }
            items.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
            Ok(items)
        }
        fn read_project_file(&self, path: &Path) -> CoreResult<String> {
            Ok(std::fs::read_to_string(path).unwrap_or_default())
        }
        fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn read_media_preview(&self, _: &Path, file: &Path) -> CoreResult<MediaPreview> {
            let raw = std::fs::read_to_string(file)
                .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
            let maybe_gate = {
                let mut slot = self.gate.lock().unwrap();
                if slot.as_ref().is_some_and(|g| raw.trim() == g.expected) {
                    slot.take()
                } else {
                    None
                }
            };
            if let Some(gate) = maybe_gate {
                let mut state = gate.state.lock().unwrap();
                state.0 = true;
                gate.cvar.notify_all();
                let mut state = gate
                    .cvar
                    .wait_timeout_while(state, std::time::Duration::from_secs(5), |s| !s.1)
                    .unwrap()
                    .0;
                state.2 = true;
                gate.cvar.notify_all();
            }
            Self::parse_test_image(&raw).map_err(CoreError::InvalidInput)
        }
        fn create_layered_icon(
            &self,
            _: &Path,
            req: &LayeredIconRequest,
        ) -> CoreResult<LayeredIconResult> {
            Ok(LayeredIconResult {
                config_path: req.media_dir.join("icon.json"),
                files: Vec::new(),
            })
        }
    }

    impl LogService for DiskMediaService {
        fn name(&self) -> &'static str {
            "disk-media-log"
        }
        fn level(&self) -> LogRecordLevel {
            LogRecordLevel::Error
        }
        fn set_level(&self, _: LogRecordLevel) {}
        fn log_dir(&self) -> PathBuf {
            self.root.join("logs")
        }
        fn current_log_file(&self) -> PathBuf {
            self.root.join("logs/open-deveco.log")
        }
        fn write(&self, _: LogRecordLevel, _: &str, _: &str) -> CoreResult<bool> {
            Ok(false)
        }
        fn recent_lines(&self, _: usize) -> CoreResult<Vec<String>> {
            Ok(Vec::new())
        }
    }

    fn install_disk_media(
        root: PathBuf,
        gate: Arc<std::sync::Mutex<Option<Arc<DecodeGate>>>>,
    ) -> Restore {
        let prev = app_services();
        let restore = Restore(prev.clone());
        let mock = Arc::new(DiskMediaService { root, gate });
        let stub = Arc::new(crate::services::test_services());
        set_app_services(AppServices {
            ai: None,
            tests: prev.tests,
            plugins: Arc::new(open_deveco_core::plugin::NoPlugins),
            plugin_tools: Arc::new(open_deveco_core::plugin::NoTools),
            syntax: Arc::new(open_deveco_core::NoSyntax),
            lsp: mock.clone(),
            project: mock.clone(),
            sdk: prev.sdk,
            build: prev.build,
            device: prev.device,
            dap: prev.dap,
            preview: prev.preview,
            profiler: prev.profiler,
            terminal: prev.terminal,
            log: mock,
            cj: stub.cj.clone(),
            rs: stub.rs.clone(),
            cpp: stub.cpp.clone(),
        });
        restore
    }

    #[component]
    fn ReloadHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let root = app_services().log.log_dir().parent().unwrap().to_path_buf();
        store::open_here(vec![root.clone()]);
        store::close_active_tab();
        let logo = root.join("logo.png");
        let broken = root.join("broken.png");
        view()
            .w(px(900.0))
            .h(px(620.0))
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .p_1()
                    .child(
                        button()
                            .test_id("reload.open_logo")
                            .on_press(move || store::open_diagnostic_location(logo.clone(), 1, 1))
                            .child("Open Logo"),
                    )
                    .child(
                        button()
                            .test_id("reload.open_broken")
                            .on_press(move || store::open_diagnostic_location(broken.clone(), 1, 1))
                            .child("Open Broken"),
                    )
                    .child(
                        button()
                            .test_id("reload.close")
                            .on_press(store::close_active_tab)
                            .child("Close Tab"),
                    )
                    .child(
                        button()
                            .test_id("reload.refresh")
                            .on_press(store::refresh_workspace_tree)
                            .child("Refresh Tree"),
                    ),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(super::super::pane::editor_pane()),
            )
    }

    #[test]
    fn reopening_replaced_or_repaired_media_invalidates_stale_cache_and_errors()
    -> Result<(), String> {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let logo = root.join("logo.png");
        let broken = root.join("broken.png");
        std::fs::write(&logo, b"IMG 6 4").unwrap();
        std::fs::write(&broken, b"BAD 00000").unwrap();

        let _restore = install_disk_media(root, Arc::new(std::sync::Mutex::new(None)));
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ReloadHarness>());
        config.viewport = Size::new(Points(900.0), Points(620.0));
        let mut app = Headless::start(config).unwrap();
        let timeout = std::time::Duration::from_secs(1);

        // Open logo.png, observe initial 6x4 dimensions, zoom to 100%, then close tab.
        app.wait_for("Open Logo")?;
        app.press("id:reload.open_logo")?;
        app.wait_for("text:/6 × 4/")?;
        app.press("id:media.actual")?;
        app.wait_for("100%")?;
        app.press("id:reload.close")?;
        app.wait_for_gone("id:media.zoom-toolbar", timeout)?;

        // Replace logo.png with different dimensions, refresh tree, and reopen directly.
        std::fs::write(&logo, b"IMG 16 12").unwrap();
        app.press("id:reload.refresh")?;
        app.press("id:reload.open_logo")?;
        app.wait_for("text:/16 × 12/")?;
        assert!(!app.screen().matches("text:/6 × 4/")?);
        app.press("id:reload.close")?;
        app.wait_for_gone("id:media.zoom-toolbar", timeout)?;

        // Open corrupt broken.png, observe error state, close, repair with same byte length, reopen.
        app.press("id:reload.open_broken")?;
        app.wait_for("id:media.error")?;
        app.wait_for("Image not loaded")?;
        app.wait_for("invalid input: corrupt image")?;
        app.press("id:reload.close")?;
        app.wait_for_gone("id:media.error", timeout)?;

        std::fs::write(&broken, b"IMG 08 04").unwrap();
        app.press("id:reload.open_broken")?;
        app.wait_for("text:/8 × 4/")?;
        assert!(!app.screen().matches("id:media.error")?);
        Ok(())
    }

    #[component]
    fn SplitReloadHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let root = app_services().log.log_dir().parent().unwrap().to_path_buf();
        store::open_here(vec![root.clone()]);
        store::close_active_tab();
        let logo = root.join("logo.png");
        store::open_diagnostic_location(logo.clone(), 1, 1);
        store::split_tab(
            store::active_file_index().unwrap(),
            store::SplitDirection::Right,
        );
        view()
            .w(px(960.0))
            .h(px(620.0))
            .flex_col()
            .child(
                button()
                    .test_id("split.bump")
                    .on_press(store::bump_preview_revision)
                    .child("Bump Preview"),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex_row()
                    .child(view().flex_1().h_full().child(media_preview_view(&logo)))
                    .child(
                        view()
                            .flex_1()
                            .h_full()
                            .child(super::super::pane::split_editor_view()),
                    ),
            )
    }

    #[test]
    fn stale_async_decode_never_overwrites_newer_revision_and_splits_refresh_independently()
    -> Result<(), String> {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let logo = root.join("logo.png");
        std::fs::write(&logo, b"IMG 6 4").unwrap();
        let gate_slot = Arc::new(std::sync::Mutex::new(None));
        let _restore = install_disk_media(root, gate_slot.clone());

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SplitReloadHarness>());
        config.viewport = Size::new(Points(960.0), Points(620.0));
        let mut app = Headless::start(config).unwrap();
        let timeout = std::time::Duration::from_secs(1);

        // Both panes open with independent zoom controls.
        app.wait_for("id:media.actual")?;
        app.wait_for("id:media.split.double")?;
        app.wait_for("text:/6 × 4/")?;
        app.press("id:media.actual")?;
        app.press("id:media.split.double")?;
        app.wait_for("100%")?;
        app.wait_for("200%")?;

        // Refresh while both panes stay open updates both panes while preserving per-pane zoom.
        std::fs::write(&logo, b"IMG 10 5").unwrap();
        app.press("id:split.bump")?;
        app.wait_for_gone("text:/6 × 4/", timeout)?;
        app.wait_for("text:/10 × 5/")?;
        app.wait_for("100%")?;
        app.wait_for("200%")?;

        // Slow decode #1 (12x6) enters gate, gets superseded by 24x12, and late return cannot overwrite 24x12.
        let gate = Arc::new(DecodeGate {
            expected: "IMG 12 6".into(),
            state: std::sync::Mutex::new((false, false, false)),
            cvar: std::sync::Condvar::new(),
        });
        *gate_slot.lock().unwrap() = Some(gate.clone());
        std::fs::write(&logo, b"IMG 12 6").unwrap();
        app.press("id:split.bump")?;
        app.wait_until(
            "slow decode entered gate",
            std::time::Duration::from_secs(3),
            |_| gate.state.lock().unwrap().0,
        )?;

        std::fs::write(&logo, b"IMG 24 12").unwrap();
        app.press("id:split.bump")?;
        app.wait_for("id:media.surface")?;
        app.wait_for("id:media.split.surface")?;
        app.wait_for("text:/24 × 12/")?;

        {
            let mut state = gate.state.lock().unwrap();
            state.1 = true;
            gate.cvar.notify_all();
            let state = gate
                .cvar
                .wait_timeout_while(state, std::time::Duration::from_secs(3), |s| !s.2)
                .unwrap()
                .0;
            assert!(state.2, "stale decode thread should exit gate");
        }
        // Pump the engine loop through real UI interactions after the stale result returns.
        app.press("id:media.fit")?;
        app.press("id:media.actual")?;
        app.wait_for("100%")?;
        app.wait_for("200%")?;
        app.wait_for("text:/24 × 12/")?;
        assert!(!app.screen().matches("text:/12 × 6/")?);
        Ok(())
    }
}
