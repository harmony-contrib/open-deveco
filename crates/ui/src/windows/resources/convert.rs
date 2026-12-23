//! Interactive batch image conversion dialog for WebP and PNG targets.

use std::path::PathBuf;
use std::time::Duration;

use nsh_base::theme;
use nsh_base::{SliderValue, slider};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use open_deveco_core::{
    ImageConvertFormat, ImageConvertOptions, ImageConvertPreview, ImageConvertReport, MediaKind,
    MediaPreview, WebPEncodingMode,
};

use crate::controls::{
    button, option_checkbox, primary_button, scope_chip, secondary_button, spinner_icon,
};
use crate::editor::media::format_bytes;
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

use super::shell;

#[derive(Clone, Default)]
struct ConvertState {
    open: bool,
    root: Option<PathBuf>,
    paths: Vec<PathBuf>,
    format: ImageConvertFormat,
    options: ImageConvertOptions,
    estimate: Option<Result<ImageConvertReport, String>>,
    estimating: bool,
    selected: Option<PathBuf>,
    original: Option<Result<MediaPreview, String>>,
    preview: Option<Result<ImageConvertPreview, String>>,
    loading_preview: bool,
    busy: bool,
    done: Option<Result<ImageConvertReport, String>>,
    estimate_revision: u64,
    preview_revision: u64,
    generation: u64,
}

fn state() -> Signal<ConvertState> {
    crate::projects::local::<ConvertState>()
}

pub(super) fn reset_workspace() {
    state().update(|s| {
        let generation = s.generation.wrapping_add(1);
        let estimate_revision = s.estimate_revision.wrapping_add(1);
        let preview_revision = s.preview_revision.wrapping_add(1);
        *s = ConvertState {
            generation,
            estimate_revision,
            preview_revision,
            ..Default::default()
        };
    });
}

#[cfg(test)]
pub(super) fn check_window_isolation(visit: &mut impl FnMut(&mut dyn FnMut(u64))) {
    let root = |id| PathBuf::from(format!("project-{id}"));
    let paths = |id| vec![root(id).join("resources/base/media/a.png")];
    let format = |id| {
        if id == 0 {
            ImageConvertFormat::WebP
        } else {
            ImageConvertFormat::Png
        }
    };
    visit(&mut |id| set_open(root(id), paths(id), format(id)));
    visit(&mut |id| {
        assert_eq!(state().with_untracked(|s| s.root.clone()), Some(root(id)));
        assert_eq!(state().with_untracked(|s| s.paths.clone()), paths(id));
        assert_eq!(state().with_untracked(|s| s.format), format(id));
        let generation = state().with_untracked(|s| s.generation);
        assert!(state().with_untracked(|s| s.open && s.generation == generation));
        reset_workspace();
        set_open(root(id), paths(id), format(id));
        assert!(!state().with_untracked(|s| s.open && s.generation == generation));
        reset_workspace();
    });
}

pub(crate) fn is_open() -> bool {
    state().with(|s| s.open)
}

pub(crate) fn open(root: PathBuf, paths: Vec<PathBuf>, format: ImageConvertFormat) {
    open_in(root, paths, format);
}

fn set_open(root: PathBuf, paths: Vec<PathBuf>, format: ImageConvertFormat) {
    let options = ImageConvertOptions {
        format,
        ..Default::default()
    };
    state().update(|s| {
        let generation = s.generation.wrapping_add(1);
        *s = ConvertState {
            open: true,
            root: Some(root),
            paths,
            format,
            options,
            generation,
            estimate_revision: s.estimate_revision.wrapping_add(1),
            preview_revision: s.preview_revision.wrapping_add(1),
            ..Default::default()
        };
    });
}

fn open_in(root: PathBuf, paths: Vec<PathBuf>, format: ImageConvertFormat) {
    set_open(root, paths, format);
    request_estimate(None);
}

fn change(update: impl FnOnce(&mut ConvertState)) {
    state().update(|s| {
        if !s.busy {
            s.done = None;
            update(s);
        }
    });
}

fn set_mode(mode: WebPEncodingMode) {
    if state().with_untracked(|s| s.busy || s.options.mode == mode) {
        return;
    }
    change(|s| s.options.mode = mode);
    request_estimate(None);
    request_preview(None);
}

fn set_skip(value: bool) {
    if state().with_untracked(|s| s.busy || s.options.skip_non_beneficial == value) {
        return;
    }
    change(|s| s.options.skip_non_beneficial = value);
    request_estimate(None);
    request_preview(None);
}

