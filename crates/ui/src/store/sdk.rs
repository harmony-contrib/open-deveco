//! SDK Manager 状态仓库：本地版本扫描、在线清单、勾选安装、实时进度与取消、
//! 工程缺失 SDK 提示与安装后工具链联动。

use open_deveco_core::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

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
    Installed(PathBuf, Vec<SdkInstalledVersion>),
}

// Keep feedback in the project that started the task. The ordinary status bar
// is hidden by Settings and is absent on the Welcome screen.
#[derive(Clone, Default)]
struct Manager {
    install_dir: Option<String>,
    message: Option<(StatusText, bool)>,
}

fn manager() -> Signal<Manager> {
    crate::projects::local::<Manager>()
}

pub(crate) fn sdk_message() -> Option<(SharedString, bool)> {
    manager().with(|m| {
        m.message
            .as_ref()
            .map(|(text, error)| (text.resolve(), *error))
    })
}

fn notify(text: StatusText, error: bool) {
    state().update(|s| s.status_message = text.clone());
    manager().update(|m| m.message = Some((text, error)));
}

fn failed(key: &'static str, error: impl std::fmt::Display) {
    notify(
        StatusText::Custom(format!("{}: {error}", nsh_core::t!(key)).into()),
        true,
    );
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
    state().with(|s| s.pref_draft.http_proxy.clone())
}

pub fn set_sdk_proxy_url(url: String) {
    state().update(|s| {
        s.pref_draft.http_proxy = url;
        s.preference_error = None;
    });
}

pub fn sdk_config_changed() -> bool {
    state().with(|s| s.sdk_config_loaded && s.sdk_mirror_url != s.sdk_mirror_saved)
}

fn read_config(force: bool) -> CoreResult<()> {
    if !force && state().with_untracked(|s| s.sdk_config_loaded) {
        return Ok(());
    }
    let config = app_services().sdk.load_sdk_manager_config()?;
    manager().update(|m| m.install_dir = config.install_dir);
    state().update(|s| {
        s.sdk_mirror_saved = config.mirror_url.unwrap_or_default();
        s.sdk_mirror_url.clone_from(&s.sdk_mirror_saved);
        s.sdk_active_version = config.active_version;
        s.sdk_config_loaded = true;
    });
    Ok(())
}

pub(super) fn load_sdk_config(force: bool) {
    if let Err(err) = read_config(force) {
        failed("settings.sdk_config_failed", err);
    }
}

pub(super) fn prepare_sdk_config() -> CoreResult<()> {
    // Network and Toolchains can be applied without ever opening SDK Manager.
    // Read the existing mirror and active version before writing a partial edit.
    read_config(false)
}

pub(super) fn revert_sdk_config() {
    if !sdk_busy() {
        manager().update(|m| m.message = None);
    }
    state().update(|s| {
        s.sdk_mirror_url.clone_from(&s.sdk_mirror_saved);
        s.sdk_config_loaded = false;
    });
}

