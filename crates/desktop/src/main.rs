//! `open-deveco-desktop` 桌面版宿主入口（Windows / Linux / macOS）。
//!
//! 仅负责实例化各独立功能 crate 并注入 `open-deveco-ui`，再通过统一的 `nsh-platform-gpui` 后端在三大桌面平台启动窗口。

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::Command;
use std::process::ExitCode;
use std::sync::Arc;

use nsh_core::platform::Appearance;
use nsh_platform_gpui as platform;
use open_deveco_build::BuildRunner;
use open_deveco_cj::CangjieManager;
use open_deveco_core::{AppServices, DeviceService, LogRecordLevel, ProjectService};
use open_deveco_cpp::CppNdkManager;
use open_deveco_dap::DapManager;
use open_deveco_device::{DeviceManager, PtyTerminalManager};
use open_deveco_log::{FileLogger, LogConfig, LogLevel, init_global_logger};
use open_deveco_lsp::LspManager;
use open_deveco_preview::ArkPreviewService;
use open_deveco_profiler::ArkProfilerService;
use open_deveco_project::ProjectManager;
use open_deveco_rs::RustOhosManager;
use open_deveco_ui::{inspect_shell_state, set_app_services};

const APP_ID: &str = "com.opendeveco.desktop";

#[cfg(target_os = "linux")]
const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/icon.png");

fn assemble_services() -> AppServices {
    let project = Arc::new(ProjectManager::new());
    let initial_level = project
        .load_log_level()
        .ok()
        .flatten()
        .and_then(|raw| LogRecordLevel::parse_str(&raw))
        .map(LogLevel::from_record_level)
        .unwrap_or(LogLevel::Error);

    let cfg = LogConfig {
        level: initial_level,
        ..LogConfig::default()
    };
    let logger = init_global_logger(cfg).unwrap_or_else(|err| {
        eprintln!("Warning: falling back to temp log directory ({err})");
        let fallback_dir = std::env::temp_dir().join("open-deveco-logs");
        init_global_logger(LogConfig {
            log_dir: fallback_dir.clone(),
            level: initial_level,
            ..LogConfig::default()
        })
        .unwrap_or_else(|_| {
            Arc::new(
                FileLogger::new(LogConfig {
                    log_dir: std::env::temp_dir(),
                    level: initial_level,
                    ..LogConfig::default()
                })
                .expect("temp dir logger should initialize"),
            )
        })
    });

    let device = Arc::new(DeviceManager::new());
    if let Ok(toolchain) = project.load_toolchain_settings() {
        device.configure_toolchain(&toolchain);
    }

    AppServices {
        lsp: Arc::new(LspManager::new()),
        project,
        build: Arc::new(BuildRunner::new()),
        device,
        dap: Arc::new(DapManager::new()),
        preview: Arc::new(ArkPreviewService::new()),
        profiler: Arc::new(ArkProfilerService::new()),
        terminal: Arc::new(PtyTerminalManager::new()),
        log: logger,
        cj: Arc::new(CangjieManager::new()),
        rs: Arc::new(RustOhosManager::new()),
        cpp: Arc::new(CppNdkManager::new()),
    }
}

#[cfg(target_os = "linux")]
fn write_if_changed(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    if let Ok(existing) = fs::read(path) {
        if existing == bytes {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, bytes)?;
    Ok(true)
}

#[cfg(target_os = "linux")]
fn install_linux_desktop_assets(
    data_home: &Path,
    app_id: &str,
    exe_path: &Path,
) -> std::io::Result<bool> {
    let icon_png = data_home
        .join("icons/hicolor/512x512/apps")
        .join(format!("{app_id}.png"));
    let icon_svg = data_home
        .join("icons/hicolor/scalable/apps")
        .join(format!("{app_id}.svg"));
    let desktop_file = data_home
        .join("applications")
        .join(format!("{app_id}.desktop"));

    let mut changed = false;
    changed |= write_if_changed(&icon_png, APP_ICON_PNG)?;
    changed |= write_if_changed(&icon_svg, open_deveco_ui::APP_ICON_SVG.as_bytes())?;

    let desktop_entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Open-DevEco\n\
         Comment=Open-source HarmonyOS / OpenHarmony IDE\n\
         Exec={}\n\
         Icon={}\n\
         Terminal=false\n\
         Categories=Development;IDE;\n\
         StartupNotify=true\n\
         StartupWMClass={app_id}\n",
        exe_path.display(),
        icon_png.display(),
    );
    changed |= write_if_changed(&desktop_file, desktop_entry.as_bytes())?;
    Ok(changed)
}

