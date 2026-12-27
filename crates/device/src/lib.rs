//! `open-deveco-device` 独立设备通信、模拟器与本地伪终端（PTY）模块。
//!
//! 负责整合 `hdc` CLI / `hdc_rs` 协议适配器、`hilog` 日志流采集、
//! 设备安装与 Ability 拉起及跨平台 `portable-pty` 终端会话。

mod acquisition;
mod arkui_x;
mod debug;
mod emulator;
mod energy;
mod files;
pub mod hdc;
pub mod hilog;
mod inspection;
pub mod inspector;
mod launch;
mod management;
mod quality;
mod rawheap;
mod remote;
mod screen;
pub mod terminal;
mod ui_record;
mod view_debugging;

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use open_deveco_core::arkui_x::{ArkUiXRun, ArkUiXTarget, ArkUiXToolchainSettings};
use open_deveco_core::{
    CoreResult, DeviceFileEntry, DeviceFilePreview, DeviceInfo, DeviceInput, DeviceScreen,
    DeviceService, FaultLogSummary, HiLogEntry, LaunchConfig, ToolchainSettings, UiInspectorNode,
    UiInspectorSnapshot,
};
pub use terminal::PtyTerminalManager;

use hilog::HiLogStream;

/// 设备与 HiLog 管理器。
#[derive(Default)]
pub struct DeviceManager {
    toolchain: RwLock<ToolchainSettings>,
    hilog: HiLogStream,
    launches: launch::Launches,
    emulators: emulator::Manager,
    recordings: ui_record::Recordings,
    plugins: RwLock<Option<Arc<dyn open_deveco_core::plugin::PluginService>>>,
}

impl std::fmt::Debug for DeviceManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceManager").finish_non_exhaustive()
    }
}

impl DeviceManager {
    pub fn new() -> Self {
        Self {
            toolchain: RwLock::new(ToolchainSettings::default()),
            hilog: HiLogStream::new(),
            launches: launch::Launches::default(),
            emulators: emulator::Manager::default(),
            recordings: ui_record::Recordings::default(),
            plugins: RwLock::new(None),
        }
    }

    /// Attach plugin host service for `device.inspectorAction` inspection extensions.
    pub fn attach_plugins(&self, plugins: Arc<dyn open_deveco_core::plugin::PluginService>) {
        *self.plugins.write().unwrap_or_else(|e| e.into_inner()) = Some(plugins);
    }

