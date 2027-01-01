//! `open-deveco-desktop` 桌面版宿主入口（Windows / Linux / macOS）。
//!
//! 仅负责实例化各独立功能 crate 并注入 `open-deveco-ui`，再通过统一的 `nsh-platform-gpui` 后端在三大桌面平台启动窗口。
//! 应用图标资源与平台打包图标配置交由 `nsh.json` 统一声明并由 NSH 工具链处理。

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod config_watch;
mod launch;
mod maintenance;
mod perf_report;
#[cfg(feature = "perf-trace")]
mod perf_trace;
mod plugins;
mod tools;
mod vcs;
mod zoom;

use std::process::ExitCode;
use std::sync::Arc;

use nsh_core::platform::Appearance;
use nsh_platform_gpui as platform;
use open_deveco_build::BuildRunner;
use open_deveco_cj::CangjieManager;
use open_deveco_core::{
    AppServices, DapService, DeviceService, LogRecordLevel, ProjectService, SdkService,
};
use open_deveco_cpp::CppNdkManager;
use open_deveco_dap::DapManager;
use open_deveco_device::{DeviceManager, PtyTerminalManager};
use open_deveco_log::{LogConfig, LogLevel, init_global_logger};
use open_deveco_preview::ArkPreviewService;
use open_deveco_profiler::ArkProfilerService;
use open_deveco_project::ProjectManager;
use open_deveco_rs::RustOhosManager;
use open_deveco_ui::{inspect_shell_state, set_app_services};

const APP_ID: &str = "com.opendeveco.desktop";

fn assemble_services() -> open_deveco_core::CoreResult<AppServices> {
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
    // A failed portable profile must not redirect private logs outside it.
    let logger = init_global_logger(cfg).or_else(|err| {
        let fallback = open_deveco_core::AppPaths::discover()
            .cache_dir
            .join("logs");
        eprintln!(
            "Cannot open log directory ({err}), trying {}",
            fallback.display()
        );
        init_global_logger(LogConfig {
            log_dir: fallback,
            level: initial_level,
            ..LogConfig::default()
        })
    })?;

    let ai = Some({
        let path = open_deveco_core::AppPaths::discover()
            .config_dir
            .join("assistant.json");
        // Service tests and headless diagnostics must never prompt for system credentials.
        let assistant = if cfg!(test)
            || std::env::args_os().any(|arg| arg == "--headless" || arg == "--companion")
        {
            open_deveco_ai::Assistant::open(path)
        } else {
            open_deveco_ai::Assistant::open_with_system_credentials(path)
        };
        Arc::new(assistant.unwrap_or_else(|error| {
            log::error!("Cannot load assistant settings: {error}");
            open_deveco_ai::Assistant::default()
        })) as Arc<dyn open_deveco_core::ai::AiService>
    });

    Ok(assemble_workspace(project, logger, ai))
}

