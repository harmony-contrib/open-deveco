//! Layered icon (Image Asset) wizard: foreground + background -> `layered_image.json`.

use std::path::PathBuf;

use nsh_base::theme;
use nsh_core::file_dialog::{FileFilter, OpenDialog};
use nsh_core::prelude::*;
use open_deveco_core::LayeredIconRequest;

use crate::controls::{icon_button, primary_button, secondary_button, text_field};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

use super::shell;

#[derive(Clone, Default)]
struct IconState {
    open: bool,
    root: Option<PathBuf>,
    media_dir: Option<PathBuf>,
    name: String,
    foreground: Option<PathBuf>,
    background: Option<PathBuf>,
    color: String,
    busy: bool,
    message: String,
    done: Option<PathBuf>,
    generation: u64,
}

fn state() -> Signal<IconState> {
    crate::projects::local::<IconState>()
}

pub(super) fn reset_workspace() {
    state().update(|s| {
        *s = IconState {
            generation: s.generation + 1,
            ..Default::default()
        }
    });
}

fn picker_current(generation: u64) -> bool {
    state().with_untracked(|s| s.open && s.generation == generation)
}

#[cfg(test)]
pub(super) fn check_window_isolation(visit: &mut impl FnMut(&mut dyn FnMut(u64))) {
    let dir = |id| PathBuf::from(format!("project-{id}/resources/base/media"));
    visit(&mut |id| open(Some(dir(id))));
    visit(&mut |id| {
        assert_eq!(
            state().with_untracked(|s| s.media_dir.clone()),
            Some(dir(id))
        );
        let generation = state().with_untracked(|s| s.generation);
        assert!(picker_current(generation));
        reset_workspace();
        open(Some(dir(id)));
        assert!(!picker_current(generation));
        reset_workspace();
    });
}

pub(crate) fn is_open() -> bool {
    state().with(|s| s.open)
}

pub(crate) fn open(media_dir: Option<PathBuf>) {
    let root = store::current_project_root();
    let media_dir = media_dir.or_else(|| {
        app_services()
            .project
            .resource_catalog(&root)
            .ok()
            .and_then(|catalog| {
                catalog.directories.iter().find_map(|dir| {
                    let candidate = dir.join("base").join("media");
                    candidate.is_dir().then_some(candidate)
                })
            })
    });
    state().update(|s| {
        *s = IconState {
            open: true,
            root: Some(root),
            media_dir,
            name: "app_icon".to_owned(),
            color: "#FFFFFF".to_owned(),
            generation: s.generation + 1,
            ..Default::default()
        };
    });
}

fn pick(kind: &'static str) {
    let title = nsh_core::t!("media.pick_image");
    let generation = state().with_untracked(|s| s.generation);
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let dialog = OpenDialog::files()
                .multiple(false)
                .title(title)
                .filter(FileFilter::new(
                    "Images",
                    ["svg", "png", "jpg", "jpeg", "webp"],
                ));
            let selected = pick_paths(dialog).await;
            if !picker_current(generation) {
                return;
            }
            match selected {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        state().update(|s| {
                            if kind == "foreground" {
                                if s.name == "app_icon"
                                    && let Some(stem) = path.file_stem().and_then(|v| v.to_str())
                                {
                                    s.name = format!("{stem}_layered_image");
                                }
                                s.foreground = Some(path);
                            } else {
                                s.background = Some(path);
                            }
                            s.message.clear();
                        });
                    }
                }
                Ok(None) => {}
                Err(err) => state().update(|s| s.message = err),
            }
        });
    });
}

fn submit() {
    let snapshot = state().with_untracked(|s| {
        (
            s.root.clone(),
            s.media_dir.clone(),
            s.name.trim().to_owned(),
            s.foreground.clone(),
            s.background.clone(),
            s.color.trim().to_owned(),
            s.generation,
        )
    });
    let (Some(root), Some(media_dir), name, Some(foreground), background, color, generation) =
        snapshot
    else {
        state().update(|s| s.message = nsh_core::t!("media.icon_required"));
        return;
    };
    if name.is_empty() {
        state().update(|s| s.message = nsh_core::t!("media.icon_required"));
        return;
    }
    if background.is_none() && !is_hex_color(&color) {
        state().update(|s| s.message = nsh_core::t!("media.color_invalid"));
        return;
    }
    let request = LayeredIconRequest {
        media_dir,
        name,
        foreground,
        background,
        background_color: Some(color),
    };
    let project = app_services().project;
    state().update(|s| {
        s.busy = true;
        s.message.clear();
    });
    crate::plugins::background_task(
        move |_| {
            project
                .create_layered_icon(&root, &request)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if state().with_untracked(|s| s.generation) != generation {
                return;
            }
            match result {
                Ok(result) => {
                    store::refresh_workspace_tree();
                    state().update(|s| {
                        s.busy = false;
                        s.done = Some(result.config_path);
                        s.message = nsh_core::t!("media.icon_done");
                    });
                }
                Err(err) => state().update(|s| {
                    s.busy = false;
                    s.message = err;
                }),
            }
        },
    );
}

