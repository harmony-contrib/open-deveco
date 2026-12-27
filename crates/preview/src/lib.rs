//! `open-deveco-preview` 独立 ArkUI 实时预览引擎模块。
//!
//! 负责探测 OpenHarmony/HarmonyOS SDK 中的 `rich_previewer` / `lite_previewer`、
//! 维护预览会话运行状态与入口文件，并将 ArkTS `.ets` 源码解析为结构化
//! `PreviewSnapshot` 组件树（状态变量、嵌套深度与链式修饰符属性），供 UI 层消费。

mod mock;
pub mod parser;
mod project;
mod protocol;
mod quick;
mod session;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use open_deveco_core::{
    CoreError, CoreResult, PreviewDeviceProfile, PreviewInputEvent, PreviewReload, PreviewRequest,
    PreviewService, PreviewSnapshot, PreviewState, PreviewUpdate, ToolchainSettings,
};

use open_deveco_core::{DapService, DebugSessionConfig, PreviewDebugTarget};
use session::{Build, Session};

const PREVIEWER_REL_DIRS: &[&str] = &[
    "ide/tools/previewer",
    "toolchains/previewer",
    "toolchains",
    "previewer/common/bin",
    "previewer/bin",
    "previewer",
    "default/openharmony/ide/tools/previewer",
    "default/openharmony/toolchains/previewer",
    "default/openharmony/toolchains",
    "default/openharmony/previewer/common/bin",
    "default/openharmony/previewer/bin",
    "default/openharmony/previewer",
    "default/hms/ide/tools/previewer",
    "default/hms/toolchains/previewer",
    "default/hms/toolchains",
    "default/hms/previewer/common/bin",
    "default/hms/previewer",
    "openharmony/ide/tools/previewer",
    "openharmony/toolchains/previewer",
    "openharmony/toolchains",
    "openharmony/previewer/common/bin",
    "openharmony/previewer",
    "hms/ide/tools/previewer",
    "hms/toolchains/previewer",
    "hms/previewer/common/bin",
    "",
];

const API_SUBDIR_SUFFIXES: &[&str] = &[
    "ide/tools/previewer",
    "toolchains/previewer",
    "toolchains",
    "previewer/common/bin",
    "previewer",
];

#[derive(Debug)]
struct PreviewRuntimeState {
    state: PreviewState,
    entry_file: Option<PathBuf>,
    last_snapshot: Option<PreviewSnapshot>,
    sdk: ToolchainSettings,
    sessions: Vec<Session>,
    build: Option<Arc<Build>>,
    request: Option<PreviewRequest>,
}

impl Default for PreviewRuntimeState {
    fn default() -> Self {
        Self {
            state: PreviewState::Stopped,
            entry_file: None,
            last_snapshot: None,
            sdk: Default::default(),
            sessions: vec![],
            build: None,
            request: None,
        }
    }
}

/// ArkUI 结构化实时预览引擎与 SDK Previewer 适配器。
#[derive(Default)]
pub struct ArkPreviewService {
    dap: Option<Arc<dyn DapService>>,
    in_process_only: bool,
    runtime: Mutex<PreviewRuntimeState>,
    plugins: Option<Arc<dyn open_deveco_core::plugin::PluginService>>,
}

/// 向后兼容旧占位类型名。
pub type PlaceholderPreviewService = ArkPreviewService;