fn set_quality(value: u8, debounce: bool) {
    let value = value.clamp(1, 100);
    if state().with_untracked(|s| s.busy || s.options.quality == value) {
        return;
    }
    change(|s| s.options.quality = value);
    let delay = debounce.then_some(Duration::from_millis(120));
    request_estimate(delay);
    request_preview(delay);
}

fn select_file(path: PathBuf) {
    if state().with_untracked(|s| s.selected.as_ref() == Some(&path)) {
        return;
    }
    change(|s| {
        s.selected = Some(path);
        s.original = None;
        s.preview = None;
        s.loading_preview = true;
    });
    request_preview(None);
}

fn current_estimate(revision: u64) -> bool {
    state().with_untracked(|s| s.open && s.estimate_revision == revision)
}

fn request_estimate(delay: Option<Duration>) {
    let snapshot =
        state().with_untracked(|s| (s.open, s.root.clone(), s.paths.clone(), s.options.clone()));
    let (open, Some(root), paths, options) = snapshot else {
        return;
    };
    if !open || paths.is_empty() {
        state().update(|s| {
            s.estimating = false;
            s.estimate = Some(Err(nsh_core::t!("media.convert_no_files")));
        });
        return;
    }
    state().update(|s| {
        s.estimate_revision = s.estimate_revision.wrapping_add(1);
        s.estimating = true;
        s.done = None;
    });
    let revision = state().with_untracked(|s| s.estimate_revision);
    let generation = state().with_untracked(|s| s.generation);
    let run = move || {
        if !current_estimate(revision) {
            return;
        }
        let project = app_services().project;
        let request = open_deveco_core::ImageConvertRequest {
            paths: paths.clone(),
            options: options.clone(),
        };
        let root = root.clone();
        crate::plugins::background_task(
            move |_| {
                project
                    .estimate_image_conversion(&root, &request)
                    .map_err(|error| error.to_string())
            },
            move |result| {
                if !state().with_untracked(|s| {
                    s.open && s.generation == generation && s.estimate_revision == revision
                }) {
                    return;
                }
                let next = match &result {
                    Ok(report) => report.items.first().map(|item| item.source.clone()),
                    Err(_) => None,
                };
                let mut select = None;
                state().update(|s| {
                    s.estimating = false;
                    s.estimate = Some(result);
                    if s.selected.is_none()
                        && let Some(path) = next
                    {
                        s.selected = Some(path.clone());
                        s.original = None;
                        s.preview = None;
                        s.loading_preview = true;
                        select = Some(path);
                    }
                });
                if select.is_some() {
                    request_preview(None);
                }
            },
        );
    };
    if let Some(delay) = delay {
        crate::plugins::app_owner().run(|| {
            let _timer = set_timeout(delay, run);
        });
    } else {
        run();
    }
}

type PreviewPair = (
    Result<MediaPreview, String>,
    Result<ImageConvertPreview, String>,
);

fn request_preview(delay: Option<Duration>) {
    let snapshot = state().with_untracked(|s| {
        (
            s.open,
            s.root.clone(),
            s.selected.clone(),
            s.options.clone(),
        )
    });
    let (open, Some(root), Some(source), options) = snapshot else {
        return;
    };
    if !open {
        return;
    }
    state().update(|s| {
        s.preview_revision = s.preview_revision.wrapping_add(1);
        s.loading_preview = true;
    });
    let revision = state().with_untracked(|s| s.preview_revision);
    let generation = state().with_untracked(|s| s.generation);
    let run = move || {
        if !state().with_untracked(|s| {
            s.open && s.generation == generation && s.preview_revision == revision
        }) {
            return;
        }
        let project = app_services().project;
        let root = root.clone();
        let source = source.clone();
        let options = options.clone();
        crate::plugins::background_task(
            move |_| {
                let original = project
                    .read_media_preview(&root, &source)
                    .map_err(|error| error.to_string());
                let converted = project
                    .preview_image_conversion(&root, &source, &options)
                    .map_err(|error| error.to_string());
                Ok((original, converted))
            },
            move |result: Result<PreviewPair, String>| {
                if !state().with_untracked(|s| {
                    s.open && s.generation == generation && s.preview_revision == revision
                }) {
                    return;
                }
                let (original, converted) = match result {
                    Ok(pair) => pair,
                    Err(error) => (Err(error.clone()), Err(error)),
                };
                state().update(|s| {
                    s.loading_preview = false;
                    s.original = Some(original);
                    s.preview = Some(converted);
                });
            },
        );
    };
    if let Some(delay) = delay {
        crate::plugins::app_owner().run(|| {
            let _timer = set_timeout(delay, run);
        });
    } else {
        run();
    }
}

