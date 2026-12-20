//! SDK Manager 状态仓库：本地版本扫描、在线清单、勾选安装、实时进度与取消、
//! 工程缺失 SDK 提示与安装后工具链联动。

use open_deveco_core::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use crate::services::app_services;

use super::*;

pub(super) fn sdk_cancel() -> Arc<AtomicBool> {
    crate::projects::local::<Arc<AtomicBool>>().get_untracked()
}

fn new_sdk_task() -> Arc<AtomicBool> {
    let cancel = Arc::new(AtomicBool::new(false));
    crate::projects::local::<Arc<AtomicBool>>().set(cancel.clone());
    cancel
}

enum SdkJobEvent {
    Progress(SdkDownloadProgress),
    Done(Result<SdkJobDone, String>),
}

enum SdkJobDone {
    Fetched(Vec<SdkPackageInfo>),
    Installed(Vec<SdkInstalledVersion>),
}

fn rx_slot() -> std::rc::Rc<Mutex<Option<Receiver<SdkJobEvent>>>> {
    crate::projects::local::<std::rc::Rc<Mutex<Option<Receiver<SdkJobEvent>>>>>().get_untracked()
}

pub fn sdk_packages() -> Vec<SdkPackageInfo> {
    state().with(|s| s.sdk_packages.clone())
}

pub fn sdk_installed() -> Vec<SdkInstalledVersion> {
    state().with(|s| s.sdk_installed.clone())
}

pub fn sdk_is_selected(name: &str) -> bool {
    state().with(|s| s.sdk_selected.iter().any(|n| n == name))
}

pub fn sdk_progress() -> Option<SdkDownloadProgress> {
    state().with(|s| s.sdk_progress.clone())
}

pub fn sdk_busy() -> bool {
    state().with(|s| s.sdk_busy)
}

pub fn sdk_notice() -> Option<SharedString> {
    state().with(|s| s.sdk_notice.clone())
}

pub fn sdk_mirror_url() -> String {
    state().with(|s| s.sdk_mirror_url.clone())
}

pub fn set_sdk_mirror_url(url: String) {
    state().update(|s| s.sdk_mirror_url = url);
}

pub fn sdk_proxy_url() -> String {
    state().with(|s| {
        if !s.pref_draft.http_proxy.trim().is_empty() {
            s.pref_draft.http_proxy.clone()
        } else {
            s.sdk_proxy_url.clone()
        }
    })
}

pub fn set_sdk_proxy_url(url: String) {
    state().update(|s| {
        s.sdk_proxy_url = url.clone();
        s.pref_draft.http_proxy = url;
        s.preference_error = None;
    });
}

pub fn sdk_config_changed() -> bool {
    state().with(|s| {
        s.sdk_config_loaded
            && (s.sdk_mirror_url != s.sdk_mirror_saved || s.sdk_proxy_url != s.sdk_proxy_saved)
    })
}

pub(super) fn load_sdk_config(force: bool) {
    let already_loaded = state().with_untracked(|s| s.sdk_config_loaded);
    if already_loaded && !force {
        return;
    }
    if let Ok(config) = app_services().sdk.load_sdk_manager_config() {
        let mirror = config.mirror_url.unwrap_or_default();
        let proxy = config.proxy_url.unwrap_or_default();
        state().update(|s| {
            if let Some(dir) = config.install_dir
                && s.toolchain_draft.sdk_path.is_none()
            {
                s.toolchain_draft.sdk_path = Some(dir);
            }
            if force || (!s.sdk_config_loaded && s.sdk_mirror_url.is_empty()) {
                s.sdk_mirror_url = mirror.clone();
            }
            if force || (!s.sdk_config_loaded && s.sdk_proxy_url.is_empty()) {
                s.sdk_proxy_url = proxy.clone();
            }
            if force && !proxy.trim().is_empty() && s.pref_draft.http_proxy.trim().is_empty() {
                s.pref_draft.http_proxy = proxy.clone();
            }
            s.sdk_mirror_saved = mirror;
            s.sdk_proxy_saved = proxy;
            s.sdk_active_version = config.active_version;
            s.sdk_config_loaded = true;
        });
    }
}

pub(super) fn revert_sdk_config() {
    state().update(|s| {
        s.sdk_mirror_url = s.sdk_mirror_saved.clone();
        s.sdk_proxy_url = s.sdk_proxy_saved.clone();
        s.sdk_config_loaded = false;
    });
}