fn assemble_workspace(
    project: Arc<ProjectManager>,
    logger: Arc<dyn open_deveco_core::LogService>,
    ai: Option<Arc<dyn open_deveco_core::ai::AiService>>,
) -> AppServices {
    let device = Arc::new(DeviceManager::new());
    if let Ok(toolchain) = project.load_toolchain_settings() {
        device.configure_toolchain(&toolchain);
    }

    let dap = Arc::new(DapManager::with_device(device.clone()));
    let cj = Arc::new(CangjieManager::new());
    let rs = Arc::new(RustOhosManager::new());
    let cpp = Arc::new(CppNdkManager::new());
    let plugins::Services {
        plugins,
        lsp,
        syntax,
        plugin_tools,
        _watchers: _,
    } = plugins::assemble(
        dap.clone(),
        project.clone(),
        [cj.clone(), rs.clone(), cpp.clone()],
    );
    project.attach_plugins(plugins.clone());
    project.attach_syntax(syntax.clone());
    device.attach_plugins(plugins.clone());
    if let Some(ai_svc) = &ai
        && let Some(provider) = dap.plugin_dap_ai_provider()
    {
        ai_svc.attach_plugin_context(plugins.clone(), provider);
        let weak_ai = Arc::downgrade(ai_svc);
        dap.set_plugin_change_listener(Arc::new(move || {
            if let Some(ai) = weak_ai.upgrade() {
                let _ = ai.sync_plugin_context_servers();
            }
        }));
    }
    let sdk: Arc<dyn SdkService> = project.clone();
    let build = BuildRunner::new().with_plugins(plugins.clone());
    let build = match project.load_preferences() {
        Ok(prefs) => build.with_agc_settings(
            &prefs.agc_cli,
            std::env::var_os("OPEN_DEVECO_AGC_CLI")
                .filter(|path| !path.is_empty())
                .map(Into::into),
        ),
        Err(error) => {
            log::warn!("Cannot restore desktop AGC preferences: {error}");
            build
        }
    };
    let build = Arc::new(build);
    AppServices {
        ai,
        tests: Arc::new(open_deveco_test::HypiumRunner::new(
            build.clone(),
            device.clone(),
            dap.clone(),
        )),
        plugins: plugins.clone(),
        syntax,
        plugin_tools,
        lsp,
        project,
        sdk,
        build,
        device: device.clone(),
        dap: dap.clone(),
        preview: Arc::new(
            ArkPreviewService::with_debugger(dap.clone()).with_plugins(plugins.clone()),
        ),
        profiler: Arc::new(ArkProfilerService::with_sources(device, dap).with_plugins(plugins)),
        terminal: Arc::new(PtyTerminalManager::new()),
        log: logger,
        cj,
        rs,
        cpp,
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> ExitCode {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        // SAFETY: the documented sentinel attaches only to the launching
        // process's console. Explorer launches may have no parent console.
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|v| v.to_str())
    {
        Some("--help" | "-h") => {
            println!(
                "Usage: open-deveco [--] [PROJECT | FILE[:LINE]]...\n       open-deveco --headless | --companion [PORT] | --mcp-stdio WORKSPACE\n       open-deveco --perf-report TRACE [--phases FILE] [--refresh-ns NS | --refresh-hz HZ] [--json]\n       open-deveco --version | --help"
            );
            return ExitCode::SUCCESS;
        }
        Some("--version" | "-V") => {
            println!("Open-DevEco {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("--perf-report") => {
            let result = perf_report::parse_args(std::env::args_os().skip(2))
                .and_then(perf_report::run_report);
            return match result {
                Ok(output) => {
                    println!("{output}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
        _ => {}
    }
    if let Some(result) = open_deveco_project::edit_rebase_sequence() {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--syntax-worker")) {
        return match open_deveco_syntax::serve_worker() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    if !matches!(
        std::env::args_os()
            .nth(1)
            .as_deref()
            .and_then(|s| s.to_str()),
        Some("--headless" | "--companion" | "--mcp-stdio")
    ) {
        let dir = open_deveco_core::AppPaths::discover()
            .cache_dir
            .join("desktop-requests");
        let result = launch::parse(std::env::args_os().skip(1)).and_then(|paths| {
            launch::Instance::claim(&dir, &paths)
                .map(|owner| owner.map(|instance| (instance, paths)))
        });
        match result {
            Ok(Some((instance, paths))) => instance.install(paths),
            Ok(None) => return ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("Cannot open desktop request: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    let services = match assemble_services() {
        Ok(services) => services,
        Err(err) => {
            eprintln!("Failed to start Open-DevEco: {err}");
            return ExitCode::FAILURE;
        }
    };
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--companion")) {
        let port = match std::env::args_os().nth(2) {
            Some(value) => value.to_str().and_then(|s| s.parse::<u16>().ok()),
            None => Some(0),
        };
        let Some(port) = port.filter(|_| std::env::args_os().nth(3).is_none()) else {
            eprintln!("Usage: open-deveco --companion [loopback-port]");
            return ExitCode::FAILURE;
        };
        return match open_deveco_companion::serve(services, port) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() == Some(std::ffi::OsStr::new("--mcp-stdio")) {
        let Some(root) = args.next() else {
            eprintln!("Expected --mcp-stdio <workspace>");
            return ExitCode::FAILURE;
        };
        let flags = args
            .map(|v| v.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        return match open_deveco_mcp::Host(services).stdio(std::path::Path::new(&root), &flags) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    log::info!(
        "Open-DevEco initialized (log level: {}, log dir: {})",
        services.log.level().as_str(),
        services.log.log_dir().display()
    );

    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--headless")) {
        return match inspect_shell_state(&services) {
            Ok(state) => {
                println!("Open-DevEco NSH (GPUI) desktop shell initialized (headless):");
                let catalog = services.plugins.catalog();
                println!(
                    "  plugins  : {} active, {} installed",
                    catalog.plugins.iter().filter(|p| p.enabled).count(),
                    catalog.plugins.len()
                );
                println!(
                    "  syntax   : {} built-in highlighting modes",
                    services.syntax.languages().len()
                );
                println!("  lsp      : {}", state.lsp_backend);
                println!("  project  : {}", state.project_backend);
                println!("  tests    : {}", state.test_backend);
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

    let log_dir = services.log.log_dir();
    maintenance::install(log_dir.clone());
    let build = services.build.clone();
    let device = services.device.clone();
    let dap = services.dap.clone();
    let profiler = services.profiler.clone();
    let log = services.log.clone();
    let ai = services.ai.clone();
    open_deveco_ui::set_workspace_factory(move || {
        assemble_workspace(Arc::new(ProjectManager::new()), log.clone(), ai.clone())
    });
    open_deveco_ui::set_mcp_factory(|services| Arc::new(open_deveco_mcp::Host(services)));
    // GPUI on Linux shows the host root window at launch (`SHOWN_AS_OPENED = true`)
    // even under window model v2. Mount WorkspaceId(0) directly in the host window
    // so Linux does not show an empty duplicate "Open-DevEco" window beside it.
    open_deveco_ui::set_host_window_visible(cfg!(target_os = "linux"));
    open_deveco_ui::set_confirm_exit(true);
    open_deveco_ui::set_use_system_language(true);
    set_app_services(services);
    #[cfg(not(feature = "perf-trace"))]
    if std::env::var_os("OPEN_DEVECO_FRAME_TRACE").is_some_and(|value| !value.is_empty()) {
        log::warn!("OPEN_DEVECO_FRAME_TRACE requires a build with --features perf-trace");
        eprintln!("OPEN_DEVECO_FRAME_TRACE requires a build with --features perf-trace");
    }
    log::info!("Launching Open-DevEco GPUI desktop window");
    let mut root = platform::Root::of::<open_deveco_ui::App>().url_schemes(["file"]);
    if cfg!(target_os = "linux") {
        let mut main_window = nsh_core::desktop::MainWindowOptions::default();
        main_window.attributes.close_on_press = Some(false);
        root = root.main_window(main_window);
    }
    let status = platform::run_app(
        platform::AppSource::Rust(root),
        zoom::options(platform::AppOptions {
            // NSH uses the host title in native About, Hide and Quit labels.
            // The visible window sets its own localized title.
            title: "Open-DevEco".to_owned(),
            app_id: APP_ID.to_owned(),
            size: (1160, 740),
            appearance: Appearance::System,
            ..Default::default()
        }),
    );
    if let Err(error) = build.cancel_tool_installs() {
        log::warn!("Failed to cancel active tool installation on exit: {error}");
    }
    #[cfg(feature = "perf-trace")]
    perf_trace::finish();
    profiler.cancel_capture();
    dap.shutdown_device_sessions();
    if let Some(emulators) = device.emulators() {
        emulators.shutdown();
    }
    maintenance::normal_exit(&log_dir);
    status
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
compile_error!(
    "crates/desktop targets Windows, macOS and Linux; add a dedicated host crate for other targets."
);

#[cfg(test)]
mod companion_tests;

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn desktop_assembles_all_independent_modules() {
        let services = assemble_services().expect("desktop services");
        assert!(services.build.agc_adapter().is_some());
        let state = inspect_shell_state(&services).expect("assembled shell should inspect");
        assert_eq!(state.lsp_backend, "lsp-manager(oxc+json5+sidecar)");
        assert_eq!(state.cj_backend, "cj-manager(cjc+cjpm+LSPServer)");
        assert_eq!(state.rs_backend, "rs-manager(ohpm-rs+cargo+rust-analyzer)");
        assert_eq!(state.cpp_backend, "cpp-manager(cmake+clangd+lldb)");
        assert_eq!(state.preview_backend, "preview-service(arkui-ast+rich)");
        assert_eq!(
            state.profiler_backend,
            "profiler-service(cpuprofile+faultlog)"
        );
    }

    #[test]
    fn nsh_manifest_icons_exist_and_are_1024_pngs() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let manifest = include_str!("../nsh.json");
        assert!(manifest.contains("\"id\": \"com.opendeveco.desktop\""));
        assert!(manifest.contains("\"appearance\": \"system\""));

        let mut icon_paths = BTreeSet::new();
        for segment in manifest.split('"') {
            if segment.starts_with("../../assets/app-icon") && segment.ends_with(".png") {
                icon_paths.insert(segment);
            }
        }
        assert_eq!(
            icon_paths.len(),
            7,
            "expected all 7 NSH app-icon PNG assets in nsh.json, got {icon_paths:?}"
        );

        for rel in icon_paths {
            let full = manifest_dir.join(rel);
            let bytes = fs::read(&full)
                .unwrap_or_else(|err| panic!("missing icon asset {}: {err}", full.display()));
            assert!(
                bytes.len() >= 24
                    && &bytes[0..8] == b"\x89PNG\r\n\x1a\n"
                    && &bytes[12..16] == b"IHDR",
                "{} is not a valid PNG file",
                full.display()
            );
            let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
            let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
            assert_eq!(
                (width, height),
                (1024, 1024),
                "{} must be 1024x1024 for NSH packaging",
                full.display()
            );
        }

        assert!(
            !open_deveco_ui::APP_ICON_SVG.contains("<filter"),
            "assets/icon.svg must not contain SVG <filter> elements unsupported by NSH vector renderer"
        );
    }
}