fn submit() {
    let snapshot = state().with_untracked(|s| {
        (
            s.open,
            s.root.clone(),
            s.paths.clone(),
            s.options.clone(),
            s.generation,
            s.busy,
            s.estimating,
            s.done.is_some(),
        )
    });
    let (open, Some(root), paths, options, generation, busy, estimating, done) = snapshot else {
        return;
    };
    if !open || busy || estimating || done || paths.is_empty() {
        return;
    }
    state().update(|s| {
        s.busy = true;
        s.done = None;
    });
    let project = app_services().project;
    let request = open_deveco_core::ImageConvertRequest { paths, options };
    crate::plugins::background_task(
        move |_| {
            project
                .convert_images(&root, &request)
                .map_err(|error| error.to_string())
        },
        move |result| {
            if !state().with_untracked(|s| s.open && s.generation == generation) {
                return;
            }
            if let Ok(report) = &result
                && !report.converted_files.is_empty()
            {
                store::refresh_workspace_tree();
            }
            state().update(|s| {
                s.busy = false;
                s.done = Some(result);
            });
        },
    );
}

pub(crate) fn window() -> impl IntoElement {
    shell(
        "open-deveco-image-convert",
        move || match state().with(|s| s.format) {
            ImageConvertFormat::WebP => nsh_core::t!("media.convert_webp_title"),
            ImageConvertFormat::Png => nsh_core::t!("media.convert_png_title"),
        },
        Lucide::Image,
        (860.0, 620.0),
        is_open,
        |open| {
            if !open {
                reset_workspace();
            }
        },
        content,
    )
}

fn field_label(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(|| theme().muted_foreground)
}

fn quality_control() -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(160.0))
        .flex_col()
        .gap_1()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(field_label("media.convert_quality"))
                .child(
                    text(move || {
                        SharedString::from(format!("{}%", state().with(|s| s.options.quality)))
                    })
                    .test_id("convert.quality-value")
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            slider()
                .test_id("convert.quality")
                .min(1.)
                .max(100.)
                .step(1.)
                .disabled(move || {
                    state().with(|s| s.busy || s.options.mode == WebPEncodingMode::Lossless)
                })
                .accessibility_label(tr("media.convert_quality"))
                .value(move || SliderValue::Single(f64::from(state().with(|s| s.options.quality))))
                .track_style(|s| s.h(px(20.)).w_full().justify_center())
                .indicator_style(|s| s.h(px(3.)).rounded_full().bg(|| theme().primary))
                .thumb_style(|s| s.size(px(12.)).rounded_full().bg(|| theme().primary))
                .on_change(|value: &SliderValue| {
                    if let SliderValue::Single(value) = value {
                        set_quality(value.round().clamp(1., 100.) as u8, true);
                    }
                })
                .on_change_end(|value: &SliderValue| {
                    if let SliderValue::Single(value) = value {
                        set_quality(value.round().clamp(1., 100.) as u8, false);
                    }
                }),
        )
}

fn settings() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_end()
                .gap_3()
                .child(when(
                    move || state().with(|s| s.format == ImageConvertFormat::WebP),
                    move || {
                        view()
                            .flex_col()
                            .gap_1()
                            .child(field_label("media.convert_mode"))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        scope_chip(
                                            tr("media.convert_lossy"),
                                            move || {
                                                state().with(|s| {
                                                    s.options.mode == WebPEncodingMode::Lossy
                                                })
                                            },
                                            move || set_mode(WebPEncodingMode::Lossy),
                                        )
                                        .test_id("convert.mode-lossy")
                                        .disabled(move || state().with(|s| s.busy)),
                                    )
                                    .child(
                                        scope_chip(
                                            tr("media.convert_lossless"),
                                            move || {
                                                state().with(|s| {
                                                    s.options.mode == WebPEncodingMode::Lossless
                                                })
                                            },
                                            move || set_mode(WebPEncodingMode::Lossless),
                                        )
                                        .test_id("convert.mode-lossless")
                                        .disabled(move || state().with(|s| s.busy)),
                                    ),
                            )
                    },
                ))
                .child(when(
                    move || state().with(|s| s.format == ImageConvertFormat::WebP),
                    quality_control,
                )),
        )
        .child(
            option_checkbox(
                "media.convert_skip",
                move || state().with(|s| s.options.skip_non_beneficial),
                set_skip,
            )
            .test_id("convert.skip")
            .disabled(move || state().with(|s| s.busy)),
        )
}