fn nonempty(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(super) fn commit_sdk_config() -> CoreResult<()> {
    prepare_sdk_config()?;
    let config = SdkManagerConfig {
        install_dir: install_dir(),
        mirror_url: nonempty(sdk_mirror_url()),
        proxy_url: nonempty(sdk_proxy_url()),
        active_version: sdk_active_version(),
    };
    app_services().sdk.save_sdk_manager_config(&config)?;
    manager().update(|m| m.install_dir = config.install_dir);
    state().update(|s| {
        s.sdk_mirror_saved.clone_from(&s.sdk_mirror_url);
    });
    Ok(())
}

pub fn sdk_active_version() -> Option<String> {
    state().with(|s| s.sdk_active_version.clone())
}

fn install_dir() -> Option<String> {
    state().with(|s| {
        if s.toolchain_draft.sdk_path != s.toolchain.sdk_path {
            s.toolchain_draft.sdk_path.clone()
        } else {
            s.toolchain
                .sdk_path
                .clone()
                .or_else(|| manager().with(|m| m.install_dir.clone()))
        }
    })
}

pub fn sdk_root() -> PathBuf {
    install_dir()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// SDK activation is immediate, unlike edits to the mirror and HTTP proxy.
fn persist_activation(root: &std::path::Path, active: Option<String>) -> CoreResult<()> {
    let config = state().with_untracked(|s| SdkManagerConfig {
        install_dir: Some(root.display().to_string()),
        mirror_url: nonempty(s.sdk_mirror_saved.clone()),
        proxy_url: nonempty(s.preferences.http_proxy.clone()),
        active_version: active.clone(),
    });
    app_services().sdk.save_sdk_manager_config(&config)?;
    manager().update(|m| m.install_dir = config.install_dir);
    state().update(|s| s.sdk_active_version = active);
    Ok(())
}

pub fn open_sdk_manager() {
    super::settings::select_settings_page(SettingsPage::Sdk);
}

fn update_installed(s: &mut IdeState, versions: Vec<SdkInstalledVersion>) {
    s.sdk_installed = versions;
    for package in &mut s.sdk_packages {
        package.installed = s.sdk_installed.iter().any(|version| {
            version
                .api_version
                .eq_ignore_ascii_case(&package.api_version)
                && (version.components.contains(&package.component)
                    || (package.component == SdkComponentKind::Bundle
                        && !version.components.is_empty()))
        });
        if !package.installed {
            package.installed_path = None;
            package.disk_size_bytes = 0;
        }
    }
}

pub(crate) fn rescan_sdk_installed() {
    if sdk_busy() {
        return;
    }
    notify(StatusText::Key("modals.sdk_scanned"), false);
    refresh_sdk_installed();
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
                update_installed(s, installed);
                s.sdk_active_version = active;
            });
            check_current_project_sdk();
        }
        Err(CoreError::NotImplemented(_)) => state().update(|s| {
            update_installed(s, Vec::new());
            s.sdk_notice = None;
        }),
        Err(err) => failed("modals.sdk_scan_failed", err),
    }
}

fn spawn_sdk_job(
    installing: bool,
    task: impl FnOnce(mpsc::Sender<SdkJobEvent>, Arc<AtomicBool>) -> Result<SdkJobDone, String>
    + Send
    + 'static,
) {
    let (tx, rx) = mpsc::channel();
    let cancel = new_sdk_task();
    state().update(|s| {
        s.sdk_busy = true;
        s.sdk_installing = installing;
        s.sdk_progress = None;
        s.status_message = StatusText::Key("modals.sdk_busy");
    });
    manager().update(|m| m.message = None);
    if let Err(err) = std::thread::Builder::new().spawn(move || {
        let result = task(tx.clone(), cancel);
        let _ = tx.send(SdkJobEvent::Done(result));
    }) {
        finish_sdk_job(Err(err.to_string()));
        return;
    }

    // The project owner outlives Settings and exists on Welcome as well as
    // in the workspace. A task owns its receiver and its only polling loop.
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            loop {
                if let Some(result) = poll_sdk_events(&rx) {
                    finish_sdk_job(result);
                    return;
                }
                nsh_core::element::timer(Duration::from_millis(40)).await;
            }
        });
    });
}

fn download_settings() -> Option<(Option<String>, Option<String>)> {
    if let Err(err) = prepare_sdk_config() {
        failed("settings.sdk_config_failed", err);
        return None;
    }
    Some((nonempty(sdk_mirror_url()), nonempty(sdk_proxy_url())))
}

pub fn fetch_sdk_packages() {
    if sdk_busy() {
        return;
    }
    let Some((mirror, proxy)) = download_settings() else {
        return;
    };
    let services = app_services();
    let root = sdk_root();
    spawn_sdk_job(false, move |_, _| {
        services
            .sdk
            .list_sdk_packages(&root, mirror.as_deref(), proxy.as_deref())
            .map(SdkJobDone::Fetched)
            .map_err(|err| err.to_string())
    });
}