pub(super) fn commit_sdk_config() {
    if !state().with_untracked(|s| s.sdk_config_loaded) {
        return;
    }
    persist_sdk_config();
    state().update(|s| {
        s.sdk_mirror_saved = s.sdk_mirror_url.clone();
        s.sdk_proxy_saved = s.sdk_proxy_url.clone();
    });
}

pub fn sdk_active_version() -> Option<String> {
    state().with(|s| s.sdk_active_version.clone())
}

pub fn sdk_root() -> PathBuf {
    state().with(|s| {
        s.toolchain_draft
            .sdk_path
            .clone()
            .or_else(|| s.toolchain.sdk_path.clone())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    })
}

fn persist_sdk_config() {
    let services = app_services();
    let (mirror, proxy, root, active) = state().with(|s| {
        let proxy = if !s.pref_draft.http_proxy.trim().is_empty() {
            s.pref_draft.http_proxy.trim().to_owned()
        } else {
            s.sdk_proxy_url.trim().to_owned()
        };
        (
            s.sdk_mirror_url.trim().to_owned(),
            proxy,
            s.toolchain_draft
                .sdk_path
                .clone()
                .or_else(|| s.toolchain.sdk_path.clone()),
            s.sdk_active_version.clone(),
        )
    });
    let config = SdkManagerConfig {
        install_dir: root,
        mirror_url: (!mirror.is_empty()).then_some(mirror),
        proxy_url: (!proxy.is_empty()).then_some(proxy),
        active_version: active,
    };
    let _ = services.sdk.save_sdk_manager_config(&config);
}

/// 打开 SDK Manager 设置页并加载本地已安装版本与持久化配置。
pub fn open_sdk_manager() {
    load_sdk_config(true);
    refresh_sdk_installed();
    super::settings::select_settings_page(SettingsPage::Sdk);
}

/// 扫描本地 SDK 根目录下的 API 版本与组件状态。
pub fn refresh_sdk_installed() {
    if crate::companion::supported() {
        return;
    }
    if sdk_busy() {
        return;
    }
    let services = app_services();
    let root = sdk_root();
    match services.sdk.scan_installed_versions(&root) {
        Ok(installed) => {
            let active = state().with(|s| s.sdk_active_version.clone());
            let active = active.filter(|version| {
                installed
                    .iter()
                    .any(|item| item.api_version.eq_ignore_ascii_case(version))
            });
            state().update(|s| {
                s.sdk_installed = installed;
                s.sdk_active_version = active;
                s.sdk_busy = false;
                s.sdk_notice = None;
                s.status_message = StatusText::Key("modals.sdk_scanned");
            });
            check_current_project_sdk();
        }
        Err(CoreError::NotImplemented(_)) => state().update(|s| {
            s.sdk_installed.clear();
            s.sdk_notice = None;
            s.sdk_busy = false;
        }),
        Err(err) => {
            state().update(|s| {
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("modals.sdk_scan_failed")).into(),
                );
            });
        }
    }
}

fn spawn_sdk_job(task: impl FnOnce() -> SdkJobEvent + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    *rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    new_sdk_task();
    state().update(|s| {
        s.sdk_busy = true;
        s.sdk_progress = None;
        s.status_message = StatusText::Key("modals.sdk_busy");
    });
    std::thread::spawn(move || {
        let event = task();
        let _ = tx.send(event);
    });
}

/// 拉取 OpenHarmony SDK 在线清单（支持镜像源与 HTTP 代理配置）。
pub fn fetch_sdk_packages() {
    if sdk_busy() {
        return;
    }
    load_sdk_config(false);
    let services = app_services();
    let root = sdk_root();
    let mirror = state().with(|s| {
        let m = s.sdk_mirror_url.trim().to_owned();
        (!m.is_empty()).then_some(m)
    });
    let proxy = state().with(|s| {
        let p = if !s.pref_draft.http_proxy.trim().is_empty() {
            s.pref_draft.http_proxy.trim()
        } else if !s.sdk_proxy_url.trim().is_empty() {
            s.sdk_proxy_url.trim()
        } else {
            s.preferences.http_proxy.trim()
        }
        .to_owned();
        (!p.is_empty()).then_some(p)
    });
    spawn_sdk_job(move || {
        let result = services
            .sdk
            .list_sdk_packages(&root, mirror.as_deref(), proxy.as_deref())
            .map_err(|e| e.to_string())
            .map(SdkJobDone::Fetched);
        SdkJobEvent::Done(result)
    });
}