    fn current_toolchain(&self) -> ToolchainSettings {
        self.toolchain
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl DeviceService for DeviceManager {
    fn arkui_x_devices(
        &self,
        target: ArkUiXTarget,
        tools: &ArkUiXToolchainSettings,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<Vec<DeviceInfo>> {
        arkui_x::devices(target, tools, cancel)
    }

    fn run_arkui_x(
        &self,
        run: &ArkUiXRun,
        cancel: &std::sync::atomic::AtomicBool,
        output: &mut dyn FnMut(String),
    ) -> CoreResult<()> {
        arkui_x::run(run, cancel, output)
    }

    fn inspect_app(
        &self,
        id: &str,
        bundle: &str,
    ) -> CoreResult<std::sync::Arc<dyn open_deveco_core::AppInspection>> {
        inspection::connect(self.current_toolchain(), id, bundle)
    }
    fn network_log(
        &self,
        id: &str,
        bundle: &str,
    ) -> CoreResult<std::sync::Arc<dyn open_deveco_core::NetworkLog>> {
        inspection::network(self.current_toolchain(), id, bundle)
    }
    fn pull_latest_rawheap(
        &self,
        device_id: &str,
        bundle: &str,
        local: &Path,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<()> {
        rawheap::pull(&self.current_toolchain(), device_id, bundle, local, cancel)
    }
    fn record_device_profile(
        &self,
        t: &open_deveco_core::ProfileTarget,
    ) -> CoreResult<Box<dyn open_deveco_core::ProfileRecorder>> {
        acquisition::record(self.current_toolchain(), t)
    }
    fn sample_device_metric(&self, t: &open_deveco_core::ProfileTarget) -> CoreResult<String> {
        acquisition::sample(&self.current_toolchain(), t)
    }
    fn read_smaps_rollup(&self, device_id: &str, pid: u32) -> CoreResult<String> {
        acquisition::rollup(&self.current_toolchain(), device_id, pid)
    }
    fn list_processes(
        &self,
        device_id: &str,
    ) -> CoreResult<Vec<open_deveco_core::DeviceProcessInfo>> {
        debug::processes(&self.current_toolchain(), device_id)
    }
    fn push_file(&self, device_id: &str, local: &Path, remote: &str) -> CoreResult<()> {
        debug::push(&self.current_toolchain(), device_id, local, remote)
    }
    fn exec_shell(&self, device_id: &str, cmd: &[&str]) -> CoreResult<String> {
        debug::shell(&self.current_toolchain(), device_id, cmd)
    }
    fn start_app_lldb_server(
        &self,
        device_id: &str,
        bundle: &str,
        server: &Path,
        pid: u32,
        port: u16,
    ) -> CoreResult<Box<dyn open_deveco_core::DebugServer>> {
        debug::start(
            self.current_toolchain(),
            device_id,
            bundle,
            server,
            pid,
            port,
        )
    }
    fn track_ark_targets(
        &self,
        device_id: &str,
        bundle: &str,
        pid: u32,
    ) -> CoreResult<Box<dyn open_deveco_core::ArkTargetMonitor>> {
        debug::track(self.current_toolchain(), device_id, bundle, pid, true)
    }

    fn emulators(&self) -> Option<&dyn open_deveco_core::EmulatorService> {
        Some(&self.emulators)
    }

    fn name(&self) -> &'static str {
        "device-manager(hdc+hilog)"
    }

    fn configure_toolchain(&self, toolchain: &ToolchainSettings) {
        self.emulators.configure(toolchain);
        *self.toolchain.write().unwrap_or_else(|e| e.into_inner()) = toolchain.clone();
    }

    fn has_remote_provider(&self) -> bool {
        remote::configured().is_some()
    }
    fn remote_devices(
        &self,
        request: open_deveco_core::services::RemoteRequest,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<Vec<open_deveco_core::services::RemoteDevice>> {
        remote::request(request, task)
    }
    fn device_hardware(&self, device_id: &str) -> CoreResult<open_deveco_core::DeviceHardware> {
        emulator::hardware(&self.current_toolchain(), device_id)
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        use open_deveco_core::EmulatorService;
        let mut list = hdc::list_devices(&self.current_toolchain())?;
        let inventory = self.emulators.inventory();
        for d in &mut list {
            if let Some(guest) = inventory.instances.iter().find(|i| {
                i.hdc_port
                    .is_some_and(|port| d.id == format!("127.0.0.1:{port}"))
            }) {
                d.name.clone_from(&guest.spec.name);
            }
        }
        Ok(list)
    }

    fn open_debug_files(
        &self,
        device_id: &str,
        bundle: &str,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<std::sync::Arc<dyn open_deveco_core::DebugFiles>> {
        files::connect(self.current_toolchain(), device_id, bundle, task)
    }
    fn list_device_files(&self, device_id: &str, path: &str) -> CoreResult<Vec<DeviceFileEntry>> {
        files::list(&self.current_toolchain(), device_id, path)
    }
    fn prepare_device_download(
        &self,
        device_id: &str,
        bundle: Option<&str>,
        selection: &[DeviceFileEntry],
        destination: &Path,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<std::sync::Arc<dyn open_deveco_core::DeviceDownload>> {
        files::download::prepare(
            self.current_toolchain(),
            device_id,
            bundle,
            selection,
            destination,
            task,
        )
    }
    fn pull_device_file(&self, device_id: &str, remote: &str, local: &Path) -> CoreResult<()> {
        files::pull(&self.current_toolchain(), device_id, remote, local)
    }
    fn pull_device_directory(&self, device_id: &str, remote: &str, local: &Path) -> CoreResult<()> {
        files::pull_dir(&self.current_toolchain(), device_id, remote, local)
    }
    fn push_device_file(&self, device_id: &str, local: &Path, remote: &str) -> CoreResult<()> {
        files::push(&self.current_toolchain(), device_id, local, remote)
    }
    fn push_device_directory(&self, device_id: &str, local: &Path, remote: &str) -> CoreResult<()> {
        files::push_dir(&self.current_toolchain(), device_id, local, remote)
    }
    fn create_device_directory(&self, device_id: &str, path: &str) -> CoreResult<()> {
        files::mkdir(&self.current_toolchain(), device_id, path)
    }
    fn delete_device_file(&self, device_id: &str, path: &str) -> CoreResult<()> {
        files::delete(&self.current_toolchain(), device_id, path)
    }
    fn preview_device_file(&self, device_id: &str, path: &str) -> CoreResult<DeviceFilePreview> {
        files::preview(&self.current_toolchain(), device_id, path)
    }
    fn connect_remote_device(&self, addr: &str) -> CoreResult<()> {
        management::connect(&self.current_toolchain(), addr)
    }
    fn disconnect_remote_device(&self, addr: &str) -> CoreResult<()> {
        management::disconnect(&self.current_toolchain(), addr)
    }
    fn enable_wireless_debugging(&self, device_id: &str, port: u16) -> CoreResult<()> {
        management::wireless(&self.current_toolchain(), device_id, port)
    }
    fn check_hdc(
        &self,
        tools: &ToolchainSettings,
        step: open_deveco_core::HdcStep,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::HdcCheck> {
        hdc::check(tools, step, cancel)
    }
    fn restart_hdc(&self) -> CoreResult<()> {
        management::restart(&self.current_toolchain())
    }
    fn reconnect_device(&self, device_id: &str) -> CoreResult<()> {
        management::reconnect(&self.current_toolchain(), device_id)
    }
    fn reboot_device(&self, device_id: &str) -> CoreResult<()> {
        management::reboot(&self.current_toolchain(), device_id)
    }
    fn list_installed_bundles(&self, device_id: &str) -> CoreResult<Vec<String>> {
        management::bundles(&self.current_toolchain(), device_id)
    }
    fn uninstall_bundle(&self, device_id: &str, bundle: &str) -> CoreResult<()> {
        management::uninstall(&self.current_toolchain(), device_id, bundle)
    }
    fn force_stop_bundle(&self, device_id: &str, bundle: &str) -> CoreResult<()> {
        management::force_stop(&self.current_toolchain(), device_id, bundle)
    }
    fn clean_bundle_data(&self, device_id: &str, bundle: &str, cache_only: bool) -> CoreResult<()> {
        management::clean(&self.current_toolchain(), device_id, bundle, cache_only)
    }
    fn dump_bundle(
        &self,
        device_id: &str,
        bundle: &str,
    ) -> CoreResult<open_deveco_core::BundleDetails> {
        management::dump_bundle(&self.current_toolchain(), device_id, bundle)
    }
    fn set_bundle_permission(
        &self,
        device_id: &str,
        bundle: &str,
        permission: &str,
        granted: bool,
    ) -> CoreResult<()> {
        management::set_bundle_permission(
            &self.current_toolchain(),
            device_id,
            bundle,
            permission,
            granted,
        )
    }
    fn apply_device_appearance(
        &self,
        device_id: &str,
        appearance: open_deveco_core::DeviceAppearance,
    ) -> CoreResult<()> {
        if let Some(posture) = appearance.fold_posture {
            use open_deveco_core::{EmulatorControl, EmulatorFoldState, EmulatorService};
            let inventory = self.emulators.inventory();
            if let Some(guest) = inventory.instances.iter().find(|i| {
                i.hdc_port
                    .is_some_and(|port| device_id == format!("127.0.0.1:{port}"))
            }) {
                let fold = match posture {
                    open_deveco_core::DeviceFoldPosture::Unfolded => EmulatorFoldState::Open,
                    open_deveco_core::DeviceFoldPosture::HalfFolded => EmulatorFoldState::HalfOpen,
                    open_deveco_core::DeviceFoldPosture::Folded => EmulatorFoldState::Closed,
                };
                if let Ok(caps) = self.emulators.capabilities(&guest.id)
                    && caps.folds.contains(&fold)
                {
                    self.emulators
                        .control(&guest.id, EmulatorControl::SetFoldState(fold))?;
                    let rest = open_deveco_core::DeviceAppearance {
                        fold_posture: None,
                        ..appearance
                    };
                    if rest.color_mode.is_none() && rest.font_scale.is_none() {
                        return Ok(());
                    }
                    return management::apply_appearance(
                        &self.current_toolchain(),
                        device_id,
                        rest,
                    );
                }
            }
        }
        management::apply_appearance(&self.current_toolchain(), device_id, appearance)
    }
    fn view_debugging_enabled(
        &self,
        device_id: &str,
        feature: open_deveco_core::ViewDebuggingFeature,
    ) -> CoreResult<bool> {
        view_debugging::query(&self.current_toolchain(), device_id, feature)
    }
    fn set_view_debugging(
        &self,
        device_id: &str,
        feature: open_deveco_core::ViewDebuggingFeature,
        enabled: bool,
    ) -> CoreResult<()> {
        view_debugging::set(&self.current_toolchain(), device_id, feature, enabled)
    }
    fn take_screenshot(&self, device_id: &str) -> CoreResult<DeviceScreen> {
        screen::capture(&self.current_toolchain(), device_id)
    }
    fn save_device_screenshot(&self, device_id: &str, local: &Path) -> CoreResult<DeviceScreen> {
        screen::save(local, self.take_screenshot(device_id)?)
    }
    fn mirror_device_screen(
        &self,
        device_id: &str,
        recording: Option<&Path>,
        present: &mut dyn FnMut(DeviceScreen) -> bool,
    ) -> CoreResult<()> {
        screen::mirror(&self.current_toolchain(), device_id, recording, present)
    }
    fn send_device_input(&self, device_id: &str, input: DeviceInput) -> CoreResult<()> {
        if input == DeviceInput::Key(open_deveco_core::DeviceKey::Rotate) {
            use open_deveco_core::{EmulatorControl, EmulatorService};
            let inventory = self.emulators.inventory();
            if let Some(guest) = inventory.instances.iter().find(|i| {
                i.hdc_port
                    .is_some_and(|port| device_id == format!("127.0.0.1:{port}"))
            }) {
                return self
                    .emulators
                    .control(&guest.id, EmulatorControl::Rotate { clockwise: true });
            }
            return emulator::rotate_display(&self.current_toolchain(), device_id);
        }
        screen::input(&self.current_toolchain(), device_id, input)
    }
    fn signing_udid(&self, device_id: &str) -> CoreResult<String> {
        hdc::signing_udid(&self.current_toolchain(), device_id)
    }
    fn apply_patch(&self, device_id: &str, patch: &Path) -> CoreResult<()> {
        hdc::apply_patch(&self.current_toolchain(), device_id, patch)
    }
    fn install_package(&self, device_id: &str, package_path: &Path) -> CoreResult<()> {
        self.install_packages(device_id, &[package_path.to_owned()], true, &[])
    }

    fn install_packages(
        &self,
        device_id: &str,
        packages: &[PathBuf],
        replace: bool,
        flags: &[String],
    ) -> CoreResult<()> {
        hdc::install_packages(
            &self.current_toolchain(),
            device_id,
            packages,
            replace,
            flags,
        )
    }

    fn launch_ability(&self, config: &LaunchConfig) -> CoreResult<String> {
        self.launches.start(&self.current_toolchain(), config)
    }

    fn drain_launch_messages(&self) -> Vec<String> {
        self.launches.drain()
    }

    fn port_forward(&self, device_id: &str, local: &str, remote: &str) -> CoreResult<()> {
        hdc::port_forward(&self.current_toolchain(), device_id, local, remote)
    }

    fn hdc_executable(&self, toolchain: &ToolchainSettings) -> CoreResult<std::path::PathBuf> {
        hdc::resolve_hdc(toolchain)
    }

    fn remove_port_forward(&self, device_id: &str, local: &str, remote: &str) -> CoreResult<()> {
        hdc::run_hdc(
            &self.current_toolchain(),
            &["-t", device_id, "fport", "rm", local, remote].map(String::from),
        )?;
        Ok(())
    }

    fn resolve_pid(&self, device_id: &str, bundle_name: &str) -> CoreResult<Option<u32>> {
        hdc::resolve_pid(&self.current_toolchain(), device_id, bundle_name)
    }

    fn run_identity(&self, device: &str, bundle: &str, pid: u32) -> Option<u64> {
        self.launches.identity(device, bundle, pid)
    }

    fn stop_run_if_current(
        &self,
        device: &str,
        bundle: &str,
        pid: u32,
        identity: u64,
        cancelled: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<bool> {
        self.launches.stop_current(
            &self.current_toolchain(),
            device,
            bundle,
            pid,
            identity,
            cancelled,
        )
    }

    fn supports_run_log(&self) -> bool {
        true
    }

    fn open_run_log(
        &self,
        device: &str,
        pid: u32,
    ) -> CoreResult<Box<dyn open_deveco_core::services::RunLogStream>> {
        debug::device(device)?;
        if pid == 0 {
            return Err(open_deveco_core::CoreError::InvalidInput(
                "Invalid run PID".into(),
            ));
        }
        let stream = hilog::HiLogStream::new();
        stream.start(&self.current_toolchain(), device, Some(&pid.to_string()))?;
        Ok(Box::new(stream))
    }

    fn supports_hilog_sessions(&self) -> bool {
        true
    }

    fn open_hilog(
        &self,
        device: &str,
        options: open_deveco_core::hilog::HiLogOptions,
    ) -> CoreResult<Box<dyn open_deveco_core::services::HiLogSession>> {
        hilog::open(&self.current_toolchain(), device, options)
    }

    fn list_hilog_processes(
        &self,
        device: &str,
    ) -> CoreResult<Vec<open_deveco_core::DeviceProcessInfo>> {
        hilog::processes(&self.current_toolchain(), device)
    }

    fn clear_device_hilog(&self, device: &str) -> CoreResult<()> {
        hilog::clear(&self.current_toolchain(), device)
    }

    fn hilog_archives(&self, device: &str) -> CoreResult<Vec<open_deveco_core::DeviceFileEntry>> {
        hilog::archives(&self.current_toolchain(), device)
    }

    fn read_hilog_archive(
        &self,
        device: &str,
        archive: &open_deveco_core::DeviceFileEntry,
        capacity: usize,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<Vec<open_deveco_core::hilog::HiLogRecord>> {
        hilog::read_archive(&self.current_toolchain(), device, archive, capacity, cancel)
    }

    fn start_hilog(&self, device_id: &str, pid_or_tag: Option<&str>) -> CoreResult<()> {
        self.hilog
            .start(&self.current_toolchain(), device_id, pid_or_tag)
    }

    fn drain_hilog(&self) -> Vec<HiLogEntry> {
        self.hilog.drain()
    }

    fn stop_hilog(&self) -> CoreResult<()> {
        self.hilog.stop()
    }

    fn dump_ui_layout(&self, device_id: &str) -> CoreResult<Vec<UiInspectorNode>> {
        inspector::dump_ui_layout(&self.current_toolchain(), device_id)
    }

    fn watch_ui_inspector(
        &self,
        device_id: &str,
        pid: u32,
        options: &dyn Fn() -> Option<open_deveco_core::InspectorOptions>,
        present: &mut dyn FnMut(UiInspectorSnapshot, Option<String>),
    ) -> CoreResult<()> {
        inspector::watch(&self.current_toolchain(), device_id, pid, options, present)
    }
    fn load_ui_snapshot(&self, path: &Path) -> CoreResult<UiInspectorSnapshot> {
        inspector::load(path)
    }
    fn save_ui_snapshot(&self, path: &Path, snapshot: &UiInspectorSnapshot) -> CoreResult<()> {
        inspector::save(path, snapshot)
    }

    fn record_ui_test(
        &self,
        device_id: &str,
        scope: &str,
        stop: &std::sync::atomic::AtomicBool,
        cancel: &std::sync::atomic::AtomicBool,
        started: &mut dyn FnMut(),
    ) -> CoreResult<(String, usize)> {
        self.recordings.record(
            &self.current_toolchain(),
            device_id,
            scope,
            stop,
            cancel,
            started,
        )
    }

    fn replay_ui_test(
        &self,
        device_id: &str,
        scope: &str,
        token: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<()> {
        self.recordings
            .replay(&self.current_toolchain(), device_id, scope, token, cancel)
    }

    fn foreground_bundle(&self, id: &str) -> CoreResult<String> {
        quality::foreground(&acquisition::command(
            &self.current_toolchain(),
            id,
            &["shell", "aa", "dump", "-a"],
        )?)
    }
    fn display_density(&self, id: &str) -> CoreResult<f64> {
        quality::density(&acquisition::command(
            &self.current_toolchain(),
            id,
            &[
                "shell",
                "hidumper",
                "-s",
                "DisplayManagerService",
                "-a",
                "-a",
            ],
        )?)
    }
    fn render_tree(&self, id: &str) -> CoreResult<String> {
        acquisition::command(
            &self.current_toolchain(),
            id,
            &["shell", "hidumper", "-s", "RenderService", "-a", "RSTree"],
        )
    }
    fn sample_energy(
        &self,
        target: &open_deveco_core::ProfileTarget,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::energy::EnergyReading> {
        energy::sample(&self.current_toolchain(), target, cancel)
    }
    fn background_locks(&self, id: &str) -> CoreResult<String> {
        acquisition::command(
            &self.current_toolchain(),
            id,
            &["shell", "hidumper", "-s", "PowerManagerService", "-a", "-r"],
        )
    }
    fn fault_names(&self, id: &str) -> CoreResult<Vec<String>> {
        let raw = acquisition::command(
            &self.current_toolchain(),
            id,
            &["shell", "ls", "-1t", inspector::FAULTLOGGER_DIR],
        )?;
        quality::faults(&raw)
    }
    fn capture_ui_inspector(&self, device_id: &str) -> CoreResult<UiInspectorSnapshot> {
        let mut snapshot = inspector::capture_ui_inspector(&self.current_toolchain(), device_id)?;
        if let Some(plugins) = self
            .plugins
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            for action in open_deveco_core::plugin::device_inspector_actions(&plugins.catalog()) {
                if action.requires_selected_node {
                    continue;
                }
                if let Ok(decoration) = open_deveco_core::plugin::run_device_inspector_action(
                    &plugins, &action.id, device_id, &snapshot, None,
                ) {
                    snapshot.plugin_decorations.push(decoration);
                }
            }
        }
        Ok(snapshot)
    }

    fn read_fault_log_full(&self, device_id: &str, file_name: &str) -> CoreResult<String> {
        inspector::read_fault_log_full(&self.current_toolchain(), device_id, file_name)
    }

    fn pull_fault_logs(&self, device_id: &str, limit: usize) -> CoreResult<Vec<FaultLogSummary>> {
        inspector::pull_fault_logs(&self.current_toolchain(), device_id, limit)
    }

    fn plugin_inspector_actions(&self) -> Vec<open_deveco_core::plugin::DeviceInspectorActionSpec> {
        let Some(plugins) = self
            .plugins
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        else {
            return Vec::new();
        };
        open_deveco_core::plugin::device_inspector_actions(&plugins.catalog())
    }

    fn run_plugin_inspector_action(
        &self,
        action_id: &str,
        device_id: &str,
        snapshot: &UiInspectorSnapshot,
        selected_node: Option<&UiInspectorNode>,
    ) -> CoreResult<open_deveco_core::plugin::PluginDeviceDecoration> {
        let plugins = self
            .plugins
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or(open_deveco_core::CoreError::NotImplemented(
                "plugin host not attached",
            ))?;
        open_deveco_core::plugin::run_device_inspector_action(
            &plugins,
            action_id,
            device_id,
            snapshot,
            selected_node,
        )
        .map_err(open_deveco_core::CoreError::InvalidInput)
    }
}

#[cfg(test)]
mod tests {
    use open_deveco_core::{CoreError, DeviceState, HiLogLevel};

    use super::*;

    #[test]
    fn parses_hdc_list_targets_variants() {
        assert!(hdc::parse_list_targets("[Empty]\n[Empty]\r\thdc\n").is_empty());

        let sample = "\
            127.0.0.1:5555\tTCP\tConnected\tlocalhost\n\
            FMR0224810001234\tUSB\tUnauthorized\tlocal\n\
            ABC99887766\tUSB\tOffline\tlocal\n";
        let devices = hdc::parse_list_targets(sample);
        assert_eq!(devices.len(), 3);
        assert!(devices[0].is_emulator);
        assert_eq!(devices[0].state, DeviceState::Online);
        assert!(!devices[1].is_emulator);
        assert_eq!(devices[1].state, DeviceState::Unauthorized);
        assert_eq!(devices[2].state, DeviceState::Offline);
    }

    #[test]
    fn detects_hdc_failure_messages() {
        assert!(hdc::check_hdc_output_error("[Fail]ExecuteCommand need connect-key", "").is_some());
        assert!(hdc::check_hdc_output_error("msg:error: failed to install bundle", "").is_some());
        assert!(hdc::check_hdc_output_error("App install path:/data/local/tmp/entry.hap, queuesize:0, msg:install bundle successfully.", "").is_none());
    }

    #[test]
    fn parses_structured_hilog_lines() {
        let entry = hilog::parse_hilog_line(
            "12-16 09:42:10.123  1234  5678 E A03d00/JSApp: Uncaught TypeError: x is undefined",
        )
        .expect("should parse hilog line");
        assert_eq!(entry.timestamp, "12-16 09:42:10.123");
        assert_eq!(entry.pid, 1234);
        assert_eq!(entry.tid, 5678);
        assert_eq!(entry.level, HiLogLevel::Error);
        assert_eq!(entry.domain, "A03d00");
        assert_eq!(entry.tag, "JSApp");
        assert_eq!(entry.message, "Uncaught TypeError: x is undefined");
    }

    #[test]
    fn list_devices_gracefully_returns_empty_without_hdc() {
        let dm = DeviceManager::new();
        dm.configure_toolchain(&ToolchainSettings {
            hdc_path: Some("/nonexistent/bin/hdc".to_owned()),
            ..ToolchainSettings::default()
        });
        assert!(
            dm.list_devices()
                .expect("missing hdc should not panic")
                .is_empty()
        );
    }

    #[test]
    fn builds_debug_launch_args_and_parses_pidof() {
        let args = hdc::build_launch_args(&LaunchConfig {
            device_id: "emulator-5554".into(),
            bundle_name: "com.example.app".into(),
            ability_name: "EntryAbility".into(),
            module_name: Some("entry".into()),
            debug_mode: true,
            auto_webview: false,
            allow_multiple: false,
            launch_args: vec!["--ps".into(), "flavor".into(), "pro".into()],
        });
        assert!(args.contains(&"-D".to_owned()));
        assert_eq!(&args[args.len() - 3..], ["--ps", "flavor", "pro"]);
        assert_eq!(hdc::parse_pidof_output("  4321  4322\n"), Some(4321));
        assert_eq!(hdc::parse_pidof_output(""), None);
    }

    #[test]
    fn dump_ui_layout_and_pull_fault_logs_fail_cleanly_without_hdc() {
        let dm = DeviceManager::new();
        dm.configure_toolchain(&ToolchainSettings {
            hdc_path: Some("/nonexistent/bin/hdc".to_owned()),
            ..ToolchainSettings::default()
        });

        let layout_err = dm
            .dump_ui_layout("emulator-5554")
            .expect_err("missing hdc should return ProcessFailed");
        assert!(matches!(layout_err, CoreError::ProcessFailed(_)));

        let fault_err = dm
            .pull_fault_logs("emulator-5554", 5)
            .expect_err("missing hdc should return ProcessFailed");
        assert!(matches!(fault_err, CoreError::ProcessFailed(_)));

        assert!(
            dm.pull_fault_logs("emulator-5554", 0)
                .expect("zero limit should return empty")
                .is_empty()
        );
    }

    #[cfg(unix)]
    #[test]
    fn device_manager_dumps_layout_and_pulls_fault_logs_with_mock_hdc() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "opendeveco_mock_hdc_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let mock_hdc = dir.join("hdc");

        let script = r#"#!/bin/sh
cmd="$*"
case "$cmd" in
  *"-t patch-"*)
    printf '%s\n' "$cmd" >> "$0.log"
    case "$cmd" in
      *"patch-bad shell bm quickfix"*) echo "apply quickfix unsuccessful";;
      *"shell bm quickfix -a -f "*) echo "apply quickfix success.";;
    esac
    exit 0
    ;;
  *"-t no-device "*)
    echo "[Fail]ExecuteCommand need connect-key"
    exit 0
    ;;
  *"-t uitest-missing shell uitest dumpLayout"*)
    echo "sh: uitest: inaccessible or not found"
    exit 0
    ;;
  *"-t no-faults shell ls -1t /data/log/faultlog/faultlogger"*)
    echo "ls: /data/log/faultlog/faultlogger: No such file or directory"
    exit 1
    ;;
  *"shell uitest dumpLayout -p /data/local/tmp/opendeveco_layout.json"*)
    echo "DumpLayout saved to:/data/local/tmp/opendeveco_layout.json"
    exit 0
    ;;
  *"shell cat /data/local/tmp/opendeveco_layout.json"*)
    printf '%s\n' '{"attributes":{"id":"root","type":"Column","bounds":"[0,0][1080,2400]","clickable":"false","visible":"true"},"children":[{"attributes":{"id":"err_lbl","type":"Text","text":"Error: failed to connect","bounds":"[10,20][300,80]","clickable":"true","visible":"true"},"children":[]}]}'
    exit 0
    ;;
  *"shell ls -la '/data/test' && echo __ode_success")
    echo "-rw-r--r-- 1 root root 5 2026-01-02 03:04 my file.txt"
    echo "__ode_success"
    exit 0
    ;;
  *"shell [ -f '/data/test/my file.txt' "*)
    echo 5
    echo "__ode_success"
    exit 0
    ;;
  *"file recv /data/test/my file.txt "*)
    test "$5" = "/data/test/my file.txt" || exit 1
    printf 'hello' > "$6"
    exit 0
    ;;
  *"shell bm dump -a")
    echo 'ID: 100:'
    echo '  com.example.demo'
    exit 0
    ;;
  *"shell uitest uiInput click 1 1")
    exit 0
    ;;
  *"shell snapshot_display -f /data/local/tmp/opendeveco_screen_"*)
    printf '%s\n' "$cmd" >> "$0.log"
    echo "snapshot_display save to /data/local/tmp/opendeveco_screen_"
    exit 0
    ;;
  *"file recv /data/local/tmp/opendeveco_screen_"*)
    printf '%s\n' "$cmd" >> "$0.log"
    dest="${cmd##* }"
    cp "$0.fixture.png" "$dest"
    exit 0
    ;;
  *"shell rm -f /data/local/tmp/opendeveco_screen_"*)
    printf '%s\n' "$cmd" >> "$0.log"
    exit 0
    ;;
  *"shell ls -1t /data/log/faultlog/faultlogger"*)
    printf '%s\n' 'jscrash-com.example.app-20010045-20261216094210'
    printf '%s\n' 'cppcrash-render-1003-20261216093005'
    exit 0
    ;;
  *"shell cat /data/log/faultlog/faultlogger/jscrash-com.example.app-20010045-20261216094210"*)
    i=0
    while [ "$i" -lt 45 ]; do echo "Frame $i"; i=$((i+1)); done
    exit 0
    ;;
  *"shell head -n 40 /data/log/faultlog/faultlogger/jscrash-com.example.app-20010045-20261216094210"*)
    printf '%s\n' 'Module name:com.example.app'
    printf '%s\n' 'Reason:TypeError'
    printf '%s\n' 'Error message:failed to read property'
    exit 0
    ;;
  *"shell head -n 40 /data/log/faultlog/faultlogger/cppcrash-render-1003-20261216093005"*)
    printf '%s\n' 'Process name:render'
    printf '%s\n' 'Reason:Signal:SIGSEGV'
    exit 0
    ;;
  *)
    echo "[Fail]unexpected command: $cmd"
    exit 1
    ;;