fn filename(path: &std::path::Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| path.display().to_string())
}

fn list_detail(original: u64, output: u64, skipped: bool) -> String {
    if skipped {
        return format!(
            "{} · {}",
            format_bytes(original),
            nsh_core::t!("media.convert_skipped")
        );
    }
    let saved = original as i64 - output as i64;
    if saved >= 0 {
        let percent = if original == 0 {
            0.0
        } else {
            saved as f32 * 100.0 / original as f32
        };
        format!(
            "{} → {} (-{:.0}%)",
            format_bytes(original),
            format_bytes(output),
            percent
        )
    } else {
        format!(
            "{} → {} (+{})",
            format_bytes(original),
            format_bytes(output),
            format_bytes((-saved) as u64)
        )
    }
}

fn is_selected(source: &std::path::Path) -> bool {
    state().with(|s| s.selected.as_deref() == Some(source))
}

fn file_row(index: usize, item: &open_deveco_core::ImageConvertItem) -> AnyElement {
    let source = item.source.clone();
    let source_selected = item.source.clone();
    let source_background = item.source.clone();
    let source_color = item.source.clone();
    let name = filename(&item.source);
    let detail = list_detail(item.original_bytes, item.effective_bytes(), item.skipped);
    button()
        .test_id(&format!("convert.file-{index}"))
        .on_press(move || select_file(source.clone()))
        .selected(move || is_selected(&source_selected))
        .w_full()
        .flex_col()
        .items_start()
        .gap_0p5()
        .px_2()
        .py_1p5()
        .rounded(px(4.))
        .cursor_pointer()
        .bg(move || {
            if is_selected(&source_background) {
                theme().sidebar_primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().accent.opacity(0.65)))
        .child(
            text(SharedString::from(name))
                .w_full()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.))
                .text_color(move || {
                    if is_selected(&source_color) {
                        theme().sidebar_primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
        .child(
            text(SharedString::from(detail))
                .w_full()
                .min_w(px(0.))
                .truncate()
                .text_size(px(10.5))
                .text_color(|| theme().muted_foreground),
        )
        .into_element()
}

fn estimate_summary() -> impl IntoElement {
    dynamic(move || {
        let (estimating, estimate) = state().with(|s| (s.estimating, s.estimate.clone()));
        if estimating && estimate.is_none() {
            return text(tr("media.convert_estimating"))
                .test_id("convert.estimating")
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
                .into_element();
        }
        match estimate {
            Some(Ok(report)) => {
                let summary = format!(
                    "{} {} · {} → {} · {} {} ({:.0}%)",
                    report.items.len(),
                    nsh_core::t!("media.convert_files"),
                    format_bytes(report.total_original_bytes),
                    format_bytes(report.total_output_bytes),
                    nsh_core::t!("media.convert_saved"),
                    format_bytes(report.saved_bytes()),
                    report.savings_percent(),
                );
                let failed = !report.failures.is_empty();
                let failures = report.failures.len();
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text(SharedString::from(summary))
                            .test_id("convert.summary")
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(|| theme().foreground),
                    )
                    .child(when(
                        move || failed,
                        move || {
                            text(SharedString::from(format!(
                                "{} {}",
                                failures,
                                nsh_core::t!("media.convert_failures")
                            )))
                            .test_id("convert.failure-count")
                            .text_size(px(11.5))
                            .text_color(|| theme().destructive)
                        },
                    ))
                    .into_element()
            }
            Some(Err(error)) => text(SharedString::from(error))
                .test_id("convert.error")
                .text_size(px(12.))
                .text_color(|| theme().destructive)
                .into_element(),
            None => view().into_element(),
        }
    })
}

fn file_list() -> impl IntoElement {
    view()
        .w(px(280.0))
        .flex_shrink_0()
        .h_full()
        .flex_col()
        .rounded(px(6.))
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().background)
        .overflow_hidden()
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .p_1()
                .child(dynamic(move || {
                    let estimate = state().with(|s| s.estimate.clone());
                    match estimate {
                        Some(Ok(report))
                            if report.items.is_empty() && report.failures.is_empty() =>
                        {
                            text(tr("media.convert_no_files"))
                                .test_id("convert.empty")
                                .p_2()
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground)
                                .into_element()
                        }
                        Some(Ok(report)) => {
                            let mut rows = view().w_full().flex_col().gap_0p5();
                            for (index, item) in report.items.iter().enumerate() {
                                rows = rows.child(file_row(index, item));
                            }
                            if !report.failures.is_empty() {
                                let failures = report
                                    .failures
                                    .iter()
                                    .map(|failure| {
                                        format!(
                                            "{}: {}",
                                            filename(&failure.source),
                                            failure.message
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" · ");
                                rows = rows.child(
                                    text(SharedString::from(failures))
                                        .test_id("convert.failures")
                                        .w_full()
                                        .p_2()
                                        .text_size(px(11.))
                                        .text_color(|| theme().destructive),
                                );
                            }
                            rows.into_element()
                        }
                        Some(Err(error)) => text(SharedString::from(error))
                            .p_2()
                            .text_size(px(12.))
                            .text_color(|| theme().destructive)
                            .into_element(),
                        None => view().into_element(),
                    }
                })),
        )
}

fn media_preview_image(preview: &MediaPreview, max: (f32, f32)) -> AnyElement {
    let width = preview.width.max(1) as f32;
    let height = preview.height.max(1) as f32;
    let scale = (max.0 / width).min(max.1 / height).max(0.01);
    let (w, h) = (width * scale, height * scale);
    match preview.kind {
        MediaKind::Svg => svg(ImageSrc::svg_markup(
            preview.svg.as_deref().unwrap_or_default(),
        ))
        .w(px(w))
        .h(px(h))
        .into_element(),
        MediaKind::Raster => {
            let rgba = preview.rgba.clone().unwrap_or_default();
            image(ImageSrc::rgba(preview.width, preview.height, rgba))
                .w(px(w))
                .h(px(h))
                .into_element()
        }
    }
}

fn converted_preview_image(preview: &ImageConvertPreview, max: (f32, f32)) -> AnyElement {
    let width = preview.width.max(1) as f32;
    let height = preview.height.max(1) as f32;
    let scale = (max.0 / width).min(max.1 / height).max(0.01);
    image(ImageSrc::rgba(
        preview.width,
        preview.height,
        preview.rgba.clone(),
    ))
    .w(px(width * scale))
    .h(px(height * scale))
    .into_element()
}

fn previews() -> impl IntoElement {
    let original = move || match state().with(|s| s.original.clone()) {
        Some(Ok(preview)) => Some(media_preview_image(&preview, (180., 150.))),
        Some(Err(error)) => Some(
            text(SharedString::from(error))
                .p_2()
                .text_size(px(11.5))
                .text_color(|| theme().destructive)
                .into_element(),
        ),
        None => None,
    };
    let converted = move || match state().with(|s| s.preview.clone()) {
        Some(Ok(preview)) => Some(converted_preview_image(&preview, (180., 150.))),
        Some(Err(error)) => Some(
            text(SharedString::from(error))
                .p_2()
                .text_size(px(11.5))
                .text_color(|| theme().destructive)
                .into_element(),
        ),
        None => None,
    };
    view()
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .flex_row()
        .gap_3()
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .flex_col()
                .gap_1()
                .child(field_label("media.convert_original"))
                .child(
                    view()
                        .test_id("convert.original")
                        .flex_1()
                        .w_full()
                        .min_h(px(0.))
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(|| theme().border)
                        .bg(|| theme().muted)
                        .child(dynamic(move || {
                            original().unwrap_or_else(|| when_loading("media.convert_loading"))
                        })),
                ),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .flex_col()
                .gap_1()
                .child(field_label("media.convert_preview"))
                .child(
                    view()
                        .test_id("convert.preview")
                        .flex_1()
                        .w_full()
                        .min_h(px(0.))
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(|| theme().border)
                        .bg(|| theme().muted)
                        .child(dynamic(move || {
                            converted().unwrap_or_else(|| when_loading("media.convert_loading"))
                        })),
                ),
        )
}