pub fn toggle_sdk_selected(name: String) {
    state().update(|s| {
        if let Some(pos) = s.sdk_selected.iter().position(|n| *n == name) {
            s.sdk_selected.remove(pos);
        } else {
            s.sdk_selected.push(name);
        }
    });
}

/// 安装当前勾选的组件包（未勾选时安装全部缺失组件）。
pub fn install_sdk_selected() {
    if sdk_busy() {
        return;
    }
    let packages = state().with(|s| {
        let selected: Vec<SdkPackageInfo> = s
            .sdk_packages
            .iter()
            .filter(|p| s.sdk_selected.iter().any(|n| n == &p.name))
            .cloned()
            .collect();
        if !selected.is_empty() {
            selected
        } else {
            s.sdk_packages
                .iter()
                .filter(|p| !p.installed)
                .cloned()
                .collect()
        }
    });
    if packages.is_empty() {
        state().update(|s| {
            s.status_message = StatusText::Key("modals.sdk_nothing_to_install");
        });
        return;
    }
    load_sdk_config(false);
    let services = app_services();
    let root = sdk_root();
    let mirror = state().with(|s| {
        let m = s.sdk_mirror_url.trim().to_owned();
        (!m.is_empty()).then_some(m)
    });
    let proxy = state().with(|s| {
        let p = if !s.pref_draft.http_proxy.trim().is_empty() {
            s.pref_draft.http_proxy.trim()
        } else if !s.sdk_proxy_url.trim().is_empty() {
            s.sdk_proxy_url.trim()
        } else {
            s.preferences.http_proxy.trim()
        }
        .to_owned();
        (!p.is_empty()).then_some(p)
    });
    let (tx, rx) = mpsc::channel();
    *rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    let cancel = new_sdk_task();
    state().update(|s| {
        s.sdk_busy = true;
        s.sdk_installing = true;
        s.sdk_progress = None;
        s.status_message = StatusText::Key("modals.sdk_busy");
    });
    std::thread::spawn(move || {
        let progress_tx = tx.clone();
        let result = services
            .sdk
            .install_sdk_packages(
                &root,
                &packages,
                mirror.as_deref(),
                proxy.as_deref(),
                &|p| {
                    let _ = progress_tx.send(SdkJobEvent::Progress(p));
                },
                &|| cancel.load(Ordering::Acquire),
            )
            .map_err(|e| e.to_string())
            .map(SdkJobDone::Installed);
        let _ = tx.send(SdkJobEvent::Done(result));
    });
}

pub(super) fn sdk_cancelling() -> bool {
    sdk_cancel().load(Ordering::Acquire)
}

pub fn cancel_sdk_task() {
    if !state().with_untracked(|s| s.sdk_installing) || sdk_cancelling() {
        return;
    }
    sdk_cancel().store(true, Ordering::Release);
    if let Err(err) = app_services().sdk.cancel_sdk_task() {
        log::warn!("SDK cancel request failed: {err}");
    }
    state().update(|s| {
        s.status_message = StatusText::Key("modals.sdk_cancelling");
    });
}

/// 卸载指定已安装 API 版本（component 为空时卸载整个版本目录）。
pub fn uninstall_sdk_version(api_version: String) {
    if sdk_busy() {
        return;
    }
    let services = app_services();
    let root = sdk_root();
    match services
        .sdk
        .uninstall_sdk_package(&root, &api_version, None)
    {
        Ok(()) => {
            state().update(|s| {
                s.status_message = StatusText::Custom(
                    format!("{} {api_version}", nsh_core::t!("modals.sdk_uninstalled")).into(),
                );
            });
            refresh_sdk_installed();
        }
        Err(err) => {
            state().update(|s| {
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("modals.sdk_uninstall_failed")).into(),
                );
            });
        }
    }
}

