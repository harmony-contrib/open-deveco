//! Editor media preview: raster images and SVG documents rendered inside the
//! main editor area with a checkerboard backdrop, zoom controls and metadata.

use std::path::{Path, PathBuf};

use nsh_base::theme;
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use open_deveco_core::{MediaKind, MediaPreview};

use crate::controls::{icon_button, lucide_icon};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

/// Media preview zoom modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MediaZoom {
    #[default]
    Fit,
    Actual,
    Double,
}

impl MediaZoom {
    fn scale(self, fit: f32) -> f32 {
        match self {
            Self::Fit => fit,
            Self::Actual => 1.0,
            Self::Double => 2.0,
        }
    }
}

#[derive(Clone)]
struct LoadedMedia {
    path: PathBuf,
    preview: Result<std::sync::Arc<MediaPreview>, String>,
}

#[derive(Clone, Default)]
struct MediaState<const SPLIT: bool> {
    loaded: Option<LoadedMedia>,
    pending: Option<PathBuf>,
    zoom: MediaZoom,
    generation: u64,
}

fn state<const SPLIT: bool>() -> Signal<MediaState<SPLIT>> {
    crate::projects::local::<MediaState<SPLIT>>()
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
}

fn request_current<const SPLIT: bool>(path: &Path, generation: u64) -> bool {
    state::<SPLIT>()
        .with_untracked(|s| s.generation == generation && s.pending.as_deref() == Some(path))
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
    let file = Path::new("logo.png");
    visit(&mut |id| {
        set_zoom::<false>(mode(id));
        set_zoom::<true>(mode(1 - id));
        state::<false>().update(|s| s.pending = Some(file.into()));
    });
    visit(&mut |id| {
        assert_eq!(zoom::<false>(), mode(id));
        assert_eq!(zoom::<true>(), mode(1 - id));
        let generation = state::<false>().with_untracked(|s| s.generation);
        assert!(request_current::<false>(file, generation));
        reset_workspace();
        state::<false>().update(|s| s.pending = Some(file.into()));
        assert!(!request_current::<false>(file, generation));
        assert_eq!(zoom::<false>(), MediaZoom::Fit);
        assert_eq!(zoom::<true>(), MediaZoom::Fit);
        reset_workspace();
    });
}

pub(crate) fn zoom<const SPLIT: bool>() -> MediaZoom {
    state::<SPLIT>().with(|s| s.zoom)
}

pub(crate) fn set_zoom<const SPLIT: bool>(next: MediaZoom) {
    state::<SPLIT>().update(|s| s.zoom = next);
}

pub(super) fn media_root(folders: Vec<PathBuf>, path: &Path) -> Option<PathBuf> {
    folders
        .into_iter()
        .filter(|folder| path.starts_with(folder))
        .max_by_key(|folder| folder.components().count())
}

fn ensure_loaded<const SPLIT: bool>(path: &Path) {
    let requested = path.to_path_buf();
    let should_load = state::<SPLIT>().with_untracked(|s| {
        !s.loaded
            .as_ref()
            .is_some_and(|loaded| loaded.path == requested)
            && s.pending.as_ref() != Some(&requested)
    });
    if !should_load {
        return;
    }
    state::<SPLIT>().update(|s| {
        s.generation += 1;
        // A rapid switch back to the previous image must supersede this request too.
        s.loaded = None;
        s.pending = Some(requested.clone());
    });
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
            state::<SPLIT>().update(|s| {
                s.pending = None;
                s.loaded = Some(LoadedMedia {
                    path: requested,
                    preview: result.map(std::sync::Arc::new),
                });
            });
        },
    );
}