pub fn toggle_sdk_selected(name: String) {
    if sdk_busy() {
        return;
    }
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
        notify(StatusText::Key("modals.sdk_nothing_to_install"), false);
        return;
    }
    let Some((mirror, proxy)) = download_settings() else {
        return;
    };
    let services = app_services();
    let root = sdk_root();
    spawn_sdk_job(true, move |tx, cancel| {
        services
            .sdk
            .install_sdk_packages(
                &root,
                &packages,
                mirror.as_deref(),
                proxy.as_deref(),
                &|progress| {
                    let _ = tx.send(SdkJobEvent::Progress(progress));
                },
                &|| cancel.load(Ordering::Acquire),
            )
            .map(|installed| SdkJobDone::Installed(root, installed))
            .map_err(|err| err.to_string())
    });
}

pub(crate) fn sdk_installing() -> bool {
    state().with(|s| s.sdk_installing)
}

pub(crate) fn sdk_cancelling() -> bool {
    sdk_installing() && sdk_cancel().load(Ordering::Acquire)
}

pub fn cancel_sdk_task() {
    if !state().with_untracked(|s| s.sdk_installing) || sdk_cancelling() {
        return;
    }
    sdk_cancel().store(true, Ordering::Release);
    if let Err(err) = app_services().sdk.cancel_sdk_task() {
        failed("settings.sdk_cancel_failed", err);
    } else {
        state().update(|s| s.status_message = StatusText::Key("modals.sdk_cancelling"));
    }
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
            notify(
                StatusText::Custom(
                    format!("{} {api_version}", nsh_core::t!("modals.sdk_uninstalled")).into(),
                ),
                false,
            );
            if sdk_active_version().is_some_and(|active| active.eq_ignore_ascii_case(&api_version))
                && let Err(err) = persist_activation(&root, None)
            {
                failed("settings.sdk_config_failed", err);
            }
            refresh_sdk_installed();
        }
        Err(err) => failed("modals.sdk_uninstall_failed", err),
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
    if sdk_busy() {
        return;
    }
    let Some(version) = sdk_installed()
        .into_iter()
        .find(|item| item.api_version.eq_ignore_ascii_case(&api_version))
    else {
        return;
    };
    let root = sdk_root();
    let mut toolchain = state().with_untracked(|s| s.toolchain.clone());
    app_services()
        .project
        .sdk_version_paths(&mut toolchain, &root, &version);
    match apply_activation(&root, Some(version.api_version.clone()), toolchain) {
        Ok(()) => notify(
            StatusText::Custom(
                format!(
                    "{} {}",
                    nsh_core::t!("modals.sdk_activated"),
                    version.api_version
                )
                .into(),
            ),
            false,
        ),
        Err(err) => failed("settings.sdk_config_failed", err),
    }
}

// Only follow a changed tool path where the user is still viewing its saved
// value. This also preserves edits on unrelated Settings pages.
fn merge_paths(draft: &mut ToolchainSettings, saved: &ToolchainSettings, next: &ToolchainSettings) {
    macro_rules! sync {
        ($($field:ident),+) => {
            $(if draft.$field == saved.$field {
                draft.$field.clone_from(&next.$field);
            })+
        }
    }
    sync!(
        sdk_path,
        hdc_path,
        ndk_path,
        previewer_path,
        ohpm_path,
        hvigorw_path,
        node_path,
        java_home
    );
}