fn when_loading(key: &'static str) -> AnyElement {
    if state().with(|s| s.loading_preview) {
        spinner_icon(15.0, || color(theme().ring)).into_element()
    } else {
        text(tr(key))
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground)
            .into_element()
    }
}

fn result_banner() -> impl IntoElement {
    dynamic(move || {
        let Some(result) = state().with(|s| s.done.clone()) else {
            return view().into_element();
        };
        match result {
            Ok(report) => {
                let mut banner = view().w_full().px_4().py_1().flex_col().gap_1();
                banner = banner.child(
                    text(SharedString::from(format!(
                        "{} {} {}",
                        nsh_core::t!("media.convert_done"),
                        report.converted_files.len(),
                        nsh_core::t!("media.convert_files")
                    )))
                    .test_id("convert.result")
                    .text_size(px(12.))
                    .text_color(crate::theme::success),
                );
                if !report.failures.is_empty() {
                    let failures = report
                        .failures
                        .iter()
                        .map(|failure| {
                            format!("{}: {}", filename(&failure.source), failure.message)
                        })
                        .collect::<Vec<_>>()
                        .join(" · ");
                    banner = banner.child(
                        text(SharedString::from(failures))
                            .test_id("convert.conversion-failures")
                            .text_size(px(11.5))
                            .text_color(|| theme().destructive),
                    );
                }
                banner.into_element()
            }
            Err(error) => text(SharedString::from(error))
                .test_id("convert.result")
                .w_full()
                .px_4()
                .py_1()
                .text_size(px(12.))
                .text_color(|| theme().destructive)
                .into_element(),
        }
    })
}