fn current_preview<const SPLIT: bool>() -> Option<LoadedMedia> {
    state::<SPLIT>().with(|s| s.loaded.clone())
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

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / 1024.0 / 1024.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn toolbar<const SPLIT: bool>(loaded: &LoadedMedia, fit: Signal<f32>) -> impl IntoElement {
    let available = loaded.preview.is_ok();
    let kind_label = if MediaKind::from_path(&loaded.path) == Some(MediaKind::Svg) {
        "media.kind_svg"
    } else {
        "media.kind_image"
    };
    let info = loaded
        .preview
        .as_ref()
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
    view()
        .test_id("media.zoom-toolbar")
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
                    icon_button(
                        Lucide::Maximize,
                        tr("media.fit"),
                        || zoom::<SPLIT>() == MediaZoom::Fit,
                        || set_zoom::<SPLIT>(MediaZoom::Fit),
                    )
                    .disabled(!available)
                    .test_id(if SPLIT {
                        "media.split.fit"
                    } else {
                        "media.fit"
                    }),
                )
                .child(
                    icon_button(
                        Lucide::Scan,
                        tr("media.actual"),
                        || zoom::<SPLIT>() == MediaZoom::Actual,
                        || set_zoom::<SPLIT>(MediaZoom::Actual),
                    )
                    .disabled(!available)
                    .test_id(if SPLIT {
                        "media.split.actual"
                    } else {
                        "media.actual"
                    }),
                )
                .child(
                    icon_button(
                        Lucide::ZoomIn,
                        tr("media.double"),
                        || zoom::<SPLIT>() == MediaZoom::Double,
                        || set_zoom::<SPLIT>(MediaZoom::Double),
                    )
                    .disabled(!available)
                    .test_id(if SPLIT {
                        "media.split.double"
                    } else {
                        "media.double"
                    }),
                )
                .child(when(
                    move || room.get() >= 200.,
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
                                .text_size(px(11.0))
                                .text_color(|| theme().muted_foreground),
                            )
                    },
                )),
        )
}

/// Render the media preview for a raster or SVG path.
pub fn media_preview_view(path: &Path) -> impl IntoElement {
    preview::<false>(path)
}

pub(super) fn preview<const SPLIT: bool>(path: &Path) -> impl IntoElement {
    let requested = path.to_path_buf();
    let load_path = path.to_path_buf();
    // Trigger the async load from an effect so rendering stays a pure read.
    effect(move || ensure_loaded::<SPLIT>(&load_path));
    let fit = signal(1.0f32);
    let viewport = signal((0f32, 0f32));
    dynamic(move || {
        let Some(loaded) = current_preview::<SPLIT>().filter(|loaded| loaded.path == requested)
        else {
            return view()
                .w_full()
                .h_full()
                .items_center()
                .justify_center()
                .child(text(tr("media.loading")).text_color(|| theme().muted_foreground))
                .into_element();
        };
        let preview = match &loaded.preview {
            Ok(p) => p.clone(),
            Err(err) => {
                return view()
                    .w_full()
                    .h_full()
                    .flex_col()
                    .child(toolbar::<SPLIT>(&loaded, fit))
                    .child(
                        view()
                            .flex_1()
                            .w_full()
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
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            )
                            .child(
                                text(SharedString::from(err.clone()))
                                    .text_size(px(12.0))
                                    .text_color(|| theme().destructive),
                            ),
                    )
                    .into_element();
            }
        };
        let base_w = preview.width.max(1) as f32;
        let base_h = preview.height.max(1) as f32;
        let scale = zoom::<SPLIT>().scale(fit.get());
        let width = base_w * scale;
        let height = base_h * scale;
        let image_view = match preview.kind {
            MediaKind::Svg => svg(ImageSrc::svg_markup(
                preview.svg.as_deref().unwrap_or_default(),
            ))
            .w(px(width))
            .h(px(height))
            .into_element(),
            MediaKind::Raster => {
                let rgba = preview.rgba.clone().unwrap_or_default();
                image(ImageSrc::rgba(preview.width, preview.height, rgba))
                    .w(px(width))
                    .h(px(height))
                    .into_element()
            }
        };
        view()
            .w_full()
            .h_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex_col()
            .child(toolbar::<SPLIT>(&loaded, fit))
            .child(
                scroll()
                    .flex_1()
                    .w_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .on_layout(move |bounds: &Bounds<Points>| {
                        viewport.set((bounds.size.width.0, bounds.size.height.0));
                        let avail_w = (bounds.size.width.0 - 48.0).max(40.0);
                        let avail_h = (bounds.size.height.0 - 48.0).max(40.0);
                        let fit_scale = (avail_w / base_w).min(avail_h / base_h).min(4.0);
                        if (fit.get_untracked() - fit_scale).abs() > 0.001 {
                            fit.set(fit_scale);
                        }
                    })
                    .child(
                        scroll()
                            .horizontal()
                            .w_full()
                            .h(move || px(viewport.get().1.max(height + 24.)))
                            .flex_shrink(0.)
                            .child(
                                view()
                                    .w(move || px(viewport.get().0.max(width + 24.)))
                                    .h_full()
                                    .flex_shrink(0.)
                                    .p_3()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        view()
                                            .relative()
                                            .w(px(width))
                                            .h(px(height))
                                            .rounded(px(4.0))
                                            .overflow_hidden()
                                            .child(checkerboard(width, height))
                                            .child(
                                                view()
                                                    .absolute()
                                                    .left_0()
                                                    .top_0()
                                                    .child(image_view),
                                            ),
                                    ),
                            ),
                    ),
            )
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
}
