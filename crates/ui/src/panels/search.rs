//! 工作区全文检索面板（支持大小写敏感切换、后台线程检索与点击跳转定位）。

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use nsh_base::{button, input, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::WorkspaceSearchMatch;

use crate::controls::{empty_state_card, lucide_icon, version_badge};
use crate::i18n::{tr, tr_string};
use crate::icons;
use crate::services::app_services;
use crate::store;

const SEARCH_MATCH_LIMIT: usize = 200;

#[derive(Clone, Default)]
struct SearchPanelState {
    query: String,
    case_sensitive: bool,
    results: Vec<WorkspaceSearchMatch>,
    busy: bool,
    searched: bool,
    last_root: Option<PathBuf>,
    error: Option<SharedString>,
    job_id: u64,
}

struct SearchOutcome {
    job_id: u64,
    result: Result<Vec<WorkspaceSearchMatch>, String>,
}

static PENDING_SEARCH_RX: OnceLock<Mutex<Option<(u64, Receiver<SearchOutcome>)>>> = OnceLock::new();

fn search_rx_slot() -> &'static Mutex<Option<(u64, Receiver<SearchOutcome>)>> {
    PENDING_SEARCH_RX.get_or_init(|| Mutex::new(None))
}

fn search_state() -> Signal<SearchPanelState> {
    global::<SearchPanelState>()
}

fn toggle_case_sensitive() {
    search_state().update(|s| s.case_sensitive = !s.case_sensitive);
}

fn trigger_search() {
    let root = store::current_project_root();
    let (query, case_sensitive, next_job) = search_state().with_untracked(|s| {
        (
            s.query.clone(),
            s.case_sensitive,
            s.job_id.wrapping_add(1),
        )
    });

    if query.is_empty() {
        *search_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = None;
        search_state().update(|s| {
            s.results.clear();
            s.busy = false;
            s.searched = false;
            s.error = None;
            s.job_id = next_job;
            s.last_root = Some(root);
        });
        return;
    }

    search_state().update(|s| {
        s.busy = true;
        s.error = None;
        s.job_id = next_job;
        s.last_root = Some(root.clone());
    });

    let services = app_services();
    let (tx, rx) = mpsc::channel();
    *search_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some((next_job, rx));
    std::thread::spawn(move || {
        let result = services
            .project
            .search_workspace_text(&root, &query, case_sensitive, SEARCH_MATCH_LIMIT)
            .map_err(|e| e.to_string());
        let _ = tx.send(SearchOutcome {
            job_id: next_job,
            result,
        });
    });
}