fn content() -> AnyElement {
    crate::modals::dismiss_on_escape(|| {
        if !state().with_untracked(|s| s.busy) {
            reset_workspace();
        }
    });
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(|| theme().background)
        .text_color(|| theme().foreground)
        .child(
            scroll().flex_1().w_full().min_h(px(0.0)).child(
                view()
                    .w_full()
                    .p_4()
                    .flex_col()
                    .gap_3()
                    .child(
                        text(tr("media.convert_hint"))
                            .text_size(px(12.0))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(settings())
                    .child(estimate_summary())
                    .child(view().w_full().h(px(300.0)).child(previews_placeholder())),
            ),
        )
        .child(result_banner())
        .child(
            view()
                .w_full()
                .px_4()
                .py_3()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_2()
                .border_t_1()
                .border_color(|| theme().border)
                .child(when(
                    || state().with(|s| s.busy || s.estimating),
                    || spinner_icon(15.0, || color(theme().ring)),
                ))
                .child(
                    secondary_button(
                        move || {
                            if state().with(|s| s.done.is_some()) {
                                SharedString::from(nsh_core::t!("modals.close"))
                            } else {
                                SharedString::from(nsh_core::t!("modals.cancel"))
                            }
                        },
                        reset_workspace,
                    )
                    .test_id("convert.cancel")
                    .disabled(|| state().with(|s| s.busy)),
                )
                .child(
                    primary_button(tr("media.convert_confirm"), submit)
                        .test_id("convert.confirm")
                        .disabled(|| {
                            state().with(|s| {
                                s.busy
                                    || s.estimating
                                    || s.done.is_some()
                                    || !matches!(
                                        &s.estimate,
                                        Some(Ok(report)) if !report.items.is_empty()
                                    )
                            })
                        }),
                ),
        )
        .into_element()
}

fn previews_placeholder() -> AnyElement {
    view()
        .w_full()
        .h_full()
        .flex_row()
        .gap_3()
        .child(
            view()
                .w(px(280.0))
                .flex_shrink_0()
                .h_full()
                .child(file_list()),
        )
        .child(view().flex_1().min_w(px(0.)).h_full().child(previews()))
        .into_element()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use nsh_engine::{EngineConfig, Points, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, Diagnostic, ImageConvertItem, ImageConvertOptions,
        ImageConvertPreview, ImageConvertReport, ImageConvertRequest, LanguageId,
        LayeredIconRequest, LayeredIconResult, LogRecordLevel, LogService, LspService,
        MediaPreview, OutlineSymbol, ProjectInfo, ProjectService, ProjectTreeItem,
        RecentProjectRecord, ResourceEntry, ToolchainSettings,
    };

    use super::*;
    use crate::i18n::LanguageOption;
    use crate::services::set_app_services;

    static CONVERT_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[derive(Clone, Default)]
    struct Requests {
        estimates: Vec<ImageConvertRequest>,
        conversions: Vec<ImageConvertRequest>,
        previews: Vec<(PathBuf, ImageConvertOptions)>,
    }

    struct MockConvert {
        requests: Arc<Mutex<Requests>>,
    }

    impl MockConvert {
        fn report(&self, request: &ImageConvertRequest) -> ImageConvertReport {
            let mut report = ImageConvertReport::default();
            let sources: Vec<PathBuf> = request
                .paths
                .iter()
                .flat_map(|path| {
                    if filename(path) == "media" {
                        vec![
                            path.join("a.png"),
                            path.join("b.jpg"),
                            path.join("broken.png"),
                        ]
                    } else {
                        vec![path.clone()]
                    }
                })
                .collect();
            for source in sources {
                let name = filename(&source);
                if name == "broken.png" {
                    report.failures.push(open_deveco_core::ImageConvertFailure {
                        source,
                        message: "unsupported image".into(),
                    });
                    continue;
                }
                let original = 2048u64;
                let converted = match request.options.format {
                    ImageConvertFormat::WebP => match request.options.mode {
                        WebPEncodingMode::Lossy => u64::from(request.options.quality) * 10,
                        WebPEncodingMode::Lossless => 1400,
                    },
                    ImageConvertFormat::Png => 4096,
                };
                let skipped = request.options.skip_non_beneficial && converted >= original;
                let item = ImageConvertItem {
                    output: source.with_extension(request.options.format.extension()),
                    source,
                    original_bytes: original,
                    converted_bytes: converted,
                    skipped,
                };
                report.total_original_bytes += item.original_bytes;
                report.total_output_bytes += item.effective_bytes();
                report.items.push(item);
            }
            report
        }

        fn preview_item(
            &self,
            source: &Path,
            options: &ImageConvertOptions,
        ) -> ImageConvertPreview {
            let request = ImageConvertRequest {
                paths: vec![source.to_path_buf()],
                options: options.clone(),
            };
            let report = self.report(&request);
            let item = report.items.into_iter().next().unwrap_or(ImageConvertItem {
                source: source.to_path_buf(),
                output: source.with_extension(options.format.extension()),
                original_bytes: 2048,
                converted_bytes: 1024,
                skipped: false,
            });
            ImageConvertPreview {
                item,
                width: 2,
                height: 2,
                rgba: vec![
                    0, 125, 255, 255, 255, 255, 255, 255, 0, 125, 255, 255, 255, 255, 255, 255,
                ],
            }
        }
    }

    impl LspService for MockConvert {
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

    impl ProjectService for MockConvert {
        fn name(&self) -> &'static str {
            "mock-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                name: "ConvertTest".into(),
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
        fn read_media_preview(&self, _: &Path, _file: &Path) -> CoreResult<MediaPreview> {
            Ok(MediaPreview {
                kind: MediaKind::Raster,
                width: 2,
                height: 2,
                byte_len: 2048,
                rgba: Some(vec![255; 2 * 2 * 4]),
                svg: None,
            })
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
        fn estimate_image_conversion(
            &self,
            _: &Path,
            request: &ImageConvertRequest,
        ) -> CoreResult<ImageConvertReport> {
            self.requests
                .lock()
                .unwrap()
                .estimates
                .push(request.clone());
            Ok(self.report(request))
        }
        fn convert_images(
            &self,
            _: &Path,
            request: &ImageConvertRequest,
        ) -> CoreResult<ImageConvertReport> {
            self.requests
                .lock()
                .unwrap()
                .conversions
                .push(request.clone());
            let mut report = self.report(request);
            for item in &report.items {
                if !item.skipped {
                    report.converted_files.push(item.output.clone());
                }
            }
            Ok(report)
        }
        fn preview_image_conversion(
            &self,
            _: &Path,
            source: &Path,
            options: &ImageConvertOptions,
        ) -> CoreResult<ImageConvertPreview> {
            self.requests
                .lock()
                .unwrap()
                .previews
                .push((source.to_path_buf(), options.clone()));
            Ok(self.preview_item(source, options))
        }
    }

    impl LogService for MockConvert {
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

    fn install(requests: Arc<Mutex<Requests>>) -> Restore {
        let prev = app_services();
        let restore = Restore(prev.clone());
        let mock = Arc::new(MockConvert { requests });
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
        view()
            .w(px(900.0))
            .h(px(660.0))
            .flex_col()
            .child(
                nsh_base::button()
                    .test_id("convert.open")
                    .on_press(|| {
                        open_in(
                            PathBuf::from("/proj"),
                            vec![PathBuf::from("/proj/res/base/media")],
                            ImageConvertFormat::WebP,
                        )
                    })
                    .child("Open"),
            )
            .child(
                nsh_base::button()
                    .test_id("convert.open-png")
                    .on_press(|| {
                        open_in(
                            PathBuf::from("/proj"),
                            vec![PathBuf::from("/proj/res/base/media")],
                            ImageConvertFormat::Png,
                        )
                    })
                    .child("Open PNG"),
            )
            .child(window())
            .child(text(|| {
                state().with(|s| {
                    format!(
                        "Probe preview={} quality={} mode={} skipped={} done={}",
                        s.preview.as_ref().is_some_and(|r| {
                            r.as_ref().is_ok_and(|p| p.width == 2 && p.height == 2)
                        }),
                        s.options.quality,
                        match s.options.mode {
                            WebPEncodingMode::Lossy => "lossy",
                            WebPEncodingMode::Lossless => "lossless",
                        },
                        s.estimate.as_ref().is_some_and(|r| {
                            r.as_ref()
                                .is_ok_and(|r| r.items.iter().all(|item| item.skipped))
                        }),
                        s.done.as_ref().is_some_and(|r| {
                            r.as_ref().is_ok_and(|r| r.converted_files.len() == 2)
                        }),
                    )
                })
            }))
    }

    #[test]
    fn dialog_estimates_converts_and_cancels_safely() -> Result<(), String> {
        let _lock = CONVERT_TEST_LOCK.lock().unwrap();
        let requests = Arc::new(Mutex::new(Requests::default()));
        let _restore = install(requests.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(900.0), Points(660.0));
        let mut app = Headless::start(config).expect("headless convert dialog should start");
        app.wait_for("id:convert.open")?;
        app.press("id:convert.open")?;
        app.wait_for("Convert to WebP")?;
        app.wait_for("id:convert.summary")?;
        app.wait_for("2 files · 4.0 KB → 1.6 KB · Saved 2.4 KB (61%)")?;
        assert!(!requests.lock().unwrap().estimates.is_empty());
        app.wait_for("id:convert.original")?;
        app.wait_for("id:convert.preview")?;
        app.wait_for("text:/Probe preview=true quality=80 mode=lossy skipped=false done=false/")?;
        // Lossless updates the estimate and disables the quality slider.
        app.press("id:convert.mode-lossless")?;
        app.wait_for("2 files · 4.0 KB → 2.7 KB · Saved 1.3 KB (32%)")?;
        assert!(!app.screen().enabled("id:convert.quality")?);
        app.wait_for("text:/mode=lossless/")?;
        app.press("id:convert.mode-lossy")?;
        app.wait_for("2 files · 4.0 KB → 1.6 KB · Saved 2.4 KB (61%)")?;
        // Convert writes through the backend once and shows the summary.
        app.press("id:convert.confirm")?;
        app.wait_for("id:convert.result")?;
        app.wait_for("Converted 2 files")?;
        app.wait_for("text:/done=true/")?;
        {
            let requests = requests.lock().unwrap();
            assert_eq!(requests.conversions.len(), 1);
            assert_eq!(
                requests.conversions[0].paths,
                vec![PathBuf::from("/proj/res/base/media")]
            );
            assert_eq!(
                requests.conversions[0].options.format,
                ImageConvertFormat::WebP
            );
            assert!(
                requests
                    .previews
                    .iter()
                    .any(|(source, _)| source.ends_with("a.png"))
            );
        }
        // A broken source is reported without hiding the successful conversion.
        app.press("id:convert.cancel")?;
        app.wait_for_gone("Convert to WebP", std::time::Duration::from_secs(1))?;
        app.press("id:convert.open")?;
        app.wait_for("id:convert.failure-count")?;
        app.wait_for("1 failures")?;
        app.press("id:convert.confirm")?;
        app.wait_for("id:convert.conversion-failures")?;
        app.wait_for("broken.png: unsupported image")?;
        app.press("id:convert.cancel")?;
        app.wait_for_gone("Convert to WebP", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn skipped_conversions_are_reported_without_writes() -> Result<(), String> {
        let _lock = CONVERT_TEST_LOCK.lock().unwrap();
        let requests = Arc::new(Mutex::new(Requests::default()));
        let _restore = install(requests.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(900.0), Points(660.0));
        let mut app = Headless::start(config).expect("headless convert dialog should start");
        app.wait_for("id:convert.open")?;
        // PNG output is larger than the mock originals, so skip keeps both files.
        app.wait_for("id:convert.open-png")?;
        app.press("id:convert.open-png")?;
        app.wait_for("Convert to PNG")?;
        app.wait_for("id:convert.summary")?;
        app.wait_for("id:convert.file-0")?;
        app.wait_for("text:/skipped=true/")?;
        app.press("id:convert.skip")?;
        app.wait_for("2 files · 4.0 KB → 8.0 KB · Saved 0 B (0%)")?;
        app.press("id:convert.confirm")?;
        app.wait_for("id:convert.result")?;
        app.wait_for("text:/done=true/")?;
        let conversions = requests.lock().unwrap().conversions.len();
        assert_eq!(conversions, 1);
        Ok(())
    }
}
