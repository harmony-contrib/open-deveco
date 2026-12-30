//! SDK Manager 状态仓库：本地版本扫描、在线清单、勾选安装、实时进度与取消、
//! 工程缺失 SDK 提示与安装后工具链联动。

use open_deveco_core::*;
use std::path::{Path, PathBuf};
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
    Fetched(Catalog, Vec<SdkPackageInfo>),
    Installed(SdkPlan, Vec<SdkInstalledVersion>),
}

// Keep feedback in the project that started the task. The ordinary status bar
// is hidden by Settings and is absent on the Welcome screen.
#[derive(Clone, Default)]
struct Manager {
    install_dir: Option<String>,
    // Distinguish an explicit clear from an unset toolchain inheriting
    // the SDK Manager's saved install directory.
    cleared: bool,
    inventory_root: Option<PathBuf>,
    catalog: Option<Catalog>,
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

pub(crate) fn clear_sdk_message() {
    manager().update(|m| m.message = None);
}

#[cfg(test)]
pub(crate) fn sync_test_sdk_toolchain(toolchain: ToolchainSettings) {
    state().update(|s| {
        s.toolchain = toolchain.clone();
        s.toolchain_persisted = toolchain.clone();
        s.toolchain_base = toolchain.clone();
        s.toolchain_draft = toolchain;
    });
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

/// Package rows are valid only at the location and mirror used to fetch
/// them. A changed HTTP proxy affects future connections, not row identities.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Catalog {
    root: PathBuf,
    mirror: Option<String>,
}

impl Catalog {
    fn current() -> Self {
        Self {
            root: sdk_root(),
            mirror: nonempty(sdk_mirror_url()),
        }
    }
}

pub fn sdk_packages() -> Vec<SdkPackageInfo> {
    let current = Catalog::current();
    if manager().with(|m| m.catalog.as_ref() == Some(&current)) {
        state().with(|s| s.sdk_packages.clone())
    } else {
        Vec::new()
    }
}

pub fn sdk_installed() -> Vec<SdkInstalledVersion> {
    let root = sdk_root();
    if manager().with(|m| m.inventory_root.as_ref() == Some(&root)) {
        state().with(|s| s.sdk_installed.clone())
    } else {
        Vec::new()
    }
}

fn selection_id(p: &SdkPackageInfo) -> String {
    format!(
        "{}:{}:{}:{}:{}",
        p.api_version,
        p.component.id(),
        p.platform,
        p.version,
        p.name
    )
}

pub fn sdk_is_selected(package: &SdkPackageInfo) -> bool {
    let id = selection_id(package);
    state().with(|s| s.sdk_selected.contains(&id))
}

pub(crate) fn sdk_harmony(version: &SdkInstalledVersion) -> bool {
    for part in version.root.iter().rev().filter_map(|p| p.to_str()) {
        if part.eq_ignore_ascii_case("openharmony") {
            return false;
        }
        if part.eq_ignore_ascii_case("hms") || part.eq_ignore_ascii_case("harmonyos") {
            return true;
        }
    }
    false
}

pub(crate) fn sdk_api(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let value = raw.strip_prefix("API").unwrap_or(raw);
    if value.starts_with('0') || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let level = value.parse::<u32>().ok()?;
    Some(format!("API{level}"))
}

pub(crate) fn sdk_root_ready() -> bool {
    install_dir().is_some_and(|raw| {
        let path = Path::new(&raw);
        path.is_absolute()
            && path.file_name().is_some()
            && !path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
    })
}

fn is_managed(root: &Path, version: &SdkInstalledVersion) -> bool {
    !sdk_harmony(version)
        && sdk_api(&version.api_version).as_deref() == Some(version.api_version.as_str())
        && version.root == root.join(&version.api_version)
}

pub(crate) fn sdk_managed(version: &SdkInstalledVersion) -> bool {
    sdk_root_ready() && is_managed(&sdk_root(), version)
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

pub(super) fn sdk_location_changed() -> bool {
    manager().with(|m| m.cleared)
        || state().with(|s| s.toolchain_draft.sdk_path != s.toolchain.sdk_path)
}

pub(super) fn edit_location(value: String) {
    let path = (!value.trim().is_empty()).then_some(value);
    manager().update(|m| m.cleared = path.is_none() && m.install_dir.is_some());
    state().update(|s| s.toolchain_draft.sdk_path = path);
}

pub fn sdk_config_changed() -> bool {
    sdk_location_changed()
        || state().with(|s| s.sdk_config_loaded && s.sdk_mirror_url != s.sdk_mirror_saved)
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
    manager().update(|m| m.cleared = false);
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
        active_version: sdk_active_version().filter(|api| {
            !sdk_location_changed()
                || sdk_installed()
                    .iter()
                    .any(|item| !sdk_harmony(item) && item.api_version.eq_ignore_ascii_case(api))
        }),
    };
    app_services().sdk.save_sdk_manager_config(&config)?;
    manager().update(|m| {
        m.install_dir = config.install_dir;
        m.cleared = false;
    });
    state().update(|s| {
        s.sdk_mirror_saved.clone_from(&s.sdk_mirror_url);
        s.sdk_active_version = config.active_version;
    });
    Ok(())
}

pub fn sdk_active_version() -> Option<String> {
    state().with(|s| s.sdk_active_version.clone())
}

/// The search index follows saved SDK settings. A draft location may refer
/// to a different installation with its own active version.
pub(super) fn reference_sdk() -> (Option<PathBuf>, Option<u32>) {
    let saved = manager().with(|m| m.install_dir.as_deref().map(PathBuf::from));
    state().with(|s| {
        let root = s
            .toolchain
            .sdk_path
            .as_deref()
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| saved.clone());
        let product = &configurations::active(s).product_name;
        let parse = |value: &str| {
            let value = value.trim();
            let value = value.strip_prefix("API").unwrap_or(value).trim();
            ProjectSdkVersion::parse_api(value).filter(|api| *api > 0)
        };
        let api = s
            .project
            .products
            .iter()
            .find(|p| &p.name == product)
            .or_else(|| s.project.products.first())
            .and_then(|p| p.compile_sdk_version.as_deref())
            .and_then(parse)
            .or_else(|| {
                if root.is_some() && root == saved {
                    s.sdk_active_version.as_deref().and_then(parse)
                } else {
                    None
                }
            });
        (root, api)
    })
}