fn poll_search_results() {
    let outcome = {
        let mut guard = search_rx_slot().lock().unwrap_or_else(|e| e.into_inner());
        let Some((rx_job, rx)) = guard.as_ref() else {
            return;
        };
        let rx_job = *rx_job;
        match rx.try_recv() {
            Ok(out) => {
                *guard = None;
                Some(out)
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                *guard = None;
                Some(SearchOutcome {
                    job_id: rx_job,
                    result: Err("Search worker disconnected unexpectedly".to_owned()),
                })
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    };

    let Some(outcome) = outcome else {
        return;
    };
    let active_job = search_state().with_untracked(|s| s.job_id);
    if outcome.job_id != active_job {
        return;
    }

    match outcome.result {
        Ok(matches) => {
            search_state().update(|s| {
                s.results = matches;
                s.busy = false;
                s.searched = true;
                s.error = None;
            });
        }
        Err(err) => {
            search_state().update(|s| {
                s.results.clear();
                s.busy = false;
                s.searched = true;
                s.error = Some(err.into());
            });
        }
    }
}

/// 左侧边栏「全局搜索」面板主体。
pub fn search_panel_body() -> impl IntoElement {
    effect(move || {
        let root = store::current_project_root();
        untracked(move || {
            let sig = search_state();
            if sig.with_untracked(|s| s.last_root.as_ref() != Some(&root)) {
                *search_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = None;
                sig.update(|s| {
                    s.last_root = Some(root);
                    s.results.clear();
                    s.busy = false;
                    s.searched = false;
                    s.error = None;
                    s.job_id = s.job_id.wrapping_add(1);
                });
            }
        });
    });

    let _poll = set_interval(Duration::from_millis(50), poll_search_results);

    let case_active = move || search_state().with(|s| s.case_sensitive);

    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_2()
                .flex_col()
                .gap_1p5()
                .border_b_1()
                .border_color(move || theme().sidebar_border)
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            input()
                                .flex_1()
                                .min_w(px(0.0))
                                .h(px(28.0))
                                .px_2()
                                .rounded(move || theme().radius)
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().border)
                                .value(move || search_state().with(|s| s.query.clone()))
                                .on_change(move |val: &str| {
                                    search_state().update(|s| {
                                        s.query = val.to_owned();
                                        s.error = None;
                                    });
                                })
                                .on_submit(move |_: &str| trigger_search())
                                .placeholder(tr_string("panels.search_placeholder"))
                                .placeholder_color(|| color(theme().muted_foreground))
                                .caret_color(|| color(theme().primary))
                                .text_size(px(12.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            button()
                                .accessibility_label(tr("panels.search_case"))
                                .selected(case_active)
                                .on_press(toggle_case_sensitive)
                                .w(px(28.0))
                                .h(px(28.0))
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .rounded(move || theme().radius)
                                .bg(move || {
                                    if case_active() {
                                        theme().primary
                                    } else {
                                        theme().secondary
                                    }
                                })
                                .border_1()
                                .border_color(move || {
                                    if case_active() {
                                        theme().ring
                                    } else {
                                        theme().border
                                    }
                                })
                                .hover(move |s| {
                                    s.bg(move || {
                                        if case_active() {
                                            theme().primary
                                        } else {
                                            theme().accent
                                        }
                                    })
                                })
                                .active(|s| s.opacity(0.82))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(
                                    text("Aa")
                                        .text_size(px(11.5))
                                        .line_height(LineHeight::Normal)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || {
                                            if case_active() {
                                                theme().primary_foreground
                                            } else {
                                                theme().secondary_foreground
                                            }
                                        }),
                                ),
                        ),
                )
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .child(
                            button()
                                .disabled(move || search_state().with(|s| s.busy))
                                .on_press(trigger_search)
                                .h(px(26.0))
                                .px_2p5()
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap_1p5()
                                .rounded(move || theme().radius)
                                .bg(move || theme().primary)
                                .hover(|s| s.opacity(0.9))
                                .active(|s| s.opacity(0.8))
                                .style_when(
                                    move || search_state().with(|s| s.busy),
                                    |s| s.opacity(0.6),
                                )
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(lucide_icon(icons::SEARCH, 12.5, move || {
                                    color(theme().primary_foreground)
                                }))
                                .child(
                                    text(tr("panels.search_btn"))
                                        .text_size(px(12.0))
                                        .line_height(LineHeight::Normal)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().primary_foreground),
                                ),
                        )
                        .child(when(
                            move || {
                                search_state().with(|s| s.busy || !s.results.is_empty())
                            },
                            || {
                                version_badge(move || -> SharedString {
                                    search_state().with(|s| {
                                        if s.busy {
                                            "...".to_owned()
                                        } else if s.results.len() >= SEARCH_MATCH_LIMIT {
                                            format!("{}+", s.results.len())
                                        } else {
                                            format!("{}", s.results.len())
                                        }
                                    })
                                    .into()
                                })
                            },
                        )),
                ),
        )
        .child(
            scroll().flex_1().w_full().min_w(px(0.0)).min_h(px(0.0)).child(
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .p_1p5()
                    .flex_col()
                    .gap_1()
                    .child(when(
                        move || search_state().with(|s| s.error.is_some()),
                        || {
                            text(move || {
                                search_state()
                                    .with(|s| s.error.clone())
                                    .unwrap_or_default()
                            })
                            .p_2()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().destructive)
                        },
                    ))
                    .child(when(
                        move || {
                            search_state().with(|s| {
                                !s.searched && !s.busy && s.results.is_empty() && s.error.is_none()
                            })
                        },
                        || {
                            empty_state_card(
                                icons::FILE_SEARCH,
                                tr("panels.search_btn"),
                                tr("panels.search_empty"),
                            )
                        },
                    ))
                    .child(when(
                        move || {
                            search_state().with(|s| {
                                s.searched && !s.busy && s.results.is_empty() && s.error.is_none()
                            })
                        },
                        || {
                            empty_state_card(
                                icons::SEARCH_CODE,
                                tr("panels.search_no_matches"),
                                move || search_state().with(|s| s.query.clone()),
                            )
                        },
                    ))
                    .child(each(
                        move || search_state().with(|s| s.results.clone()),
                        |m| format!("{}:{}:{}", m.relative_path, m.line, m.column),
                        |item, _| {
                            let m = item.get_untracked();
                            let loc_label =
                                format!("{}:{}:{}", m.relative_path, m.line, m.column);
                            let preview = m.preview.clone();
                            let full_path = m.full_path.clone();
                            let line = m.line;
                            let column = m.column;

                            button()
                                .on_press(move || {
                                    store::open_diagnostic_location(
                                        full_path.clone(),
                                        line,
                                        column,
                                    );
                                })
                                .w_full()
                                .min_w(px(0.0))
                                .px_2()
                                .py_1p5()
                                .flex_col()
                                .items_start()
                                .gap_0p5()
                                .rounded(px(4.0))
                                .hover(|s| s.bg(move || theme().sidebar_accent))
                                .active(|s| s.opacity(0.84))
                                .child(
                                    view()
                                        .w_full()
                                        .min_w(px(0.0))
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(lucide_icon(icons::FILE_CODE, 11.5, move || {
                                            color(theme().primary)
                                        }))
                                        .child(
                                            text(loc_label)
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .truncate()
                                                .text_size(px(11.5))
                                                .line_height(LineHeight::Normal)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().sidebar_foreground),
                                        ),
                                )
                                .child(
                                    text(preview)
                                        .w_full()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(px(11.0))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().muted_foreground),
                                )
                        },
                    )),
            ),
        )
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult, DapService,
        DebugSessionConfig, DebugSessionHandle, DeviceInfo, DeviceService, Diagnostic, LanguageId,
        LanguageToolchainReport, LanguageToolchainService, LogRecordLevel, LogService, LspService,
        OutlineSymbol, PreviewService, PreviewState, ProfileSampleKind, ProfilerService,
        ProjectInfo, ProjectService, ProjectTreeItem, RecentProjectRecord, ResourceEntry,
        TerminalService, ToolchainSettings,
    };

    use super::*;
    use crate::i18n::LanguageOption;
    use crate::services::set_app_services;

    static SEARCH_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct RestoreServices(AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    struct SearchMockProject {
        calls: Arc<Mutex<Vec<(String, bool, usize)>>>,
        matches: Vec<WorkspaceSearchMatch>,
    }

    impl LspService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-lsp"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, c: &str) -> CoreResult<String> {
            Ok(c.to_owned())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
    }

    impl ProjectService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-search-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                name: "SearchTest".to_owned(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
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
        fn search_workspace_text(
            &self,
            _: &Path,
            query: &str,
            case_sensitive: bool,
            limit: usize,
        ) -> CoreResult<Vec<WorkspaceSearchMatch>> {
            self.calls
                .lock()
                .unwrap()
                .push((query.to_owned(), case_sensitive, limit));
            Ok(self
                .matches
                .iter()
                .filter(|m| {
                    if case_sensitive {
                        m.preview.contains(query)
                    } else {
                        m.preview.to_lowercase().contains(&query.to_lowercase())
                    }
                })
                .take(limit)
                .cloned()
                .collect())
        }
    }

    impl BuildService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-build"
        }
        fn sync_project(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
            Err(CoreError::NotImplemented("build"))
        }
    }
    impl DeviceService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-device"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(Vec::new())
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            Ok(())
        }
    }
    impl DapService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-dap"
        }
        fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
            Err(CoreError::NotImplemented("dap"))
        }
        fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
            Ok(())
        }
    }
    impl PreviewService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-preview"
        }
        fn state(&self) -> PreviewState {
            PreviewState::Stopped
        }
        fn start_preview(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn stop_preview(&self) -> CoreResult<()> {
            Ok(())
        }
    }
    impl ProfilerService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-profiler"
        }
        fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
            Ok(())
        }
        fn stop_capture(&self, _: &str) -> CoreResult<()> {
            Ok(())
        }
    }
    impl TerminalService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-terminal"
        }
        fn open_session(&self, _: &Path, _: u16, _: u16) -> CoreResult<u64> {
            Err(CoreError::NotImplemented("terminal"))
        }
        fn write_input(&self, _: u64, _: &[u8]) -> CoreResult<()> {
            Ok(())
        }
        fn resize_session(&self, _: u64, _: u16, _: u16) -> CoreResult<()> {
            Ok(())
        }
        fn drain_output(&self, _: u64) -> CoreResult<Vec<u8>> {
            Ok(Vec::new())
        }
        fn close_session(&self, _: u64) -> CoreResult<()> {
            Ok(())
        }
    }
    impl LogService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-log"
        }
        fn level(&self) -> LogRecordLevel {
            LogRecordLevel::Error
        }
        fn set_level(&self, _: LogRecordLevel) {}
        fn log_dir(&self) -> PathBuf {
            PathBuf::from("logs")
        }
        fn current_log_file(&self) -> PathBuf {
            PathBuf::from("logs/test.log")
        }
        fn write(&self, _: LogRecordLevel, _: &str, _: &str) -> CoreResult<bool> {
            Ok(false)
        }
        fn recent_lines(&self, _: usize) -> CoreResult<Vec<String>> {
            Ok(Vec::new())
        }
    }
    struct MockLang(LanguageId, &'static str);
    impl LanguageToolchainService for MockLang {
        fn name(&self) -> &'static str {
            self.1
        }
        fn language(&self) -> LanguageId {
            self.0
        }
        fn detect_toolchain(
            &self,
            _: Option<&Path>,
            _: &ToolchainSettings,
        ) -> LanguageToolchainReport {
            LanguageToolchainReport {
                language: self.0,
                backend_name: self.1.to_owned(),
                available: false,
                sdk_or_root: None,
                compiler_path: None,
                package_manager_path: None,
                lsp_server_path: None,
                project_files: Vec::new(),
                notes: String::new(),
            }
        }
        fn build_command_preview(&self, _: &Path, _: &ToolchainSettings) -> CoreResult<Vec<String>> {
            Err(CoreError::NotImplemented(self.1))
        }
    }

    #[component]
    fn SearchPanelHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);

        view()
            .w(px(252.0))
            .h(px(480.0))
            .flex_col()
            .bg(move || theme().sidebar)
            .child(search_panel_body())
    }

    #[test]
    fn search_panel_runs_async_search_toggles_case_and_renders_matches() -> Result<(), String> {
        let _lock = SEARCH_TEST_LOCK.lock().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let prev = app_services();
        let _restore = RestoreServices(prev);
        let mock = Arc::new(SearchMockProject {
            calls: calls.clone(),
            matches: vec![WorkspaceSearchMatch {
                relative_path: "entry/src/main/ets/pages/Index.ets".to_owned(),
                full_path: PathBuf::from("/tmp/Index.ets"),
                line: 12,
                column: 5,
                preview: "Text('Hello Harmony')".to_owned(),
            }],
        });
        set_app_services(AppServices {
            lsp: mock.clone(),
            project: mock.clone(),
            build: mock.clone(),
            device: mock.clone(),
            dap: mock.clone(),
            preview: mock.clone(),
            profiler: mock.clone(),
            terminal: mock.clone(),
            log: mock,
            cj: Arc::new(MockLang(LanguageId::Cangjie, "mock-cj")),
            rs: Arc::new(MockLang(LanguageId::Rust, "mock-rs")),
            cpp: Arc::new(MockLang(LanguageId::Cpp, "mock-cpp")),
        });

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(400.0), Points(520.0)),
            ..EngineConfig::new(Root::of::<SearchPanelHarness>())
        })
        .expect("headless search panel should start");

        app.wait_for("输入关键词在当前工作区源码与配置文件中全文检索。")?;
        app.press("Aa")?;
        app.type_text("在工作区中搜索文本...", "Harmony")?;
        app.press("搜索")?;

        app.wait_for("entry/src/main/ets/pages/Index.ets:12:5")?;
        app.wait_for("Text('Hello Harmony')")?;
        {
            let recorded = calls.lock().unwrap();
            assert_eq!(recorded.as_slice(), &[("Harmony".to_owned(), true, 200)]);
        }

        // Case-sensitive mismatch shows no-matches card
        app.clear("Harmony")?;
        app.type_text("在工作区中搜索文本...", "harmony")?;
        app.press("搜索")?;
        app.wait_for("未找到匹配结果。")?;

        Ok(())
    }
}