impl std::fmt::Debug for ArkPreviewService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArkPreviewService").finish_non_exhaustive()
    }
}
impl ArkPreviewService {
    fn start_request(
        &self,
        request: PreviewRequest,
        profiles: &[PreviewDeviceProfile],
        mode: PreviewReload,
        mut debug: Option<session::DebugRequest>,
    ) -> CoreResult<()> {
        if request.entry_file.as_os_str().is_empty()
            || !(1..=4).contains(&profiles.len())
            || profiles.iter().any(|p| !p.valid())
        {
            return Err(CoreError::InvalidInput(
                "expected one to four valid preview profiles".into(),
            ));
        }
        let lite = request
            .entry_file
            .extension()
            .is_some_and(|s| s == "js" || s == "hml");
        if lite && profiles.len() != 1 {
            return Err(CoreError::NotImplemented("multiple Lite profiles"));
        }
        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        let same = rt.request.as_ref().is_some_and(|prev| {
            prev.entry_file == request.entry_file
                && prev.root == request.root
                && prev.variant == request.variant
                && prev.toolchain == request.toolchain
                && prev.target.component == request.target.component
                && prev.target.card == request.target.card
        });
        if self
            .session_engine(&request.toolchain, &request.entry_file)
            .is_some()
        {
            let reuse = same
                && mode == PreviewReload::Profiles
                && rt
                    .sessions
                    .iter()
                    .any(|s| s.state() == Some(PreviewState::Running));
            let build = if reuse {
                rt.build.clone().expect("running preview has a build")
            } else {
                Arc::new(rt.build.as_deref().map(Build::next).unwrap_or_default())
            };
            rt.sessions.truncate(profiles.len());
            let fail = |e: std::io::Error| CoreError::ProcessFailed(e.to_string());
            for (index, profile) in profiles.iter().enumerate() {
                let mut req = request.clone();
                req.target.profile = profile.clone();
                if index == rt.sessions.len() {
                    rt.sessions.push(Session::new().map_err(fail)?);
                }
                let session = &mut rt.sessions[index];
                if (session.target().is_none() || mode == PreviewReload::Live)
                    && same
                    && !lite
                    && mode != PreviewReload::Build
                    && session.update(&req, &build)
                {
                    continue;
                }
                session
                    .start(req, build.clone(), debug.take())
                    .map_err(fail)?;
            }
            rt.build = Some(build);
            rt.state = PreviewState::Starting;
        } else if debug.is_some() {
            return Err(CoreError::InvalidInput(
                "Previewer (Debug) requires a Stage SDK Previewer".into(),
            ));
        } else {
            rt.sessions.clear();
            rt.build = None;
            rt.state = PreviewState::Running;
        }
        rt.entry_file = Some(request.entry_file.clone());
        rt.request = Some(request);
        Ok(())
    }

    pub fn with_debugger(dap: Arc<dyn DapService>) -> Self {
        Self {
            dap: Some(dap),
            ..Default::default()
        }
    }

    pub fn with_plugins(
        mut self,
        plugins: Arc<dyn open_deveco_core::plugin::PluginService>,
    ) -> Self {
        self.plugins = Some(plugins);
        self
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// Use only the structured ArkUI renderer, even when an SDK path is configured.
    pub fn in_process() -> Self {
        Self {
            in_process_only: true,
            ..Self::default()
        }
    }

    fn session_engine(&self, toolchain: &ToolchainSettings, entry: &Path) -> Option<PathBuf> {
        if self.in_process_only {
            return None;
        }
        Self::engine(toolchain, entry)
    }

    /// 返回当前正在预览的入口文件路径（若预览处于停止状态则为 `None`）。
    pub fn active_entry_file(&self) -> Option<PathBuf> {
        self.runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry_file
            .clone()
    }

    /// 返回最近一次渲染的预览快照缓存。
    pub fn last_snapshot(&self) -> Option<PreviewSnapshot> {
        self.runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_snapshot
            .clone()
    }

    /// 探测 `toolchain.sdk_path` 下是否存在 `rich_previewer` 或 `lite_previewer`。
    pub fn detect_previewer(toolchain: &ToolchainSettings) -> Option<PathBuf> {
        Self::find_engine(toolchain, false)
    }
    fn engine(toolchain: &ToolchainSettings, entry: &Path) -> Option<PathBuf> {
        let lite = entry
            .extension()
            .is_some_and(|ext| matches!(ext.to_str(), Some("js" | "hml")));
        Self::find_engine(toolchain, lite).filter(|p| {
            lite == matches!(
                p.file_stem().and_then(|s| s.to_str()),
                Some("Simulator" | "lite_previewer")
            )
        })
    }
    fn find_engine(toolchain: &ToolchainSettings, prefer_lite: bool) -> Option<PathBuf> {
        let sdk = toolchain
            .sdk_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let sdk_root = Path::new(sdk);

        if sdk_root.is_file() {
            let stem = sdk_root.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(
                stem,
                "rich_previewer" | "lite_previewer" | "Previewer" | "Simulator"
            ) {
                return Some(sdk_root.to_path_buf());
            }
            return None;
        }

        if !sdk_root.is_dir() {
            return None;
        }

        let rich_names: &[&str] = &["Previewer", "rich_previewer"];
        let lite_names: &[&str] = &["Simulator", "lite_previewer"];
        let mut candidate_dirs: Vec<PathBuf> = PREVIEWER_REL_DIRS
            .iter()
            .map(|rel| {
                if rel.is_empty() {
                    sdk_root.to_path_buf()
                } else {
                    sdk_root.join(rel)
                }
            })
            .collect();

        // 兼容指向多 API 版本根目录（如 `<sdk>/12/previewer/...`）
        if let Ok(entries) = fs::read_dir(sdk_root) {
            let mut subdirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            subdirs.sort();
            for sub in subdirs {
                for suffix in API_SUBDIR_SUFFIXES {
                    candidate_dirs.push(sub.join(suffix));
                }
            }
        }

        for dir in candidate_dirs.clone() {
            if dir.ends_with("previewer") {
                candidate_dirs.push(dir.join("liteWearable/bin"));
            }
        }
        let order = if prefer_lite {
            [lite_names, rich_names]
        } else {
            [rich_names, lite_names]
        };
        if let Some(explicit) = toolchain
            .previewer_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let path = Path::new(explicit);
            if path.is_file() {
                return Some(path.to_path_buf());
            }
            if path.is_dir() {
                for names in order {
                    for name in names {
                        let candidate = path.join(name);
                        for candidate in [
                            candidate.with_extension(std::env::consts::EXE_EXTENSION),
                            candidate,
                        ] {
                            if candidate.is_file() {
                                return Some(candidate);
                            }
                        }
                    }
                }
            }
        }
        for names in order {
            for dir in &candidate_dirs {
                for name in names {
                    let candidate = dir.join(name);
                    for path in [
                        candidate.with_extension(std::env::consts::EXE_EXTENSION),
                        candidate,
                    ] {
                        if path.is_file() {
                            return Some(path);
                        }
                    }
                }
            }
        }

        None
    }
}