fn install_dir() -> Option<String> {
    if manager().with(|m| m.cleared) {
        return None;
    }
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
    manager().update(|m| {
        m.install_dir = config.install_dir;
        m.cleared = false;
    });
    state().update(|s| s.sdk_active_version = active);
    Ok(())
}

pub fn open_sdk_manager() {
    super::settings::select_settings_page(SettingsPage::Sdk);
}

fn same_api(a: &SdkPackageInfo, b: &SdkPackageInfo) -> bool {
    a.api_version.eq_ignore_ascii_case(&b.api_version)
}

fn update_installed(
    s: &mut IdeState,
    versions: Vec<SdkInstalledVersion>,
    installed: &[SdkPackageInfo],
) {
    s.sdk_installed = versions;
    for package in &mut s.sdk_packages {
        let present = s.sdk_installed.iter().find(|version| {
            !sdk_harmony(version)
                && version
                    .api_version
                    .eq_ignore_ascii_case(&package.api_version)
                && (version.components.contains(&package.component)
                    || (package.component == SdkComponentKind::Bundle
                        && !version.components.is_empty()))
        });
        if let Some(version) = present {
            let applied = installed.iter().find(|entry| {
                same_api(entry, package)
                    && (entry.component == package.component
                        || entry.component == SdkComponentKind::Bundle)
            });
            if package.component != SdkComponentKind::Bundle
                || package.installed
                || applied.is_some()
            {
                package.installed = true;
                if let Some(entry) = applied {
                    if entry.component == package.component {
                        package.installed_version = Some(entry.version.clone());
                    }
                    package.update_available = false;
                }
                package
                    .installed_path
                    .get_or_insert_with(|| version.root.clone());
            }
        } else {
            package.installed = false;
            package.installed_version = None;
            package.update_available = false;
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
    if !sdk_root_ready() {
        manager().update(|m| m.inventory_root = None);
        check_current_project_sdk();
        return;
    }
    let services = app_services();
    let root = sdk_root();
    match services.sdk.scan_installed_versions(&root) {
        Ok(installed) => {
            let active = state().with(|s| s.sdk_active_version.clone());
            let active = active.filter(|version| {
                installed.iter().any(|item| {
                    !sdk_harmony(item) && item.api_version.eq_ignore_ascii_case(version)
                })
            });
            manager().update(|m| m.inventory_root = Some(root));
            state().update(|s| {
                update_installed(s, installed, &[]);
                if s.toolchain_draft.sdk_path == s.toolchain.sdk_path {
                    s.sdk_active_version = active;
                }
            });
            check_current_project_sdk();
        }
        Err(CoreError::NotImplemented(_)) => state().update(|s| {
            update_installed(s, Vec::new(), &[]);
            s.sdk_notice = None;
        }),
        Err(err) => failed("modals.sdk_scan_failed", err),
    }
}

/// Non-blocking variant of [`refresh_sdk_installed`] for project-load flows so
/// scanning large SDK directories never freezes the UI thread.
pub(crate) fn refresh_sdk_installed_async() {
    if crate::companion::supported() || sdk_busy() {
        return;
    }
    if !sdk_root_ready() {
        manager().update(|m| m.inventory_root = None);
        check_current_project_sdk();
        return;
    }
    let services = app_services();
    let root = sdk_root();
    let scan_root = root.clone();
    crate::plugins::background_task(
        move |_| match services.sdk.scan_installed_versions(&scan_root) {
            Ok(installed) => Ok(Some(installed)),
            Err(CoreError::NotImplemented(_)) => Ok(None),
            Err(err) => Err(err.to_string()),
        },
        move |result| {
            if sdk_root() != root {
                return;
            }
            match result {
                Ok(Some(installed)) => {
                    let active = state().with_untracked(|s| s.sdk_active_version.clone());
                    let active = active.filter(|version| {
                        installed.iter().any(|item| {
                            !sdk_harmony(item) && item.api_version.eq_ignore_ascii_case(version)
                        })
                    });
                    manager().update(|m| m.inventory_root = Some(root));
                    state().update(|s| {
                        update_installed(s, installed, &[]);
                        if s.toolchain_draft.sdk_path == s.toolchain.sdk_path {
                            s.sdk_active_version = active;
                        }
                    });
                    check_current_project_sdk();
                }
                Ok(None) => state().update(|s| {
                    update_installed(s, Vec::new(), &[]);
                    s.sdk_notice = None;
                }),
                Err(err) => failed("modals.sdk_scan_failed", CoreError::ProcessFailed(err)),
            }
        },
    );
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
            .map(|packages| SdkJobDone::Fetched(Catalog { root, mirror }, packages))
            .map_err(|err| err.to_string())
    });
}