fn is_hex_color(raw: &str) -> bool {
    let hex = raw.trim_start_matches('#');
    hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn window() -> impl IntoElement {
    shell(
        "open-deveco-layered-icon",
        "media.icon_title",
        Lucide::Layers,
        (720.0, 540.0),
        is_open,
        |open| {
            if !open {
                state().update(|s| s.open = false);
            }
        },
        content,
    )
}

fn field_row(label: &'static str, body: impl IntoElement) -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            text(tr(label))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().muted_foreground),
        )
        .child(body)
}

fn path_display(path: Option<&PathBuf>) -> SharedString {
    path.map(|p| SharedString::from(p.display().to_string()))
        .unwrap_or_else(|| SharedString::from(""))
}

fn parse_hex_color(raw: &str) -> Option<u32> {
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        u32::from_str_radix(hex, 16).ok()
    } else {
        None
    }
}

fn layered_preview() -> impl IntoElement {
    let tile = |rounded: bool| {
        let radius = if rounded { px(18.0) } else { px(6.0) };
        view()
            .w(px(64.0))
            .h(px(64.0))
            .rounded(radius)
            .overflow_hidden()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(|| theme().border)
            .bg(move || {
                let hex = state().with(|s| s.color.clone());
                if let Some(c) = parse_hex_color(&hex) {
                    AdaptiveColor::from(rgb(c))
                } else {
                    theme().muted
                }
            })
            .child(
                view()
                    .w(px(42.0))
                    .h(px(42.0))
                    .rounded(px(8.0))
                    .items_center()
                    .justify_center()
                    .bg(|| theme().primary.opacity(0.18))
                    .child(
                        text(move || {
                            state().with(|s| {
                                s.foreground
                                    .as_ref()
                                    .and_then(|p| p.file_stem())
                                    .map(|f| f.to_string_lossy().chars().take(4).collect())
                                    .unwrap_or_else(|| "FG".to_owned())
                            })
                        })
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                    ),
            )
    };
    view()
        .test_id("layered-preview")
        .w_full()
        .flex_row()
        .items_center()
        .gap_3()
        .child(tile(false))
        .child(tile(true))
        .child(
            text(move || {
                state().with(|s| {
                    let bg = s
                        .background
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| s.color.clone());
                    let fg = s
                        .foreground
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| nsh_core::t!("media.icon_choose"));
                    format!("{fg}  /  {bg}")
                })
            })
            .flex_1()
            .min_w(px(0.0))
            .truncate()
            .text_size(px(11.5))
            .text_color(|| theme().muted_foreground),
        )
}

fn content() -> AnyElement {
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
                        text(tr("media.icon_hint"))
                            .text_size(px(12.0))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(field_row(
                        "media.icon_name",
                        text_field()
                            .test_id("layered.name")
                            .w_full()
                            .value(|| state().with(|s| s.name.clone()))
                            .on_change(|v: &str| state().update(|s| s.name = v.to_owned())),
                    ))
                    .child(field_row(
                        "media.icon_foreground",
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(move || {
                                    let path = state().with(|s| s.foreground.clone());
                                    if path.is_some() {
                                        path_display(path.as_ref())
                                    } else {
                                        SharedString::from(tr_string("media.icon_choose")())
                                    }
                                })
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(12.0))
                                .text_color(|| theme().foreground),
                            )
                            .child(
                                secondary_button(tr("media.icon_choose"), || pick("foreground"))
                                    .test_id("layered.foreground"),
                            ),
                    ))
                    .child(field_row(
                        "media.icon_background",
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(move || {
                                    let path = state().with(|s| s.background.clone());
                                    if path.is_some() {
                                        path_display(path.as_ref())
                                    } else {
                                        SharedString::from("")
                                    }
                                })
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(12.0))
                                .text_color(|| theme().muted_foreground),
                            )
                            .child(
                                secondary_button(tr("media.icon_choose"), || pick("background"))
                                    .test_id("layered.background"),
                            )
                            .child(when(
                                || state().with(|s| s.background.is_some()),
                                || {
                                    icon_button(
                                        Lucide::X,
                                        tr("modals.cancel"),
                                        || false,
                                        || state().update(|s| s.background = None),
                                    )
                                },
                            )),
                    ))
                    .child(field_row(
                        "media.icon_color",
                        text_field()
                            .test_id("layered.color")
                            .w(px(160.0))
                            .disabled(|| state().with(|s| s.background.is_some()))
                            .placeholder("#FFFFFF")
                            .value(|| state().with(|s| s.color.clone()))
                            .on_change(|v: &str| state().update(|s| s.color = v.to_owned())),
                    ))
                    .child(layered_preview())
                    .child(
                        view()
                            .w_full()
                            .flex_col()
                            .gap_1()
                            .child(
                                text(tr("media.icon_config"))
                                    .text_size(px(12.0))
                                    .text_color(|| theme().muted_foreground),
                            )
                            .child(
                                text(move || {
                                    let name = state().with(|s| s.name.clone());
                                    let base = name.trim_end_matches("_layered_image");
                                    SharedString::from(format!(
                                        "base/media/{base}_foreground.png + {base}_background.png + layered_image.json"
                                    ))
                                })
                                .text_size(px(11.5))
                                .text_color(|| theme().foreground),
                            ),
                    ),
            ),
        )
        .child(when(
            || state().with(|s| !s.message.is_empty()),
            || {
                text(|| state().with(|s| s.message.clone()))
                    .w_full()
                    .px_4()
                    .py_1()
                    .text_size(px(12.0))
                    .text_color(move || {
                        if state().with(|s| s.done.is_some()) {
                            crate::theme::success()
                        } else {
                            theme().destructive
                        }
                    })
            },
        ))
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
                    || state().with(|s| !s.busy && s.foreground.is_none()),
                    || {
                        text(tr("media.icon_hint_foreground"))
                            .test_id("layered-disabled-reason")
                            .flex_1()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(|| theme().muted_foreground)
                    },
                ))
                .child(when(
                    || state().with(|s| s.busy),
                    || crate::controls::spinner_icon(15.0, || color(theme().ring)),
                ))
                .child(
                    secondary_button(tr("modals.cancel"), || {
                        state().update(|s| s.open = false);
                    }),
                )
                .child(
                    primary_button(tr("media.icon_generate"), submit)
                        .test_id("layered.generate")
                        .disabled(|| state().with(|s| s.busy || s.foreground.is_none())),
                ),
        )
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_hex_colors() {
        assert!(is_hex_color("#FFFFFF"));
        assert!(is_hex_color("00ff88"));
        assert!(!is_hex_color("white"));
        assert!(!is_hex_color("#FFF"));
    }
}