esac
"#;
        std::fs::write(&mock_hdc, script).expect("write mock hdc");
        let mut perms = std::fs::metadata(&mock_hdc).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_hdc, perms).expect("chmod mock hdc");

        let dm = DeviceManager::new();
        dm.configure_toolchain(&ToolchainSettings {
            hdc_path: Some(mock_hdc.display().to_string()),
            ..ToolchainSettings::default()
        });

        let patch = dir.join("my patch.hqf");
        std::fs::write(&patch, b"fixture").unwrap();
        dm.apply_patch("patch-ok", &patch).unwrap();
        assert!(dm.apply_patch("patch-bad", &patch).is_err());
        let calls = std::fs::read_to_string(dir.join("hdc.log")).unwrap();
        let lines = calls.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 6);
        for chunk in lines.as_chunks::<3>().0 {
            let remote = chunk[0].split_whitespace().next_back().unwrap();
            assert!(chunk[0].contains("file send ") && remote.starts_with("/data/local/tmp/ode-"));
            assert!(chunk[1].ends_with(&format!("shell bm quickfix -a -f {remote}")));
            assert!(chunk[2].ends_with(&format!("shell rm -f {remote}")));
        }

        let nodes = dm
            .dump_ui_layout("dev-mock")
            .expect("mock dump_ui_layout should succeed");
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[1].text, "Error: failed to connect");
        assert!(nodes[1].clickable);

        let fixture = dir.join("fixture.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([12, 34, 56, 255]))
            .save(&fixture)
            .expect("write fixture png");
        std::fs::copy(&fixture, format!("{}.fixture.png", mock_hdc.display()))
            .expect("copy fixture for mock hdc");
        let snapshot = dm
            .capture_ui_inspector("dev-mock")
            .expect("mock capture_ui_inspector should succeed");
        assert_eq!(snapshot.nodes.len(), 2);
        assert_eq!((snapshot.screen_width, snapshot.screen_height), (2, 2));
        assert!(snapshot.captured_at_ms > 0);
        let png = snapshot.screenshot_png.expect("screenshot png");
        let decoded = image::load_from_memory(&png).expect("decode png");
        assert_eq!(decoded.to_rgba8().get_pixel(0, 0).0, [12, 34, 56, 255]);
        let calls = std::fs::read_to_string(format!("{}.log", mock_hdc.display())).unwrap();
        assert!(calls.contains("snapshot_display"));
        assert!(calls.contains("file recv /data/local/tmp/opendeveco_screen_"));
        assert!(calls.contains("shell rm -f /data/local/tmp/opendeveco_screen_"));

        let target = "dev-mock";
        let screenshot = dm.take_screenshot(target).unwrap();
        assert_eq!((screenshot.width, screenshot.height), (2, 2));
        let captured = dir.join("captured.png");
        assert_eq!(
            dm.save_device_screenshot(target, &captured).unwrap(),
            screenshot
        );
        assert_eq!(std::fs::read(captured).unwrap(), screenshot.png);
        let gif = dir.join("recording.gif");
        let mut frames = 0;
        dm.mirror_device_screen(target, Some(&gif), &mut |frame| {
            assert_eq!(frame, screenshot);
            frames += 1;
            false
        })
        .unwrap();
        assert_eq!(frames, 1);
        assert_eq!(image::open(gif).unwrap().width(), 2);
        dm.send_device_input(target, DeviceInput::Tap(1, 1))
            .unwrap();
        let files = dm.list_device_files(target, "/data/test").unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(
            dm.preview_device_file(target, &files[0].path).unwrap(),
            DeviceFilePreview::Text("hello".into())
        );
        let download = dir.join("saved artifact.txt");
        dm.pull_device_file(target, &files[0].path, &download)
            .unwrap();
        assert_eq!(std::fs::read(download).unwrap(), b"hello");
        assert_eq!(
            dm.list_installed_bundles(target).unwrap(),
            ["com.example.demo"]
        );

        let logs = dm
            .pull_fault_logs("dev-mock", 1)
            .expect("mock pull_fault_logs should succeed");
        assert_eq!(logs.len(), 1);
        let full = dm.read_fault_log_full("dev-mock", &logs[0].name).unwrap();
        assert_eq!(full.lines().last(), Some("Frame 44"));
        for bad in [
            "jscrash-../etc",
            "cppcrash-x;id",
            "appfreeze-$(id)",
            "unknown",
            "jscrash-a b",
        ] {
            assert!(matches!(
                dm.read_fault_log_full("dev-mock", bad),
                Err(CoreError::InvalidInput(_))
            ));
        }
        assert_eq!(logs[0].kind, "jscrash");
        assert_eq!(logs[0].timestamp, "2026-12-16 09:42:10");
        assert_eq!(
            logs[0].summary,
            "[com.example.app] TypeError: failed to read property"
        );

        assert!(matches!(
            dm.dump_ui_layout("no-device"),
            Err(CoreError::ProcessFailed(_))
        ));
        assert!(matches!(
            dm.dump_ui_layout("uitest-missing"),
            Err(CoreError::ProcessFailed(_))
        ));
        assert!(matches!(
            dm.pull_fault_logs("no-device", 5),
            Err(CoreError::ProcessFailed(_))
        ));
        assert!(
            dm.pull_fault_logs("no-faults", 5)
                .expect("missing faultlogger dir should return empty vec")
                .is_empty()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plugin_inspector_actions_execute_and_respect_permissions() {
        use open_deveco_core::plugin::{
            Catalog, Extension, POINT_DEVICE_INSPECTOR_ACTION, PluginInfo, PluginService, Request,
            Response,
        };
        struct InspectorPlugins(Catalog);
        impl PluginService for InspectorPlugins {
            fn catalog(&self) -> std::sync::Arc<Catalog> {
                std::sync::Arc::new(self.0.clone())
            }
            fn invoke(&self, request: Request) -> Result<Response, String> {
                assert_eq!(request.command, "dev.inspect.highlight");
                Ok(Response {
                    data: serde_json::json!({
                        "summary": "Node uses 4K image",
                        "status_badge": "Audit",
                        "highlights": ["hero_img"],
                        "attributes": [["plugin.imageAudit", "oversized"]]
                    }),
                    ..Default::default()
                })
            }
        }
        let dm = DeviceManager::new();
        dm.attach_plugins(std::sync::Arc::new(InspectorPlugins(Catalog {
            generation: 1,
            plugins: vec![PluginInfo {
                id: "dev.inspect".into(),
                enabled: true,
                permissions: vec!["extension.device.inspectorAction".into()],
                ..Default::default()
            }],
            extensions: vec![Extension {
                id: "dev.inspect.highlight".into(),
                plugin_id: "dev.inspect".into(),
                point: POINT_DEVICE_INSPECTOR_ACTION.into(),
                version: 1,
                executable: true,
                config: serde_json::json!({"title": "Audit Image", "widget_types": ["Image"]}),
            }],
            ..Default::default()
        })));
        let actions = dm.plugin_inspector_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].title, "Audit Image");
        let node = UiInspectorNode {
            id: "hero_img".into(),
            widget_type: "Image".into(),
            ..Default::default()
        };
        let snap = UiInspectorSnapshot {
            nodes: vec![node.clone()],
            ..Default::default()
        };
        let dec = dm
            .run_plugin_inspector_action("dev.inspect.highlight", "dev-1", &snap, Some(&node))
            .unwrap();
        assert_eq!(dec.highlights, vec!["hero_img"]);
        assert_eq!(
            dec.attributes,
            vec![("plugin.imageAudit".into(), "oversized".into())]
        );
    }
}