pub(crate) fn sdk_installable(p: &SdkPackageInfo) -> bool {
    (!p.installed || p.update_available)
        && sdk_api(&p.api_version).as_deref() == Some(p.api_version.as_str())
}

fn conflicts(a: &SdkPackageInfo, b: &SdkPackageInfo) -> bool {
    same_api(a, b)
        && (a.component == b.component
            || a.component == SdkComponentKind::Bundle
            || b.component == SdkComponentKind::Bundle)
}

/// One install unit per destination. A full archive and a component
/// archive for the same API must not replace each other's files.
fn select_packages(
    catalog: &[SdkPackageInfo],
    selected: &mut Vec<String>,
    packages: &[SdkPackageInfo],
    on: bool,
) {
    for package in packages {
        if !sdk_installable(package) || !catalog.contains(package) {
            continue;
        }
        let id = selection_id(package);
        selected.retain(|old| {
            if *old == id {
                return false;
            }
            !on || !catalog
                .iter()
                .any(|p| selection_id(p) == *old && conflicts(p, package))
        });
        if on {
            selected.push(id);
        }
    }
}

pub(crate) fn select_sdk_packages(packages: &[SdkPackageInfo], on: bool) {
    if sdk_busy() {
        return;
    }
    let catalog = sdk_packages();
    state().update(|s| select_packages(&catalog, &mut s.sdk_selected, packages, on));
}

pub(crate) fn sdk_tools(package: &SdkPackageInfo) -> bool {
    matches!(
        package.component,
        SdkComponentKind::Toolchains | SdkComponentKind::Previewer
    )
}

pub(crate) fn sdk_defaults(packages: &[SdkPackageInfo]) -> Vec<SdkPackageInfo> {
    let mut out = Vec::new();
    for p in packages.iter().filter(|p| sdk_installable(p)) {
        if p.component == SdkComponentKind::Bundle {
            out.retain(|other| !same_api(other, p));
        }
        if !out.iter().any(|other| conflicts(other, p)) {
            out.push(p.clone());
        }
    }
    out
}

#[derive(Clone, PartialEq)]
pub(crate) struct SdkPlan {
    pub root: PathBuf,
    pub packages: Vec<SdkPackageInfo>,
    pub archive: Option<PathBuf>,
    mirror: Option<String>,
}

pub(crate) fn sdk_install_plan(tools: bool) -> Option<SdkPlan> {
    if sdk_busy() || !sdk_root_ready() {
        return None;
    }
    let mut packages = sdk_packages();
    let selected: Vec<_> = packages
        .iter()
        .filter(|p| sdk_installable(p) && sdk_is_selected(p))
        .cloned()
        .collect();
    let packages = if selected.is_empty() {
        packages.retain(|p| sdk_tools(p) == tools);
        sdk_defaults(&packages)
    } else {
        selected
    };
    (!packages.is_empty()).then(|| SdkPlan {
        root: sdk_root(),
        packages,
        archive: None,
        mirror: nonempty(sdk_mirror_url()),
    })
}

/// Inspect and hash a local archive off the UI thread. Nothing is installed
/// until this specific package has been reviewed and its license accepted.
pub(crate) async fn sdk_offline_plan(
    archive: PathBuf,
    api: String,
    component: SdkComponentKind,
) -> Result<SdkPlan, String> {
    if !sdk_root_ready() || sdk_busy() {
        return Err(nsh_core::t!("settings.sdk_location_required"));
    }
    let api = sdk_api(&api).ok_or_else(|| nsh_core::t!("settings.sdk_invalid_api"))?;
    let root = sdk_root();
    let file = archive.clone();
    let sdk = app_services().sdk;
    let expected = api.clone();
    let package = blocking(move || sdk.offline_sdk_package(&file, &api, component))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    if root != sdk_root() || package.api_version != expected || package.component != component {
        return Err(nsh_core::t!("settings.sdk_plan_changed"));
    }
    Ok(SdkPlan {
        root,
        packages: vec![package],
        archive: Some(archive),
        mirror: None,
    })
}