/// 若已打开工程声明了 `compileSdkVersion` 且本地缺少对应 API 版本，则生成状态栏提示。
pub fn check_current_project_sdk() {
    let project = state().with(|s| s.project.clone());
    let mut installed = sdk_installed();
    // Bundled SDKs are valid compiler targets, but must never appear in the
    // SDK manager's uninstall list. Include them only in this lookup.
    if let Some(path) = super::current_toolchain().sdk_path {
        let root = PathBuf::from(path);
        installed.extend(
            app_services()
                .project
                .project_sdk_versions(&root)
                .into_iter()
                .filter(|v| v.installed)
                .map(|v| SdkInstalledVersion {
                    api_version: v.version,
                    root: root.clone(),
                    components: Vec::new(),
                    disk_size_bytes: 0,
                }),
        );
    }
    let notice = project_missing_sdk_notice(
        &project,
        &super::configurations::active_product(),
        &installed,
    );
    state().update(|s| s.sdk_notice = notice);
}

/// 纯逻辑：判断工程 `compileSdkVersion` 是否已在本地 SDK 列表中缺失，返回所需版本字符串。
pub fn missing_sdk_version_for_project(
    project: &ProjectInfo,
    product: &str,
    installed: &[SdkInstalledVersion],
) -> Option<String> {
    let required = project
        .products
        .iter()
        .find(|p| p.name == product)
        .or_else(|| project.products.first())
        .and_then(|p| p.compile_sdk_version.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let required_api = extract_api_number(required);
    let found = installed.iter().any(|v| {
        let api = v.api_version.to_ascii_lowercase();
        match &required_api {
            Some(num) => extract_api_number(&api).as_ref() == Some(num),
            None => api.contains(&required.to_ascii_lowercase()),
        }
    });
    (!found).then(|| required.to_owned())
}

pub fn project_missing_sdk_notice(
    project: &ProjectInfo,
    product: &str,
    installed: &[SdkInstalledVersion],
) -> Option<SharedString> {
    let required = missing_sdk_version_for_project(project, product, installed)?;
    Some(
        format!(
            "{} {required}",
            nsh_core::t!("modals.sdk_missing_for_project")
        )
        .into(),
    )
}

pub(super) fn extract_api_number(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.split('(').nth(1) {
        let digits: String = inner.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }
    let digits: String = trimmed
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    (!digits.is_empty()).then_some(digits)
}

/// 切换当前使用的已安装 API 版本，并回填 HDC / Previewer / NDK 路径到工具链。
pub fn set_active_sdk_version(api_version: String) {
    let Some(version) = sdk_installed()
        .into_iter()
        .find(|item| item.api_version.eq_ignore_ascii_case(&api_version))
    else {
        return;
    };
    let services = app_services();
    let root = sdk_root();
    state().update(|s| s.sdk_active_version = Some(version.api_version.clone()));
    persist_sdk_config();
    let mut toolchain = state().with(|s| s.toolchain.clone());
    app_services()
        .project
        .sdk_version_paths(&mut toolchain, &root, &version);
    let _ = services.project.save_toolchain_settings(&toolchain);
    services.device.configure_toolchain(&toolchain);
    let workspace_root = state().with(|s| s.project.root.clone());
    services
        .lsp
        .configure_workspace(&workspace_root, &toolchain);
    state().update(|s| {
        s.toolchain = toolchain.clone();
        s.toolchain_draft = toolchain;
        s.status_message = StatusText::Custom(
            format!(
                "{} {}",
                nsh_core::t!("modals.sdk_activated"),
                version.api_version
            )
            .into(),
        );
    });
    super::settings::sync_sdk();
}

fn api_level(api_version: &str) -> u32 {
    let digits: String = api_version
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().unwrap_or(0)
}

/// 安装完成后刷新工具链（SDK 根目录及当前版本的 hdc/previewer/NDK 路径）并同步 Device/LSP。
fn apply_installed_toolchain(installed: &[SdkInstalledVersion]) {
    let services = app_services();
    let root = sdk_root();
    let active = state()
        .with(|s| s.sdk_active_version.clone())
        .filter(|active| {
            installed
                .iter()
                .any(|version| version.api_version.eq_ignore_ascii_case(active))
        })
        .or_else(|| {
            installed
                .iter()
                .max_by_key(|version| api_level(&version.api_version))
                .map(|version| version.api_version.clone())
        });
    if let Some(active) = active.as_deref() {
        state().update(|s| s.sdk_active_version = Some(active.to_owned()));
        persist_sdk_config();
    }
    let mut toolchain = state().with(|s| s.toolchain.clone());
    if let Some(version) = active.as_deref().and_then(|active| {
        installed
            .iter()
            .find(|version| version.api_version.eq_ignore_ascii_case(active))
    }) {
        app_services()
            .project
            .sdk_version_paths(&mut toolchain, &root, version);
    } else if toolchain.sdk_path.is_none() {
        toolchain.sdk_path = Some(root.display().to_string());
    }
    if let Ok(detected) = services.project.detect_toolchain_settings() {
        if toolchain.sdk_path.is_none() {
            toolchain.sdk_path = detected.sdk_path;
        }
        if toolchain.hdc_path.is_none() {
            toolchain.hdc_path = detected.hdc_path;
        }
        if toolchain.ohpm_path.is_none() {
            toolchain.ohpm_path = detected.ohpm_path;
        }
        if toolchain.hvigorw_path.is_none() {
            toolchain.hvigorw_path = detected.hvigorw_path;
        }
        if toolchain.node_path.is_none() {
            toolchain.node_path = detected.node_path;
        }
        if toolchain.java_home.is_none() {
            toolchain.java_home = detected.java_home;
        }
        if toolchain.ndk_path.is_none() {
            toolchain.ndk_path = detected.ndk_path;
        }
        if toolchain.previewer_path.is_none() {
            toolchain.previewer_path = detected.previewer_path;
        }
    }
    let _ = services.project.save_toolchain_settings(&toolchain);
    services.device.configure_toolchain(&toolchain);
    let workspace_root = state().with(|s| s.project.root.clone());
    services
        .lsp
        .configure_workspace(&workspace_root, &toolchain);
    state().update(|s| {
        s.toolchain = toolchain.clone();
        s.toolchain_draft = toolchain;
    });
    super::settings::sync_sdk();
}

/// 由 UI 定时轮询调用：处理 SDK 后台任务的进度与完成事件。
pub fn poll_sdk_events() {
    let mut events = Vec::new();
    {
        let inbox = rx_slot();
        let mut guard = inbox.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rx) = guard.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(ev) => events.push(ev),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        *guard = None;
                        break;
                    }
                }
            }
        }
    }
    if events.is_empty() {
        return;
    }
    let mut finished: Option<Result<SdkJobDone, String>> = None;
    for event in events {
        match event {
            SdkJobEvent::Progress(p) => {
                state().update(|s| s.sdk_progress = Some(p));
            }
            SdkJobEvent::Done(result) => finished = Some(result),
        }
    }
    if let Some(result) = finished {
        *rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = None;
        match result {
            Ok(SdkJobDone::Fetched(packages)) => {
                state().update(|s| {
                    s.sdk_packages = packages;
                    s.sdk_busy = false;
                    s.sdk_installing = false;
                    s.sdk_progress = None;
                    s.status_message = StatusText::Key("modals.sdk_manifest_updated");
                });
            }
            Ok(SdkJobDone::Installed(installed)) => {
                state().update(|s| {
                    s.sdk_installed = installed;
                    s.sdk_packages = s
                        .sdk_packages
                        .iter()
                        .map(|p| {
                            let target = s
                                .sdk_installed
                                .iter()
                                .any(|v| v.api_version.eq_ignore_ascii_case(&p.api_version));
                            let mut p = p.clone();
                            p.installed = target;
                            p
                        })
                        .collect();
                    s.sdk_busy = false;
                    s.sdk_installing = false;
                    s.sdk_progress = None;
                    s.sdk_selected.clear();
                    s.status_message = StatusText::Key("modals.sdk_install_done");
                });
                apply_installed_toolchain(&sdk_installed());
                check_current_project_sdk();
            }
            Err(err) => {
                state().update(|s| {
                    s.sdk_busy = false;
                    s.sdk_installing = false;
                    s.sdk_progress = None;
                    s.status_message = if sdk_cancelling() {
                        log::debug!("SDK install after cancellation: {err}");
                        StatusText::Key("tasks.cancelled")
                    } else {
                        StatusText::Custom(
                            format!("{}: {err}", nsh_core::t!("modals.sdk_install_failed")).into(),
                        )
                    };
                });
            }
        }
    }
}
