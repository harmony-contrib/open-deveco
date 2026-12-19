//! Editor media preview: raster images and SVG documents rendered inside the
//! main editor area with a checkerboard backdrop, zoom controls and metadata.

use std::path::{Path, PathBuf};

use nsh_base::theme;
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use open_deveco_core::{MediaKind, MediaPreview};

use crate::controls::secondary_icon_button;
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
    preview: Result<MediaPreview, String>,
}

#[derive(Clone, Default)]
struct MediaState {
    loaded: Option<LoadedMedia>,
    pending: Option<PathBuf>,
    zoom: MediaZoom,
}

fn state() -> Signal<MediaState> {
    global::<MediaState>()
}

pub(crate) fn zoom() -> MediaZoom {
    state().with(|s| s.zoom)
}

pub(crate) fn set_zoom(next: MediaZoom) {
    state().update(|s| s.zoom = next);
}

fn ensure_loaded(path: &Path) {
    let requested = path.to_path_buf();
    let should_load = state().with_untracked(|s| {
        !s.loaded
            .as_ref()
            .is_some_and(|loaded| loaded.path == requested)
            && s.pending.as_ref() != Some(&requested)
    });
    if !should_load {
        return;
    }
    state().update(|s| s.pending = Some(requested.clone()));
    let root = store::current_project_root();
    let project = app_services().project;
    let target = requested.clone();
    crate::plugins::background_task(
        move |_| {
            project
                .read_media_preview(&root, &target)
                .map_err(|e| e.to_string())
        },
        move |result| {
            let current = state().with_untracked(|s| s.pending.as_ref() == Some(&requested));
            if !current {
                return;
            }
            state().update(|s| {
                s.pending = None;
                s.loaded = Some(LoadedMedia {
                    path: requested,
                    preview: result,
                });
            });
        },
    );
}

fn current_preview() -> Option<LoadedMedia> {
    state().with(|s| s.loaded.clone())
}

fn checkerboard(width: f32, height: f32) -> impl IntoElement {
    let cols = ((width / 12.0).ceil() as usize).clamp(1, 32);
    let rows = ((height / 12.0).ceil() as usize).clamp(1, 32);
    let cell_w = (width / cols as f32).max(1.0);
    let cell_h = (height / rows as f32).max(1.0);
    let mut grid = view()
        .absolute()
        .left_0()
        .top_0()
        .w(px(width))
        .h(px(height))
        .flex_col()
        .overflow_hidden();
    for row in 0..rows {
        let mut line = view().w_full().h(px(cell_h)).flex_row();
        for col in 0..cols {
            let dark = (row + col) % 2 == 0;
            line = line.child(view().w(px(cell_w)).h(px(cell_h)).bg(move || {
                if dark {
                    hsla(0.0, 0.0, 0.86, 1.0)
                } else {
                    hsla(0.0, 0.0, 0.97, 1.0)
                }
            }));
        }
        grid = grid.child(line);
    }
    grid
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

fn toolbar(loaded: &LoadedMedia, fit: Signal<f32>) -> impl IntoElement {
    let (kind_label, info) = match &loaded.preview {
        Ok(p) => {
            let kind = if p.kind == MediaKind::Svg {
                "media.kind_svg"
            } else {
                "media.kind_image"
            };
            (
                kind,
                format!("{} × {} · {}", p.width, p.height, format_bytes(p.byte_len)),
            )
        }
        Err(_) => ("media.kind_image", String::new()),
    };
    view()
        .w_full()
        .min_w(px(0.0))
        .h(px(34.0))
        .px_2p5()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .border_b_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(tr(kind_label))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(SharedString::from(info))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    secondary_icon_button(Lucide::Maximize, tr("media.fit"), move || {
                        set_zoom(MediaZoom::Fit)
                    })
                    .test_id("media.fit"),
                )
                .child(
                    secondary_icon_button(Lucide::Scan, tr("media.actual"), move || {
                        set_zoom(MediaZoom::Actual)
                    })
                    .test_id("media.actual"),
                )
                .child(
                    secondary_icon_button(Lucide::ZoomIn, tr("media.double"), move || {
                        set_zoom(MediaZoom::Double)
                    })
                    .test_id("media.double"),
                )
                .child(
                    view()
                        .h(px(20.0))
                        .px_1p5()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.0))
                        .bg(|| theme().muted)
                        .child(
                            text(move || SharedString::from(format!("{:.0}%", fit.get() * 100.0)))
                                .text_size(px(11.0))
                                .text_color(|| theme().muted_foreground),
                        ),
                ),
        )
}

/// Render the media preview for a raster or SVG path.
pub fn media_preview_view(path: &Path) -> impl IntoElement {
    let requested = path.to_path_buf();
    let load_path = path.to_path_buf();
    // Trigger the async load from an effect so rendering stays a pure read.
    effect(move || ensure_loaded(&load_path));
    let fit = signal(1.0f32);
    dynamic(move || {
        let Some(loaded) = current_preview().filter(|loaded| loaded.path == requested) else {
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
                    .child(toolbar(&loaded, fit))
                    .child(
                        view()
                            .flex_1()
                            .w_full()
                            .items_center()
                            .justify_center()
                            .p_6()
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
        let scale = zoom().scale(fit.get());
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
            .child(toolbar(&loaded, fit))
            .child(
                scroll()
                    .flex_1()
                    .w_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .on_layout(move |bounds: &Bounds<Points>| {
                        let avail_w = (bounds.size.width.0 - 48.0).max(40.0);
                        let avail_h = (bounds.size.height.0 - 48.0).max(40.0);
                        let fit_scale = (avail_w / base_w).min(avail_h / base_h).clamp(0.05, 4.0);
                        if (fit.get_untracked() - fit_scale).abs() > 0.001 {
                            fit.set(fit_scale);
                        }
                    })
                    .child(
                        view()
                            .w_full()
                            .min_h(px(320.0))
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
                                    .child(view().absolute().left_0().top_0().child(image_view)),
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
            maintenance: Arc::new(open_deveco_core::NoMaintenance),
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
            maintenance: Arc::new(open_deveco_core::NoMaintenance),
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
        app.wait_for("invalid input: unsupported image")?;
        Ok(())
    }
}