#[cfg(test)]
mod headless_tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use nsh_base::button;
    use nsh_engine::{EngineConfig, Points, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, Diagnostic, LanguageId, LayeredIconResult, LogRecordLevel,
        LogService, LspService, OutlineSymbol, ProjectInfo, ProjectService, ProjectTreeItem,
        RecentProjectRecord, ResourceEntry, ToolchainSettings,
    };

    use super::*;
    use crate::i18n::LanguageOption;
    use crate::services::set_app_services;

    static ICON_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct MockIcon {
        requests: Arc<Mutex<Vec<LayeredIconRequest>>>,
    }

    impl LspService for MockIcon {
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

    impl ProjectService for MockIcon {
        fn name(&self) -> &'static str {
            "mock-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                name: "IconTest".into(),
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
        fn create_layered_icon(
            &self,
            _: &Path,
            req: &LayeredIconRequest,
        ) -> CoreResult<LayeredIconResult> {
            self.requests.lock().unwrap().push(req.clone());
            let config = req.media_dir.join(format!("{}.json", req.name));
            Ok(LayeredIconResult {
                config_path: config.clone(),
                files: vec![config],
            })
        }
    }

    impl LogService for MockIcon {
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

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        view()
            .w(px(760.0))
            .h(px(560.0))
            .flex_col()
            .child(
                button()
                    .test_id("icon.open")
                    .on_press(|| {
                        open(Some(PathBuf::from(
                            "/proj/entry/src/main/resources/base/media",
                        )))
                    })
                    .child("Open"),
            )
            .child(crate::windows::resources::layered_icon_window())
    }

    #[test]
    fn wizard_validates_colors_and_generates_layered_icon() -> Result<(), String> {
        let _lock = ICON_TEST_LOCK.lock().unwrap();
        let prev = app_services();
        let _restore = Restore(prev.clone());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let mock = Arc::new(MockIcon {
            requests: requests.clone(),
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

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(760.0), Points(560.0));
        let mut app = Headless::start(config).expect("headless icon wizard should start");

        app.wait_for("id:icon.open")?;
        app.press("id:icon.open")?;
        app.wait_for("Layered Icon Wizard")?;
        app.wait_for("id:layered.name")?;
        app.wait_for("app_icon")?;
        app.wait_for(
            "base/media/app_icon_foreground.png + app_icon_background.png + layered_image.json",
        )?;

        let foreground = PathBuf::from("/tmp/icon.svg");
        app.on_pick_paths(vec![foreground.clone()])?;
        app.press("id:layered.foreground")?;
        app.wait_for("/tmp/icon.svg")?;

        app.on_pick_paths(vec![PathBuf::from("/tmp/background.png")])?;
        app.press("id:layered.background")?;
        app.wait_for("/tmp/background.png")?;

        // With a background image selected, the hex color field is disabled.
        let disabled = !app.screen().enabled("id:layered.color")?;
        assert!(
            disabled,
            "color input should be disabled when a background image is set"
        );

        app.press("id:layered.generate")?;
        app.wait_for("Layered icon assets generated.")?;
        {
            let sent = requests.lock().unwrap();
            let last = sent
                .last()
                .expect("generate should call create_layered_icon");
            assert_eq!(last.name, "icon_layered_image");
            assert_eq!(last.foreground, foreground);
            assert_eq!(last.background, Some(PathBuf::from("/tmp/background.png")));
            assert_eq!(
                last.media_dir,
                PathBuf::from("/proj/entry/src/main/resources/base/media")
            );
        }
        Ok(())
    }
}