#[cfg(target_os = "linux")]
fn ensure_linux_desktop_icon(app_id: &str) {
    let Some(data_home) = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|home| PathBuf::from(home).join(".local/share"))
        })
    else {
        return;
    };

    let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("open-deveco"));
    match install_linux_desktop_assets(&data_home, app_id, &exe_path) {
        Ok(true) => {
            let hicolor_dir = data_home.join("icons/hicolor");
            let apps_dir = data_home.join("applications");
            let _ = Command::new("gtk-update-icon-cache")
                .args(["-q", "-t", "-f"])
                .arg(&hicolor_dir)
                .status();
            let _ = Command::new("update-desktop-database")
                .arg(&apps_dir)
                .status();
        }
        Ok(false) => {}
        Err(err) => {
            log::warn!("Skipped installing Linux desktop icon entry: {err}");
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> ExitCode {
    let services = assemble_services();
    log::info!(
        "Open-DevEco initialized (log level: {}, log dir: {})",
        services.log.level().as_str(),
        services.log.log_dir().display()
    );

    if std::env::args().any(|arg| arg == "--headless") {
        return match inspect_shell_state(&services) {
            Ok(state) => {
                println!("Open-DevEco NSH (GPUI) desktop shell initialized (headless):");
                println!("  lsp      : {}", state.lsp_backend);
                println!("  project  : {}", state.project_backend);
                println!("  build    : {}", state.build_backend);
                println!("  device   : {}", state.device_backend);
                println!("  dap      : {}", state.dap_backend);
                println!("  preview  : {}", state.preview_backend);
                println!("  profiler : {}", state.profiler_backend);
                println!("  terminal : {}", state.terminal_backend);
                println!("  log      : {}", state.log_backend);
                println!("  cj       : {}", state.cj_backend);
                println!("  rs       : {}", state.rs_backend);
                println!("  cpp      : {}", state.cpp_backend);
                ExitCode::SUCCESS
            }
            Err(err) => {
                log::error!("Failed to inspect Open-DevEco shell: {err}");
                eprintln!("Failed to inspect Open-DevEco shell: {err}");
                ExitCode::FAILURE
            }
        };
    }

    #[cfg(target_os = "linux")]
    ensure_linux_desktop_icon(APP_ID);

    set_app_services(services);
    log::info!("Launching Open-DevEco GPUI desktop window");
    platform::run_app(
        platform::AppSource::Rust(
            platform::Root::of::<open_deveco_ui::App>().font(open_deveco_ui::LUCIDE_FONT),
        ),
        platform::AppOptions {
            title: "欢迎访问 Open-DevEco".to_owned(),
            app_id: APP_ID.to_owned(),
            size: (1160, 740),
            appearance: Appearance::Dark,
            ..Default::default()
        },
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
compile_error!(
    "crates/desktop targets Windows, macOS and Linux; add a dedicated host crate for other targets."
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_assembles_all_independent_modules() {
        let services = assemble_services();
        let state = inspect_shell_state(&services).expect("assembled shell should inspect");
        assert_eq!(state.lsp_backend, "lsp-manager(oxc+json5+sidecar)");
        assert_eq!(state.cj_backend, "cj-manager(cjc+cjpm+LSPServer)");
        assert_eq!(state.rs_backend, "rs-manager(ohrs+cargo+rust-analyzer)");
        assert_eq!(state.cpp_backend, "cpp-manager(cmake+clangd+lldb)");
        assert_eq!(state.preview_backend, "preview-service(arkui-ast+rich)");
        assert_eq!(state.profiler_backend, "profiler-service(cpuprofile+faultlog)");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_desktop_icon_assets_match_app_id() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp = std::env::temp_dir().join(format!("open_deveco_desktop_icon_{uniq}"));
        let changed = install_linux_desktop_assets(&temp, APP_ID, Path::new("/tmp/open-deveco"))
            .expect("should write linux desktop assets");
        assert!(changed);
        assert!(temp.join("icons/hicolor/512x512/apps/com.opendeveco.desktop.png").is_file());
        assert!(temp.join("icons/hicolor/scalable/apps/com.opendeveco.desktop.svg").is_file());
        let desktop = fs::read_to_string(temp.join("applications/com.opendeveco.desktop.desktop"))
            .expect("desktop file should exist");
        assert!(desktop.contains("StartupWMClass=com.opendeveco.desktop"));
        assert!(desktop.contains("com.opendeveco.desktop.png"));
        let second = install_linux_desktop_assets(&temp, APP_ID, Path::new("/tmp/open-deveco"))
            .expect("second call should be idempotent");
        assert!(!second);
        let _ = fs::remove_dir_all(&temp);
    }
}