fn apply_activation(
    root: &std::path::Path,
    active: Option<String>,
    tools: ToolchainSettings,
) -> CoreResult<()> {
    let services = app_services();
    let saved = state().with_untracked(|s| s.toolchain.clone());
    services.project.save_toolchain_settings(&tools)?;
    if let Err(error) = persist_activation(root, active) {
        if let Err(rollback) = services.project.save_toolchain_settings(&saved) {
            log::error!("Restoring SDK paths after activation failed: {rollback}");
        }
        return Err(error);
    }
    services.device.configure_toolchain(&tools);
    let workspace_root = state().with_untracked(|s| s.project.root.clone());
    services.lsp.configure_workspace(&workspace_root, &tools);
    state().update(|s| {
        merge_paths(&mut s.toolchain_draft, &s.toolchain, &tools);
        s.toolchain = tools;
    });
    super::settings::sync_sdk();
    Ok(())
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
fn apply_installed_toolchain(
    root: &std::path::Path,
    installed: &[SdkInstalledVersion],
) -> CoreResult<()> {
    let services = app_services();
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
    let mut toolchain = state().with(|s| s.toolchain.clone());
    if let Some(version) = active.as_deref().and_then(|active| {
        installed
            .iter()
            .find(|version| version.api_version.eq_ignore_ascii_case(active))
    }) {
        app_services()
            .project
            .sdk_version_paths(&mut toolchain, root, version);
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
    apply_activation(root, active, toolchain)
}

// Drain each burst without rebuilding a package table for every network chunk.
// A receiver closed without Done means the worker exited abnormally.
fn poll_sdk_events(rx: &Receiver<SdkJobEvent>) -> Option<Result<SdkJobDone, String>> {
    let mut progress = None;
    loop {
        match rx.try_recv() {
            Ok(SdkJobEvent::Progress(next)) => progress = Some(next),
            Ok(SdkJobEvent::Done(result)) => return Some(result),
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => {
                return Some(Err(nsh_core::t!("settings.sdk_worker_stopped")));
            }
        }
    }
    if let Some(progress) = progress {
        state().update(|s| s.sdk_progress = Some(progress));
    }
    None
}

fn finish_sdk_job(result: Result<SdkJobDone, String>) {
    let installing = sdk_installing();
    let cancelling = sdk_cancelling();
    state().update(|s| {
        s.sdk_busy = false;
        s.sdk_installing = false;
        s.sdk_progress = None;
    });
    match result {
        Ok(SdkJobDone::Fetched(packages)) => {
            state().update(|s| {
                s.sdk_selected
                    .retain(|name| packages.iter().any(|p| &p.name == name));
                s.sdk_packages = packages;
            });
            notify(StatusText::Key("modals.sdk_manifest_updated"), false);
        }
        Ok(SdkJobDone::Installed(root, installed)) => {
            state().update(|s| {
                update_installed(s, installed);
                s.sdk_selected.clear();
            });
            match apply_installed_toolchain(&root, &sdk_installed()) {
                Ok(()) => notify(StatusText::Key("modals.sdk_install_done"), false),
                Err(error) => failed("settings.sdk_config_failed", error),
            }
            check_current_project_sdk();
        }
        Err(error) if cancelling => {
            log::debug!("SDK install after cancellation: {error}");
            notify(StatusText::Key("tasks.cancelled"), false);
            refresh_sdk_installed();
        }
        Err(error) if installing => failed("modals.sdk_install_failed", error),
        Err(error) => failed("settings.sdk_manifest_failed", error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn Disconnect() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        state().update(|s| {
            s.sdk_busy = true;
            s.sdk_installing = true;
        });
        let (tx, rx) = mpsc::channel();
        drop(tx);
        finish_sdk_job(poll_sdk_events(&rx).expect("a closed receiver is terminal"));
        view()
            .flex_col()
            .child(text(|| {
                format!("Busy {} Installing {}", sdk_busy(), sdk_installing())
            }))
            .child(text(|| {
                sdk_message()
                    .map(|(message, _)| message)
                    .unwrap_or_default()
            }))
    }

    #[test]
    fn worker_exit_without_completion_releases_all_sdk_actions() -> Result<(), String> {
        let cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Disconnect>());
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("Busy false Installing false")?;
        app.wait_for("SDK component install failed: The SDK worker stopped unexpectedly")
    }

    #[test]
    fn activation_only_updates_tool_paths_without_pending_edits() {
        let saved = ToolchainSettings {
            node_path: Some("node".into()),
            ..Default::default()
        };
        let next = ToolchainSettings {
            node_path: Some("detected".into()),
            sdk_path: Some("sdk".into()),
            hdc_path: Some("sdk/hdc".into()),
            ..Default::default()
        };
        let mut draft = ToolchainSettings {
            node_path: None,
            hdc_path: Some("mine/hdc".into()),
            disable_build_cache: true,
            ..Default::default()
        };
        merge_paths(&mut draft, &saved, &next);
        assert_eq!(draft.sdk_path.as_deref(), Some("sdk"));
        assert_eq!(draft.node_path, None);
        assert_eq!(draft.hdc_path.as_deref(), Some("mine/hdc"));
        assert!(draft.disable_build_cache);
    }
}