pub(crate) fn install_sdk_plan(plan: SdkPlan) {
    if sdk_busy() {
        return;
    }
    if !sdk_root_ready()
        || plan.root != sdk_root()
        || plan.packages.is_empty()
        || (plan.archive.is_none()
            && (plan.mirror != nonempty(sdk_mirror_url())
                || !plan
                    .packages
                    .iter()
                    .all(|p| sdk_installable(p) && sdk_packages().contains(p))))
    {
        notify(StatusText::Key("settings.sdk_plan_changed"), true);
        return;
    }
    let proxy = if plan.archive.is_some() {
        None
    } else {
        nonempty(sdk_proxy_url())
    };
    let services = app_services();
    spawn_sdk_job(true, move |tx, cancel| {
        services
            .sdk
            .install_sdk_packages(
                &plan.root,
                &plan.packages,
                plan.mirror.as_deref(),
                proxy.as_deref(),
                &|progress| {
                    let _ = tx.send(SdkJobEvent::Progress(progress));
                },
                &|| cancel.load(Ordering::Acquire),
            )
            .map(|installed| SdkJobDone::Installed(plan, installed))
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
pub fn uninstall_sdk_version(version: SdkInstalledVersion) {
    if sdk_busy() || !sdk_managed(&version) || !sdk_installed().contains(&version) {
        return;
    }
    let api_version = version.api_version;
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
pub fn set_active_sdk_version(version: SdkInstalledVersion) {
    if sdk_busy() || sdk_harmony(&version) || !sdk_installed().contains(&version) {
        return;
    }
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

fn apply_activation(
    root: &std::path::Path,
    active: Option<String>,
    tools: ToolchainSettings,
) -> CoreResult<()> {
    let services = app_services();
    let saved_persisted = state().with_untracked(|s| s.toolchain_persisted.clone());
    services.project.save_toolchain_settings(&tools)?;
    if let Err(error) = persist_activation(root, active) {
        if let Err(rollback) = services.project.save_toolchain_settings(&saved_persisted) {
            log::error!("Restoring SDK paths after activation failed: {rollback}");
            return Err(CoreError::Internal(format!(
                "{error} ({}: {rollback})",
                nsh_core::t!("settings.sdk_rollback_failed")
            )));
        }
        return Err(error);
    }
    let persisted = services.project.normalize_toolchain_settings(tools.clone());
    services.device.configure_toolchain(&tools);
    let workspace_root = state().with_untracked(|s| s.project.root.clone());
    services.lsp.configure_workspace(&workspace_root, &tools);
    state().update(|s| {
        let _ =
            super::settings::merge_toolchain(&mut s.toolchain_draft, &mut s.toolchain_base, &tools);
        s.toolchain = tools;
        s.toolchain_persisted = persisted;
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
    let installed: Vec<_> = installed.iter().filter(|item| !sdk_harmony(item)).collect();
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
        Ok(SdkJobDone::Fetched(catalog, packages)) => {
            if catalog != Catalog::current() {
                notify(StatusText::Key("settings.sdk_plan_changed"), true);
                return;
            }
            let changed = manager().with_untracked(|m| m.catalog.as_ref() != Some(&catalog));
            manager().update(|m| m.catalog = Some(catalog));
            state().update(|s| {
                s.sdk_selected.retain(|id| {
                    !changed
                        && packages
                            .iter()
                            .any(|p| sdk_installable(p) && selection_id(p) == *id)
                });
                s.sdk_packages = packages;
            });
            notify(StatusText::Key("modals.sdk_manifest_updated"), false);
        }
        Ok(SdkJobDone::Installed(plan, installed)) => {
            let root = plan.root;
            if cancelling || root != sdk_root() {
                refresh_sdk_installed();
                if cancelling {
                    notify(StatusText::Key("tasks.cancelled"), false);
                } else {
                    notify(StatusText::Key("settings.sdk_plan_changed"), true);
                }
                return;
            }
            manager().update(|m| m.inventory_root = Some(root.clone()));
            state().update(|s| {
                update_installed(s, installed, &plan.packages);
                if plan.archive.is_none() {
                    s.sdk_selected.clear();
                }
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
    fn ReferenceSdkHarness() -> impl IntoElement {
        crate::projects::test_scope();
        manager().update(|m| m.install_dir = Some("saved".into()));
        state().update(|s| {
            s.toolchain.sdk_path = Some("saved".into());
            s.toolchain_draft.sdk_path = Some("not-applied".into());
            s.sdk_active_version = Some("API18".into());
            s.project.products = vec![
                ProductInfo {
                    name: "default".into(),
                    compile_sdk_version: Some("API 12".into()),
                    ..Default::default()
                },
                ProductInfo {
                    name: "release".into(),
                    compile_sdk_version: Some("6.0.0(20)".into()),
                    ..Default::default()
                },
            ];
            s.profiles.items[s.profiles.active].product_name = "release".into();
        });
        assert_eq!(reference_sdk(), (Some("saved".into()), Some(20)));
        state().update(|s| s.project.products[1].compile_sdk_version = Some("7.0.0".into()));
        assert_eq!(reference_sdk(), (Some("saved".into()), Some(18)));
        state().update(|s| s.toolchain.sdk_path = Some("other".into()));
        assert_eq!(reference_sdk(), (Some("other".into()), None));
        text("SDK selection")
    }

    #[test]
    fn reference_uses_the_selected_product_and_saved_sdk_only() -> Result<(), String> {
        let cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReferenceSdkHarness>());
        nsh_testing::Headless::start(cfg)
            .unwrap()
            .wait_for("SDK selection")
    }

    #[test]
    fn only_direct_managed_api_directories_offer_removal() {
        let root = Path::new("sdk");
        let version = |path: &str| SdkInstalledVersion {
            root: root.join(path),
            api_version: "API14".into(),
            components: vec![SdkComponentKind::Ets],
            disk_size_bytes: 0,
        };
        assert!(is_managed(root, &version("API14")));
        for path in [
            "14",
            "default/openharmony",
            "openharmony/14",
            "14/openharmony",
            "API14/openharmony",
        ] {
            assert!(!sdk_harmony(&version(path)));
            assert!(!is_managed(root, &version(path)));
        }
        for path in ["default/hms", "hms/14", "API14/hms", "HarmonyOS/API14"] {
            assert!(sdk_harmony(&version(path)));
            assert!(!is_managed(root, &version(path)));
        }
        for raw in [
            "0",
            "API00",
            "API",
            "API-2",
            "1/2",
            "../14",
            "+14",
            "999999999999999",
        ] {
            assert_eq!(sdk_api(raw), None);
        }
        assert_eq!(sdk_api("14").as_deref(), Some("API14"));
        assert_eq!(sdk_api(" API14 ").as_deref(), Some("API14"));
    }

    #[test]
    fn package_selection_is_exclusive_per_destination_and_supports_updates() {
        let package = |api: &str, component: SdkComponentKind| SdkPackageInfo {
            api_version: api.into(),
            component,
            name: format!("{}.zip", component.id()),
            version: "5.0.2.1".into(),
            platform: "linux".into(),
            size_bytes: 100,
            sha256: "0".repeat(64),
            url: "https://example.invalid/file.zip".into(),
            installed: false,
            installed_version: None,
            update_available: false,
            installed_path: None,
            disk_size_bytes: 0,
        };
        let ets = package("API14", SdkComponentKind::Ets);
        let bundle = package("API14", SdkComponentKind::Bundle);
        let mut tools = package("API14", SdkComponentKind::Toolchains);
        tools.installed = true;
        tools.installed_version = Some("5.0.2.0".into());
        assert!(!sdk_installable(&tools));
        tools.update_available = true;
        assert!(sdk_installable(&tools));
        assert!(sdk_tools(&tools));
        let other = package("API15", SdkComponentKind::Ets);
        let catalog = vec![ets.clone(), bundle.clone(), tools.clone(), other.clone()];
        assert_eq!(sdk_defaults(&catalog), vec![bundle.clone(), other.clone()]);
        let mut selected = Vec::new();
        select_packages(&catalog, &mut selected, &catalog[2..], true);
        select_packages(&catalog, &mut selected, &catalog[..1], true);
        assert_eq!(
            selected,
            vec![
                selection_id(&tools),
                selection_id(&other),
                selection_id(&ets)
            ]
        );
        select_packages(&catalog, &mut selected, &catalog[1..2], true);
        assert_eq!(selected, vec![selection_id(&other), selection_id(&bundle)]);
        select_packages(&catalog, &mut selected, &catalog[2..3], true);
        assert_eq!(selected, vec![selection_id(&other), selection_id(&tools)]);
        select_packages(&catalog, &mut selected, &catalog[2..3], false);
        assert_eq!(selected, vec![selection_id(&other)]);
    }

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
        let mut base = saved.clone();
        let conflicts = crate::store::merge_toolchain(&mut draft, &mut base, &next);
        assert_eq!(
            conflicts,
            vec![
                crate::store::ToolchainField::HdcPath,
                crate::store::ToolchainField::NodePath,
            ]
        );
        assert_eq!(draft.sdk_path.as_deref(), Some("sdk"));
        assert_eq!(draft.node_path, None);
        assert_eq!(draft.hdc_path.as_deref(), Some("mine/hdc"));
        assert!(draft.disable_build_cache);
    }

    #[test]
    fn set_active_sdk_version_rolls_back_persisted_toolchain_and_isolates_downstream()
    -> Result<(), String> {
        type ToolchainHook = std::sync::Mutex<Option<String>>;
        type ToolchainCallLog = std::sync::Mutex<Vec<ToolchainSettings>>;
        type LspCallLog = std::sync::Mutex<Vec<(PathBuf, ToolchainSettings)>>;

        struct MockAtomicServices {
            fallback: Arc<dyn ProjectService>,
            installed: Vec<SdkInstalledVersion>,
            persisted_toolchain: std::sync::Mutex<ToolchainSettings>,
            save_toolchain_calls: ToolchainCallLog,
            fail_save_toolchain: ToolchainHook,
            fail_save_toolchain_on_match: ToolchainHook,
            config: std::sync::Mutex<SdkManagerConfig>,
            fail_save_config: ToolchainHook,
            device_calls: ToolchainCallLog,
            lsp_calls: LspCallLog,
        }

        impl ProjectService for MockAtomicServices {
            fn name(&self) -> &'static str {
                "mock-atomic-project"
            }
            fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
                self.fallback.detect_project(root)
            }
            fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
                self.fallback.list_recent_projects()
            }
            fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()> {
                self.fallback.save_recent_project(project)
            }
            fn list_project_files(&self, root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
                self.fallback.list_project_files(root)
            }
            fn read_project_file(&self, file_path: &Path) -> CoreResult<String> {
                self.fallback.read_project_file(file_path)
            }
            fn write_project_file(&self, file_path: &Path, content: &str) -> CoreResult<()> {
                self.fallback.write_project_file(file_path, content)
            }
            fn rename_project_file(&self, old_path: &Path, new_path: &Path) -> CoreResult<()> {
                self.fallback.rename_project_file(old_path, new_path)
            }
            fn create_project_entry(
                &self,
                workspace_root: &Path,
                relative_path: &Path,
                is_dir: bool,
            ) -> CoreResult<()> {
                self.fallback
                    .create_project_entry(workspace_root, relative_path, is_dir)
            }
            fn delete_project_entry(
                &self,
                workspace_root: &Path,
                relative_path: &Path,
            ) -> CoreResult<()> {
                self.fallback
                    .delete_project_entry(workspace_root, relative_path)
            }
            fn index_resources(&self, root: &Path) -> CoreResult<Vec<ResourceEntry>> {
                self.fallback.index_resources(root)
            }
            fn extract_outline(
                &self,
                file_path: &Path,
                content: &str,
            ) -> CoreResult<Vec<OutlineSymbol>> {
                self.fallback.extract_outline(file_path, content)
            }
            fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
                Ok(self.persisted_toolchain.lock().unwrap().clone())
            }
            fn save_toolchain_settings(&self, settings: &ToolchainSettings) -> CoreResult<()> {
                self.save_toolchain_calls
                    .lock()
                    .unwrap()
                    .push(settings.clone());
                if let Some(msg) = self.fail_save_toolchain.lock().unwrap().clone() {
                    return Err(CoreError::Internal(msg));
                }
                if let Some(needle) = self.fail_save_toolchain_on_match.lock().unwrap().clone()
                    && settings
                        .hdc_path
                        .as_deref()
                        .is_some_and(|path| path.contains(&needle))
                {
                    return Err(CoreError::Internal("rollback write rejected".into()));
                }
                *self.persisted_toolchain.lock().unwrap() = settings.clone();
                Ok(())
            }
            fn load_ui_locale(&self) -> CoreResult<Option<String>> {
                self.fallback.load_ui_locale()
            }
            fn save_ui_locale(&self, locale: Option<&str>) -> CoreResult<()> {
                self.fallback.save_ui_locale(locale)
            }
            fn load_log_level(&self) -> CoreResult<Option<String>> {
                self.fallback.load_log_level()
            }
            fn save_log_level(&self, level: LogRecordLevel) -> CoreResult<()> {
                self.fallback.save_log_level(level)
            }
            fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
                Ok(ToolchainSettings::default())
            }
            fn watch_workspace(&self, root: &Path) -> CoreResult<()> {
                self.fallback.watch_workspace(root)
            }
            fn take_workspace_changed(&self) -> bool {
                self.fallback.take_workspace_changed()
            }
            fn resolve_resource(
                &self,
                workspace_root: &Path,
                resource_expr: &str,
            ) -> CoreResult<Option<String>> {
                self.fallback
                    .resolve_resource(workspace_root, resource_expr)
            }
            fn sdk_version_paths(
                &self,
                tools: &mut ToolchainSettings,
                root: &Path,
                version: &SdkInstalledVersion,
            ) {
                tools.sdk_path = Some(root.display().to_string());
                tools.hdc_path = Some(
                    root.join(&version.api_version)
                        .join("toolchains")
                        .join("hdc")
                        .display()
                        .to_string(),
                );
            }
        }

        impl SdkService for MockAtomicServices {
            fn name(&self) -> &'static str {
                "mock-atomic-sdk"
            }
            fn scan_installed_versions(
                &self,
                _sdk_root: &Path,
            ) -> CoreResult<Vec<SdkInstalledVersion>> {
                Ok(self.installed.clone())
            }
            fn list_sdk_packages(
                &self,
                _sdk_root: &Path,
                _mirror_url: Option<&str>,
                _proxy_url: Option<&str>,
            ) -> CoreResult<Vec<SdkPackageInfo>> {
                Ok(Vec::new())
            }
            fn install_sdk_packages(
                &self,
                _sdk_root: &Path,
                _packages: &[SdkPackageInfo],
                _mirror_url: Option<&str>,
                _proxy_url: Option<&str>,
                _progress: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
                _cancelled: &(dyn Fn() -> bool + Send + Sync),
            ) -> CoreResult<Vec<SdkInstalledVersion>> {
                Ok(self.installed.clone())
            }
            fn uninstall_sdk_package(
                &self,
                _sdk_root: &Path,
                _api_version: &str,
                _component: Option<&str>,
            ) -> CoreResult<()> {
                Ok(())
            }
            fn load_sdk_manager_config(&self) -> CoreResult<SdkManagerConfig> {
                Ok(self.config.lock().unwrap().clone())
            }
            fn save_sdk_manager_config(&self, config: &SdkManagerConfig) -> CoreResult<()> {
                if let Some(msg) = self.fail_save_config.lock().unwrap().clone() {
                    return Err(CoreError::Internal(msg));
                }
                *self.config.lock().unwrap() = config.clone();
                Ok(())
            }
        }

        impl DeviceService for MockAtomicServices {
            fn name(&self) -> &'static str {
                "mock-atomic-device"
            }
            fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
                Ok(Vec::new())
            }
            fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn configure_toolchain(&self, toolchain: &ToolchainSettings) {
                self.device_calls.lock().unwrap().push(toolchain.clone());
            }
        }

        impl LspService for MockAtomicServices {
            fn name(&self) -> &'static str {
                "mock-atomic-lsp"
            }
            fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
                Ok(())
            }
            fn format_document(&self, _: &Path, content: &str) -> CoreResult<String> {
                Ok(content.to_string())
            }
            fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
                Ok(Vec::new())
            }
            fn configure_workspace(&self, workspace_root: &Path, toolchain: &ToolchainSettings) {
                self.lsp_calls
                    .lock()
                    .unwrap()
                    .push((workspace_root.to_path_buf(), toolchain.clone()));
            }
        }

        struct RestoreServices(AppServices);
        impl Drop for RestoreServices {
            fn drop(&mut self) {
                crate::services::set_app_services(self.0.clone());
            }
        }

        let sdk_root = std::env::temp_dir().join("atomic-sdk");
        let api14 = SdkInstalledVersion {
            api_version: "API14".into(),
            root: sdk_root.join("API14"),
            components: vec![SdkComponentKind::Ets, SdkComponentKind::Toolchains],
            disk_size_bytes: 120,
        };
        let api15 = SdkInstalledVersion {
            api_version: "API15".into(),
            root: sdk_root.join("API15"),
            components: vec![SdkComponentKind::Ets, SdkComponentKind::Toolchains],
            disk_size_bytes: 150,
        };
        let api14_persisted = ToolchainSettings {
            sdk_path: Some(sdk_root.display().to_string()),
            hdc_path: Some(
                sdk_root
                    .join("API14")
                    .join("toolchains")
                    .join("hdc")
                    .display()
                    .to_string(),
            ),
            ..Default::default()
        };

        let base = crate::services::test_services();
        let mock = Arc::new(MockAtomicServices {
            fallback: base.project.clone(),
            installed: vec![api14.clone(), api15.clone()],
            persisted_toolchain: std::sync::Mutex::new(api14_persisted.clone()),
            save_toolchain_calls: std::sync::Mutex::new(Vec::new()),
            fail_save_toolchain: std::sync::Mutex::new(None),
            fail_save_toolchain_on_match: std::sync::Mutex::new(None),
            config: std::sync::Mutex::new(SdkManagerConfig {
                install_dir: Some(sdk_root.display().to_string()),
                active_version: Some("API14".into()),
                ..Default::default()
            }),
            fail_save_config: std::sync::Mutex::new(None),
            device_calls: std::sync::Mutex::new(Vec::new()),
            lsp_calls: std::sync::Mutex::new(Vec::new()),
        });

        let previous = crate::services::default_services();
        let _restore = RestoreServices(previous);
        crate::services::set_app_services(AppServices {
            project: mock.clone(),
            sdk: mock.clone(),
            device: mock.clone(),
            lsp: mock.clone(),
            ..base
        });

        static PHASE_MOCK: std::sync::Mutex<Option<Arc<MockAtomicServices>>> =
            std::sync::Mutex::new(None);
        *PHASE_MOCK.lock().unwrap() = Some(mock);

        #[component]
        fn AtomicScenarioRunner() -> impl IntoElement {
            crate::i18n::init_i18n(crate::LanguageOption::En);
            let services = PHASE_MOCK.lock().unwrap().clone().unwrap();
            let root = std::env::temp_dir().join("atomic-sdk");
            let ws_root = std::env::temp_dir().join("atomic-ws");
            let api14_hdc = root
                .join("API14")
                .join("toolchains")
                .join("hdc")
                .display()
                .to_string();
            let api15_hdc = root
                .join("API15")
                .join("toolchains")
                .join("hdc")
                .display()
                .to_string();
            let api14_persisted = ToolchainSettings {
                sdk_path: Some(root.display().to_string()),
                hdc_path: Some(api14_hdc),
                ..Default::default()
            };
            let api14_runtime = ToolchainSettings {
                node_path: Some("/auto-detected/node".into()),
                ..api14_persisted.clone()
            };
            let installed = services.installed.clone();
            let api15 = installed[1].clone();
            manager().update(|m| {
                m.install_dir = Some(root.display().to_string());
                m.inventory_root = Some(root.clone());
                m.cleared = false;
                m.message = None;
            });
            state().update(|s| {
                s.project.root = ws_root.clone();
                s.sdk_installed = installed;
                s.sdk_active_version = Some("API14".into());
                s.toolchain_persisted = api14_persisted.clone();
                s.toolchain = api14_runtime.clone();
                s.toolchain_base = api14_runtime.clone();
                s.toolchain_draft = api14_runtime.clone();
            });
            services.device_calls.lock().unwrap().clear();
            services.lsp_calls.lock().unwrap().clear();

            // 1. Failure in save_toolchain_settings: zero downstream/state writes.
            *services.fail_save_toolchain.lock().unwrap() = Some("disk full".into());
            set_active_sdk_version(api15.clone());
            assert_eq!(sdk_active_version().as_deref(), Some("API14"));
            assert_eq!(
                sdk_message(),
                Some((
                    "SDK configuration failed: internal error: disk full".into(),
                    true
                ))
            );
            assert_eq!(
                services.config.lock().unwrap().active_version.as_deref(),
                Some("API14")
            );
            assert_eq!(
                *services.persisted_toolchain.lock().unwrap(),
                api14_persisted
            );
            assert!(services.device_calls.lock().unwrap().is_empty());
            assert!(services.lsp_calls.lock().unwrap().is_empty());
            state().with_untracked(|s| {
                assert_eq!(s.toolchain, api14_runtime);
                assert_eq!(s.toolchain_persisted, api14_persisted);
            });

            // 2. Failure in save_sdk_manager_config: rolls back using toolchain_persisted
            //    (preserving node_path = None instead of unpersisted /auto-detected/node).
            *services.fail_save_toolchain.lock().unwrap() = None;
            services.save_toolchain_calls.lock().unwrap().clear();
            *services.fail_save_config.lock().unwrap() = Some("sqlite locked".into());
            set_active_sdk_version(api15.clone());
            {
                let calls = services.save_toolchain_calls.lock().unwrap();
                assert_eq!(calls.len(), 2);
                assert_eq!(calls[0].hdc_path.as_deref(), Some(api15_hdc.as_str()));
                assert_eq!(calls[1], api14_persisted);
            }
            assert_eq!(
                *services.persisted_toolchain.lock().unwrap(),
                api14_persisted
            );
            assert_eq!(
                services.config.lock().unwrap().active_version.as_deref(),
                Some("API14")
            );
            assert_eq!(sdk_active_version().as_deref(), Some("API14"));
            assert!(services.device_calls.lock().unwrap().is_empty());
            assert!(services.lsp_calls.lock().unwrap().is_empty());
            state().with_untracked(|s| {
                assert_eq!(s.toolchain, api14_runtime);
                assert_eq!(s.toolchain_persisted, api14_persisted);
            });
            assert_eq!(
                sdk_message(),
                Some((
                    "SDK configuration failed: internal error: sqlite locked".into(),
                    true
                ))
            );
            clear_sdk_message();
            assert_eq!(sdk_message(), None);

            // 3. Failure in save_sdk_manager_config AND rollback: combined error surfaced,
            //    state/device/lsp remain untouched.
            *services.fail_save_toolchain_on_match.lock().unwrap() = Some("API14".into());
            set_active_sdk_version(api15.clone());
            assert_eq!(sdk_active_version().as_deref(), Some("API14"));
            assert!(services.device_calls.lock().unwrap().is_empty());
            assert!(services.lsp_calls.lock().unwrap().is_empty());
            let (combined_msg, is_error) = sdk_message().expect("rollback failure message");
            assert!(is_error);
            assert!(combined_msg.contains("SDK configuration failed"));
            assert!(combined_msg.contains("sqlite locked"));
            assert!(combined_msg.contains("Previous toolchain rollback also failed"));
            assert!(combined_msg.contains("rollback write rejected"));
            state().with_untracked(|s| {
                assert_eq!(s.toolchain, api14_runtime);
                assert_eq!(s.toolchain_persisted, api14_persisted);
            });

            // 4. Clean retry succeeds across UI, persisted config/toolchain reload, Device & LSP.
            *services.fail_save_toolchain_on_match.lock().unwrap() = None;
            *services.fail_save_config.lock().unwrap() = None;
            *services.persisted_toolchain.lock().unwrap() = api14_persisted.clone();
            set_active_sdk_version(api15);
            assert_eq!(sdk_active_version().as_deref(), Some("API15"));
            assert_eq!(
                sdk_message(),
                Some(("Active SDK version switched to: API15".into(), false))
            );
            assert_eq!(
                app_services()
                    .sdk
                    .load_sdk_manager_config()
                    .unwrap()
                    .active_version
                    .as_deref(),
                Some("API15")
            );
            let reloaded_tools = app_services().project.load_toolchain_settings().unwrap();
            assert_eq!(reloaded_tools.hdc_path.as_deref(), Some(api15_hdc.as_str()));
            state().with_untracked(|s| {
                assert_eq!(s.toolchain.hdc_path.as_deref(), Some(api15_hdc.as_str()));
                assert_eq!(
                    s.toolchain_persisted.hdc_path.as_deref(),
                    Some(api15_hdc.as_str())
                );
            });
            assert_eq!(services.device_calls.lock().unwrap().len(), 1);
            assert_eq!(services.lsp_calls.lock().unwrap().len(), 1);
            assert_eq!(services.lsp_calls.lock().unwrap()[0].0, ws_root);
            text("Atomic Scenarios Passed")
        }

        let cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<AtomicScenarioRunner>());
        let mut app = nsh_testing::Headless::start(cfg).expect("scenario runner should start");
        let res = app.wait_for("Atomic Scenarios Passed");
        *PHASE_MOCK.lock().unwrap() = None;
        res
    }
}