impl PreviewService for ArkPreviewService {
    fn name(&self) -> &'static str {
        "preview-service(arkui-ast+rich)"
    }

    fn state(&self) -> PreviewState {
        let rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        rt.sessions
            .first()
            .and_then(Session::state)
            .unwrap_or(rt.state)
    }

    fn start_preview(&self, entry_file: &Path) -> CoreResult<()> {
        if entry_file.as_os_str().is_empty() {
            return Err(CoreError::InvalidInput(
                "preview entry file path cannot be empty".to_owned(),
            ));
        }

        let (toolchain, target) = {
            let rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            (
                rt.sdk.clone(),
                rt.last_snapshot
                    .as_ref()
                    .filter(|s| s.entry_file == entry_file)
                    .and_then(|s| s.targets.first())
                    .cloned()
                    .unwrap_or_default(),
            )
        };
        let root = entry_file
            .ancestors()
            .find(|dir| {
                dir.join("AppScope/app.json5").is_file()
                    || (dir.join("manifest.json").is_file() && dir.join("app.js").is_file())
            })
            .unwrap_or_else(|| entry_file.parent().unwrap_or(entry_file));
        self.reload_preview(PreviewRequest {
            variant: Default::default(),
            root: root.to_owned(),
            entry_file: entry_file.to_owned(),
            toolchain,
            target,
        })
    }

    fn reload_preview(&self, request: PreviewRequest) -> CoreResult<()> {
        let profile = request.target.profile.clone();
        self.reload_profiles(request, &[profile], PreviewReload::Build)
    }
    fn reload_profiles(
        &self,
        request: PreviewRequest,
        profiles: &[PreviewDeviceProfile],
        mode: PreviewReload,
    ) -> CoreResult<()> {
        self.start_request(request, profiles, mode, None)
    }
    fn start_debug_preview(
        &self,
        request: PreviewRequest,
        config: DebugSessionConfig,
    ) -> CoreResult<()> {
        let dap = self
            .dap
            .clone()
            .ok_or(CoreError::NotImplemented("Previewer (Debug)"))?;
        let profile = request.target.profile.clone();
        self.start_request(
            request,
            &[profile],
            PreviewReload::Build,
            Some(session::DebugRequest { dap, config }),
        )
    }
    fn preview_debug_target(&self) -> Option<PreviewDebugTarget> {
        self.runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sessions
            .first()
            .and_then(Session::target)
    }
    fn poll_preview(&self) -> PreviewUpdate {
        self.poll_profile(0).1
    }

    fn poll_profile(&self, index: usize) -> (PreviewState, PreviewUpdate) {
        let rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = rt.sessions.get(index) {
            (s.state().unwrap_or(rt.state), s.poll())
        } else {
            (
                if index == 0 {
                    rt.state
                } else {
                    PreviewState::Stopped
                },
                PreviewUpdate::default(),
            )
        }
    }
    fn send_input(&self, event: PreviewInputEvent) -> CoreResult<()> {
        self.send_profile_input(0, event)
    }
    fn send_profile_input(&self, index: usize, event: PreviewInputEvent) -> CoreResult<()> {
        let rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        let session = rt
            .sessions
            .get(index)
            .ok_or(CoreError::NotImplemented("structural preview input"))?;
        session
            .input(event)
            .map_err(|e| CoreError::ProcessFailed(e.to_string()))
    }
    fn save_preview_frame(
        &self,
        path: &Path,
        frame: &open_deveco_core::PreviewFrame,
    ) -> CoreResult<()> {
        if frame.width == 0
            || frame.height == 0
            || frame.width.max(frame.height) > 3000
            || frame.rgba.len() != (frame.width * frame.height * 4) as usize
        {
            return Err(CoreError::InvalidInput("invalid preview bitmap".into()));
        }
        image::save_buffer_with_format(
            path,
            &frame.rgba,
            frame.width,
            frame.height,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .map_err(|e| CoreError::ProcessFailed(e.to_string()))
    }
    fn create_preview_mocks(&self, root: &Path, entry: &Path) -> CoreResult<PathBuf> {
        mock::create(root, entry).map_err(|e| CoreError::InvalidInput(e.to_string()))
    }
    fn stop_preview(&self) -> CoreResult<()> {
        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        rt.sessions.clear();
        rt.build = None;
        rt.request = None;
        rt.state = PreviewState::Stopped;
        rt.entry_file = None;
        log::info!("ArkUI Previewer stopped");
        Ok(())
    }

    fn render_snapshot(
        &self,
        entry_file: &Path,
        source: Option<&str>,
        toolchain: &ToolchainSettings,
    ) -> CoreResult<PreviewSnapshot> {
        let owned_source: String;
        let content = match source {
            Some(s) => s,
            None => {
                if entry_file.as_os_str().is_empty() {
                    return Err(CoreError::InvalidInput(
                        "preview entry file path cannot be empty".to_owned(),
                    ));
                }
                owned_source = fs::read_to_string(entry_file).map_err(|err| {
                    CoreError::InvalidInput(format!(
                        "failed to read ArkTS entry file '{}': {err}",
                        entry_file.display()
                    ))
                })?;
                &owned_source
            }
        };

        let fallback_name = entry_file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Component");
        let (parsed, mut targets, components) = parser::parse_components(content, fallback_name);
        if entry_file
            .extension()
            .is_some_and(|ext| matches!(ext.to_str(), Some("js" | "hml")))
        {
            targets[0].profile = open_deveco_core::PreviewDeviceProfile::new(
                open_deveco_core::PreviewDevice::Wearable,
            );
        }
        let rich_previewer_path = self.session_engine(toolchain, entry_file);

        let notes = match &rich_previewer_path {
            Some(bin) => format!(
                "Parsed '{}' ({} nodes, {} state vars); previewer binary detected at {}",
                parsed.component_name,
                parsed.nodes.len(),
                parsed.state_vars.len(),
                bin.display()
            ),
            None => format!(
                "Parsed '{}' ({} nodes, {} state vars); rich_previewer not found in SDK path (using ArkUI AST structural preview)",
                parsed.component_name,
                parsed.nodes.len(),
                parsed.state_vars.len()
            ),
        };

        let mut snapshot = PreviewSnapshot {
            targets,
            entry_file: entry_file.to_path_buf(),
            component_name: parsed.component_name,
            state_vars: parsed.state_vars,
            nodes: parsed.nodes,
            components,
            rich_previewer_path,
            notes,
            plugin_extensions: Vec::new(),
        };
        if let Some(plugins) = &self.plugins {
            snapshot.plugin_extensions = open_deveco_core::plugin::run_preview_inspector_extensions(
                plugins, &snapshot, None,
            );
        }

        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        rt.sdk = toolchain.clone();
        rt.last_snapshot = Some(snapshot.clone());
        Ok(snapshot)
    }

    fn plugin_preview_extensions(&self) -> Vec<open_deveco_core::plugin::PreviewExtensionSpec> {
        let Some(plugins) = &self.plugins else {
            return Vec::new();
        };
        open_deveco_core::plugin::preview_inspector_extensions(&plugins.catalog())
    }

    fn inspect_with_plugins(
        &self,
        snapshot: &PreviewSnapshot,
        selected: Option<&open_deveco_core::PreviewNode>,
    ) -> Vec<open_deveco_core::plugin::PluginPreviewInspection> {
        let Some(plugins) = &self.plugins else {
            return Vec::new();
        };
        open_deveco_core::plugin::run_preview_inspector_extensions(plugins, snapshot, selected)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_preview_{tag}_{uniq}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn exports_sdk_pixels_and_rejects_incomplete_frames() {
        let service = ArkPreviewService::new();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("screen.png");
        let mut frame = open_deveco_core::PreviewFrame {
            version: 3,
            width: 1,
            height: 1,
            screen_width: 1,
            screen_height: 1,
            rgba: vec![12, 34, 56, 255].into(),
        };
        service.save_preview_frame(&path, &frame).unwrap();
        assert_eq!(
            image::open(&path).unwrap().to_rgba8().as_raw().as_slice(),
            &*frame.rgba
        );
        frame.width = 2;
        assert!(service.save_preview_frame(&path, &frame).is_err());
    }
    #[test]
    fn profile_limits_preserve_legacy_single_device_and_lite_behavior() {
        let preview = ArkPreviewService::new();
        let mut req = PreviewRequest {
            variant: Default::default(),
            root: ".".into(),
            entry_file: "Index.ets".into(),
            target: Default::default(),
            toolchain: Default::default(),
        };
        let mut devices = vec![PreviewDeviceProfile::default(); 5];
        let build = PreviewReload::Build;
        assert!(preview.reload_profiles(req.clone(), &[], build).is_err());
        assert!(
            preview
                .reload_profiles(req.clone(), &devices, build)
                .is_err()
        );
        devices.pop();
        devices[1].font_scale = 201;
        assert!(
            preview
                .reload_profiles(req.clone(), &devices, build)
                .is_err()
        );
        devices[1].font_scale = 200;
        devices[2].font_scale = 85;
        preview
            .reload_profiles(req.clone(), &devices, build)
            .unwrap();
        assert_eq!(preview.poll_profile(0).0, PreviewState::Running);
        assert_eq!(preview.poll_profile(4).0, PreviewState::Stopped);
        req.entry_file = "pages/index/index.hml".into();
        assert!(matches!(
            preview.reload_profiles(req.clone(), &devices, build),
            Err(CoreError::NotImplemented(_))
        ));
        preview.reload_preview(req).unwrap();
        preview.stop_preview().unwrap();
    }

    #[test]
    fn preview_lifecycle_tracks_state_and_entry_file() {
        let preview = PlaceholderPreviewService::new();
        assert_eq!(preview.name(), "preview-service(arkui-ast+rich)");
        assert_eq!(preview.state(), PreviewState::Stopped);
        assert!(preview.active_entry_file().is_none());

        let err = preview
            .start_preview(Path::new(""))
            .expect_err("empty path should fail");
        assert!(matches!(err, CoreError::InvalidInput(_)));

        let entry = Path::new("entry/src/main/ets/pages/Index.ets");
        preview.start_preview(entry).expect("start preview");
        assert_eq!(preview.state(), PreviewState::Running);
        assert_eq!(preview.active_entry_file().as_deref(), Some(entry));

        preview.stop_preview().expect("stop preview");
        assert_eq!(preview.state(), PreviewState::Stopped);
        assert!(preview.active_entry_file().is_none());
    }

    #[test]
    fn detects_rich_and_lite_previewer_in_sdk_paths() {
        let sdk = temp_dir("sdk");
        let rich_dir = sdk.join("default/openharmony/toolchains/previewer");
        fs::create_dir_all(&rich_dir).unwrap();
        let rich_bin = rich_dir.join("rich_previewer");
        fs::write(&rich_bin, b"stub").unwrap();

        let tc = ToolchainSettings {
            sdk_path: Some(sdk.display().to_string()),
            ..ToolchainSettings::default()
        };
        assert_eq!(
            ArkPreviewService::detect_previewer(&tc),
            Some(rich_bin.clone())
        );

        // 验证当仅存在 lite_previewer 时回退探测成功
        let _ = fs::remove_file(&rich_bin);
        let lite_dir = sdk.join("ide/tools/previewer");
        fs::create_dir_all(&lite_dir).unwrap();
        let lite_bin = lite_dir.join("lite_previewer");
        fs::write(&lite_bin, b"stub").unwrap();
        assert_eq!(ArkPreviewService::detect_previewer(&tc), Some(lite_bin));

        // 空 sdk_path 返回 None
        assert_eq!(
            ArkPreviewService::detect_previewer(&ToolchainSettings::default()),
            None
        );

        let _ = fs::remove_dir_all(&sdk);
    }

    #[test]
    fn parses_component_state_vars_nested_nodes_and_modifiers() {
        let src = r#"
@Component
struct HelperCard {
  build() {
    Text('Helper')
  }
}

@Entry
@Component
struct Index {
  @State message: string = 'Hello Open-DevEco';
  @Prop count: number = 3
  @Link active: boolean;
  private ignoredField: string = 'skip';

  build() {
    Column({ space: 12 }) {
      // 文本节点与链式字体修饰符
      Text(this.message)
        .fontSize(24)
        .fontColor('#182431')
        .fontWeight(FontWeight.Bold)
      Row({ space: 8 }) {
        Stack() {
          Image($r('app.media.icon'))
            .width(48)
            .height(48)
          Text('Badge')
            .fontSize(12)
        }
        Button('Submit')
          .width('60%')
          .height(44)
          .backgroundColor('#0A59F7')
          .padding({ left: 16, right: 16 })
          .margin({ top: 8 })
      }
      .width('100%')
      .padding(12)
      List({ space: 4 }) {
        ListItem() {
          Flex() {
            TextInput({ placeholder: 'Name' })
            Toggle({ type: ToggleType.Switch, isOn: true })
          }
        }
      }
      Scroll() {
        Progress({ value: 50, total: 100 })
      }
      Divider()
    }
    .width('100%')
    .height('100%')
    .backgroundColor('#F1F3F5')
    .margin(4)
  }
}
"#;

        let preview = ArkPreviewService::new();
        let snap = preview
            .render_snapshot(
                Path::new("entry/src/main/ets/pages/Index.ets"),
                Some(src),
                &ToolchainSettings::default(),
            )
            .expect("render snapshot");

        assert_eq!(snap.component_name, "Index");
        assert_eq!(
            snap.state_vars,
            vec![
                ("message".to_owned(), "'Hello Open-DevEco'".to_owned()),
                ("count".to_owned(), "3".to_owned()),
                ("active".to_owned(), String::new()),
            ]
        );

        let find_node = |kind: &str| {
            snap.nodes
                .iter()
                .find(|n| n.kind == kind)
                .unwrap_or_else(|| panic!("missing node {kind}"))
        };

        let col = find_node("Column");
        assert_eq!(col.depth, 0);
        assert_eq!(col.label, "{ space: 12 }");
        assert_eq!(
            col.props,
            vec![
                ("width".to_owned(), "100%".to_owned()),
                ("height".to_owned(), "100%".to_owned()),
                ("backgroundColor".to_owned(), "#F1F3F5".to_owned()),
                ("margin".to_owned(), "4".to_owned()),
            ]
        );

        let text_main = find_node("Text");
        assert_eq!(text_main.depth, 1);
        assert_eq!(text_main.label, "Hello Open-DevEco");
        assert_eq!(
            text_main.props,
            vec![
                ("fontSize".to_owned(), "24".to_owned()),
                ("fontColor".to_owned(), "#182431".to_owned()),
                ("fontWeight".to_owned(), "FontWeight.Bold".to_owned()),
            ]
        );

        let row = find_node("Row");
        assert_eq!(row.depth, 1);
        assert_eq!(
            row.props,
            vec![
                ("width".to_owned(), "100%".to_owned()),
                ("padding".to_owned(), "12".to_owned()),
            ]
        );

        let stack = find_node("Stack");
        assert_eq!(stack.depth, 2);

        let image = find_node("Image");
        assert_eq!(image.depth, 3);
        assert_eq!(image.label, "$r('app.media.icon')");
        assert_eq!(
            image.props,
            vec![
                ("width".to_owned(), "48".to_owned()),
                ("height".to_owned(), "48".to_owned()),
            ]
        );

        let badge = snap
            .nodes
            .iter()
            .find(|n| n.kind == "Text" && n.label == "Badge")
            .expect("missing Badge text node");
        assert_eq!(badge.depth, 3);
        assert_eq!(badge.props, vec![("fontSize".to_owned(), "12".to_owned())]);

        let button = find_node("Button");
        assert_eq!(button.depth, 2);
        assert_eq!(button.label, "Submit");
        assert!(
            button
                .props
                .contains(&("backgroundColor".to_owned(), "#0A59F7".to_owned()))
        );
        assert!(
            button
                .props
                .contains(&("padding".to_owned(), "{ left: 16, right: 16 }".to_owned()))
        );
        assert!(
            button
                .props
                .contains(&("margin".to_owned(), "{ top: 8 }".to_owned()))
        );

        assert_eq!(find_node("List").depth, 1);
        assert_eq!(find_node("ListItem").depth, 2);
        assert_eq!(find_node("Flex").depth, 3);
        assert_eq!(find_node("TextInput").depth, 4);
        assert_eq!(find_node("Toggle").depth, 4);
        assert_eq!(find_node("Scroll").depth, 1);
        assert_eq!(find_node("Progress").depth, 2);
        assert_eq!(find_node("Divider").depth, 1);
        assert!(preview.last_snapshot().is_some());
    }

    #[test]
    fn renders_snapshot_from_disk_and_ignores_fake_comments_or_strings() {
        let dir = temp_dir("disk");
        let file = dir.join("Home.ets");
        let src = r#"
@Entry
@Component
struct Home {
  @State title: string = "ArkUI {Demo}"
  build() {
    Column() {
      // Text('CommentedOut')
      /* Row() { Button('Ignored') } */
      Text('Brace } inside string')
        .fontSize(18)
      if (true) {
        ForEach(['a', 'b'], (item: string) => {
          Row() {
            Text(item)
          }
        })
      }
    }
  }
}
"#;
        fs::write(&file, src).unwrap();

        let previewer_dir = dir.join("ide/tools/previewer");
        fs::create_dir_all(&previewer_dir).unwrap();
        let previewer_bin = previewer_dir.join("rich_previewer");
        fs::write(&previewer_bin, b"bin").unwrap();

        let tc = ToolchainSettings {
            sdk_path: Some(dir.display().to_string()),
            ..ToolchainSettings::default()
        };

        let preview = ArkPreviewService::new();
        let snap = preview
            .render_snapshot(&file, None, &tc)
            .expect("read from disk and parse");

        assert_eq!(snap.component_name, "Home");
        assert_eq!(snap.rich_previewer_path, Some(previewer_bin));
        assert_eq!(
            snap.state_vars,
            vec![("title".to_owned(), "\"ArkUI {Demo}\"".to_owned())]
        );
        assert!(
            snap.nodes
                .iter()
                .any(|n| n.kind == "Text" && n.label == "Brace } inside string")
        );
        assert!(
            !snap
                .nodes
                .iter()
                .any(|n| n.label == "CommentedOut" || n.label == "Ignored")
        );
        assert!(snap.nodes.iter().any(|n| n.kind == "Row" && n.depth == 1));
        assert!(
            snap.nodes
                .iter()
                .any(|n| n.kind == "Text" && n.label == "item" && n.depth == 2)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn handles_watch_multiline_state_and_missing_file_error() {
        let src = r#"
@Component
struct Panel {
  @Watch('onItems')
  @State
  items: Array<string> = [
    'one',
    'two'
  ]
  @Builder
  header() {
    Text('IgnoredBuilderNode')
  }
  build() {
    Column() {
      Button('Refresh')
        .onClick(() => { this.items.push('three') })
        .width(120)
    }
  }
}
"#;
        let preview = ArkPreviewService::new();
        let snap = preview
            .render_snapshot(
                Path::new("Panel.ets"),
                Some(src),
                &ToolchainSettings::default(),
            )
            .expect("parse @Watch multiline state");
        assert_eq!(snap.component_name, "Panel");
        assert_eq!(
            snap.state_vars,
            vec![("items".to_owned(), "[ 'one', 'two' ]".to_owned())]
        );
        assert_eq!(snap.nodes.len(), 2);
        assert_eq!(snap.nodes[1].kind, "Button");
        assert_eq!(snap.nodes[1].depth, 1);
        assert!(
            snap.nodes[1]
                .props
                .contains(&("width".to_owned(), "120".to_owned()))
        );

        let err = preview
            .render_snapshot(
                Path::new("/nonexistent/path/DoesNotExist.ets"),
                None,
                &ToolchainSettings::default(),
            )
            .expect_err("missing disk file should error");
        assert!(matches!(err, CoreError::InvalidInput(_)));
    }

    #[test]
    fn switching_preview_targets_resolves_matching_component_and_state() {
        let preview = ArkPreviewService::new();
        let src = r#"
@Entry
@Component
struct EntryPage {
  @State title: string = 'Alpha';
  build() {
    Column() {
      Text(this.title)
    }
  }
}

@Preview({ title: 'Badge Preview' })
@Component
struct BadgeCard {
  @State count: number = 42;
  build() {
    Row() {
      Text('Badge')
    }
  }
}
"#;
        let snap = preview
            .render_snapshot(
                Path::new("Pages.ets"),
                Some(src),
                &ToolchainSettings::default(),
            )
            .expect("parse multi-target file");
        assert_eq!(snap.targets.len(), 2);

        let (name_a, vars_a, nodes_a) = snap.component_for(&snap.targets[0]);
        assert_eq!(name_a, "EntryPage");
        assert_eq!(vars_a, &[("title".to_owned(), "'Alpha'".to_owned())]);
        assert_eq!(nodes_a[0].kind, "Column");

        let (name_b, vars_b, nodes_b) = snap.component_for(&snap.targets[1]);
        assert_eq!(name_b, "BadgeCard");
        assert_eq!(vars_b, &[("count".to_owned(), "42".to_owned())]);
        assert_eq!(nodes_b[0].kind, "Row");
    }

    #[test]
    fn render_snapshot_populates_preview_inspector_extensions() {
        use open_deveco_core::plugin::{
            Catalog, Extension, POINT_PREVIEW_INSPECTOR_EXTENSION, PluginInfo, PluginService,
            Request, Response,
        };
        struct PrevPlugins(Catalog);
        impl PluginService for PrevPlugins {
            fn catalog(&self) -> Arc<Catalog> {
                Arc::new(self.0.clone())
            }
            fn invoke(&self, _request: Request) -> Result<Response, String> {
                Ok(Response {
                    data: serde_json::json!({
                        "summary": "Verified Column props",
                        "properties": [["plugin.token", "primarySurface"]],
                        "diagnostics": []
                    }),
                    ..Default::default()
                })
            }
        }
        let preview =
            ArkPreviewService::in_process().with_plugins(Arc::new(PrevPlugins(Catalog {
                generation: 1,
                plugins: vec![PluginInfo {
                    id: "prev.plug".into(),
                    enabled: true,
                    permissions: vec!["extension.preview.inspectorExtension".into()],
                    ..Default::default()
                }],
                extensions: vec![Extension {
                    id: "prev.plug.tokens".into(),
                    plugin_id: "prev.plug".into(),
                    point: POINT_PREVIEW_INSPECTOR_EXTENSION.into(),
                    version: 1,
                    executable: true,
                    config: serde_json::json!({"title": "Design Tokens"}),
                }],
                ..Default::default()
            })));
        let src = r#"
@Entry
@Component
struct Demo {
  build() {
    Column() {
      Text('Hi')
    }
  }
}
"#;
        let snap = preview
            .render_snapshot(
                Path::new("Demo.ets"),
                Some(src),
                &ToolchainSettings::default(),
            )
            .unwrap();
        assert_eq!(snap.plugin_extensions.len(), 1);
        assert_eq!(
            snap.plugin_extensions[0].properties,
            vec![("plugin.token".into(), "primarySurface".into())]
        );
    }
}
