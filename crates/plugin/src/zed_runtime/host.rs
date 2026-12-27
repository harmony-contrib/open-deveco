//! Zed extension host imports, callbacks, and multi-version `Host` bindings.

use std::{
    collections::BTreeMap,
    io::{self, Read},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use wasmtime::{
    StoreLimits,
    component::{HasSelf, Linker, Resource, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView, p2::pipe::MemoryOutputPipe};

use super::{
    capabilities::{ZedApprovalCallback, ZedCapabilityKind, ZedCapabilityRequest, authorize},
    http::{
        ZedGithubReleaseOptions, ZedHttpHandler, ZedHttpMethod, ZedHttpRequest, ZedRedirectPolicy,
        default_http_handler, download_bytes, github_release_by_tag_name, latest_github_release,
    },
    sandbox::{
        extract_downloaded_payload, make_file_executable, open_dir_checked,
        read_worktree_text_file, sanitized_shell_env, which_in_path,
    },
    types::{
        ZedApiVersion, ZedArchitecture, ZedCommand, ZedDownloadedFileType, ZedLsInstallationStatus,
        ZedOs, ZedProcessOutput, ZedSettingsLocation,
    },
    wit_bindings::{
        ZedHttpStreamResource, ZedKeyValueResource, ZedProjectResource, ZedWorktreeResource,
        v0_0_1, v0_0_4, v0_0_6, v0_1_0, v0_2_0, v0_3_0, v0_4_0, v0_5_0, v0_6_0, v0_8_0,
    },
};

const MAX_PROCESS_OUTPUT_BYTES: usize = 4 << 20;
const HTTP_STREAM_CHUNK_BYTES: usize = 64 << 10;

/// Settings lookup callback for `get-settings(location, category, key)`.
pub type ZedSettingsResolver = Arc<
    dyn Fn(Option<ZedSettingsLocation>, &str, Option<&str>) -> Result<String, String> + Send + Sync,
>;

/// Listener invoked when an extension reports language server installation status.
pub type ZedLsStatusListener = Arc<dyn Fn(&str, &ZedLsInstallationStatus) + Send + Sync>;

/// Node.js and npm toolchain handler used by `zed:extension/nodejs`.
pub trait ZedNodeHandler: Send + Sync {
    fn node_binary_path(&self) -> Result<String, String>;

    fn npm_package_latest_version(
        &self,
        package_name: &str,
        http: &dyn ZedHttpHandler,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<String, String>;

    fn npm_package_installed_version(
        &self,
        workdir: &Path,
        package_name: &str,
    ) -> Result<Option<String>, String>;

    fn npm_install_package(
        &self,
        workdir: &Path,
        package_name: &str,
        version: &str,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<(), String>;
}

/// Host callbacks controlling Zed extension permissions, I/O, and status updates.
#[derive(Clone)]
pub struct ZedHostCallbacks {
    pub approval: Option<ZedApprovalCallback>,
    pub http: Arc<dyn ZedHttpHandler>,
    pub settings: Option<ZedSettingsResolver>,
    pub node: Option<Arc<dyn ZedNodeHandler>>,
    pub on_ls_status: Option<ZedLsStatusListener>,
    pub platform: Option<(ZedOs, ZedArchitecture)>,
}

impl Default for ZedHostCallbacks {
    fn default() -> Self {
        Self {
            approval: None,
            http: default_http_handler(),
            settings: None,
            node: None,
            on_ls_status: None,
            platform: None,
        }
    }
}

/// Per-store host execution state for a singleton Zed extension instance.
pub(crate) struct ZedStoreState {
    pub extension_id: String,
    pub workdir: PathBuf,
    pub wasi: WasiCtx,
    pub table: ResourceTable,
    pub limits: StoreLimits,
    pub callbacks: ZedHostCallbacks,
    pub ls_statuses: Arc<Mutex<BTreeMap<String, ZedLsInstallationStatus>>>,
    pub cancelled: Arc<AtomicBool>,
    pub deadline: Instant,
    pub stdout_pipe: MemoryOutputPipe,
    pub stderr_pipe: MemoryOutputPipe,
}

impl WasiView for ZedStoreState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl ZedStoreState {
    pub(crate) fn check_budget(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err("Zed extension execution cancelled".into());
        }
        if Instant::now() >= self.deadline {
            return Err("Zed extension execution timed out".into());
        }
        Ok(())
    }

    fn current_platform(&self) -> (ZedOs, ZedArchitecture) {
        self.callbacks.platform.unwrap_or_else(detect_host_platform)
    }

    fn authorize_capability(
        &self,
        kind: ZedCapabilityKind,
        target: impl Into<String>,
        detail: impl Into<String>,
    ) -> Result<(), String> {
        self.check_budget()?;
        authorize(
            self.callbacks.approval.as_ref(),
            ZedCapabilityRequest {
                extension_id: self.extension_id.clone(),
                kind,
                target: target.into(),
                detail: detail.into(),
            },
        )
    }

    fn get_settings(
        &self,
        location: Option<ZedSettingsLocation>,
        category: &str,
        key: Option<&str>,
    ) -> Result<String, String> {
        if let Some(resolver) = &self.callbacks.settings {
            return resolver(location, category, key);
        }
        match category {
            "language" => Ok(serde_json::json!({
                "tab_size": 4,
                "hard_tabs": false,
                "preferred_line_length": 100
            })
            .to_string()),
            "lsp" => Ok(serde_json::json!({
                "binary": null,
                "initialization_options": null,
                "settings": null
            })
            .to_string()),
            "context_server" => Ok(serde_json::json!({
                "command": null,
                "settings": null
            })
            .to_string()),
            other => Err(format!("Unknown Zed settings category: '{other}'")),
        }
    }

    fn download_file(
        &self,
        url: &str,
        file_path: &str,
        file_type: ZedDownloadedFileType,
    ) -> Result<(), String> {
        self.authorize_capability(
            ZedCapabilityKind::DownloadFile,
            url,
            format!("extract to '{file_path}' as {file_type:?}"),
        )?;
        let bytes = download_bytes(
            self.callbacks.http.as_ref(),
            url,
            self.deadline,
            &self.cancelled,
        )?;
        extract_downloaded_payload(&self.workdir, file_path, file_type, &bytes)
    }

    fn set_ls_status(&self, server_name: &str, status: ZedLsInstallationStatus) {
        if let Ok(mut map) = self.ls_statuses.lock() {
            map.insert(server_name.to_owned(), status.clone());
        }
        if let Some(listener) = &self.callbacks.on_ls_status {
            listener(server_name, &status);
        }
    }

    fn node_handler(&self) -> Arc<dyn ZedNodeHandler> {
        self.callbacks
            .node
            .clone()
            .unwrap_or_else(|| Arc::new(DefaultNodeHandler))
    }

    fn run_host_command(&self, command: &ZedCommand) -> Result<ZedProcessOutput, String> {
        if command.command.is_empty() || command.command.contains('\0') {
            return Err("Invalid command name".into());
        }
        if command.args.iter().any(|a| a.contains('\0'))
            || command
                .env
                .iter()
                .any(|(k, v)| k.is_empty() || k.contains(['\0', '=']) || v.contains('\0'))
        {
            return Err("Command arguments or environment contain invalid bytes".into());
        }
        self.authorize_capability(
            ZedCapabilityKind::RunCommand,
            &command.command,
            command.args.join(" "),
        )?;

        let mut cmd = Command::new(&command.command);
        cmd.args(&command.args)
            .current_dir(&self.workdir)
            .env_clear()
            .envs(sanitized_shell_env(&[]))
            .envs(command.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed spawning '{}': {e}", command.command))?;
        let stdout = child.stdout.take().ok_or("Missing child stdout pipe")?;
        let stderr = child.stderr.take().ok_or("Missing child stderr pipe")?;
        let stdout_task = std::thread::spawn(move || read_pipe_bounded(stdout));
        let stderr_task = std::thread::spawn(move || read_pipe_bounded(stderr));

        let status = loop {
            if self.cancelled.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_task.join();
                let _ = stderr_task.join();
                return Err("Host process execution cancelled".into());
            }
            if Instant::now() >= self.deadline {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_task.join();
                let _ = stderr_task.join();
                return Err("Host process execution timed out".into());
            }
            match child.try_wait() {
                Ok(Some(exit)) => break exit,
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = stdout_task.join();
                    let _ = stderr_task.join();
                    return Err(format!("Failed polling child process: {e}"));
                }
            }
        };

        let stdout_bytes = stdout_task
            .join()
            .map_err(|_| "Stdout reader thread panicked".to_owned())??;
        let stderr_bytes = stderr_task
            .join()
            .map_err(|_| "Stderr reader thread panicked".to_owned())??;
        Ok(ZedProcessOutput {
            status: status.code(),
            stdout: stdout_bytes,
            stderr: stderr_bytes,
        })
    }
}

fn read_pipe_bounded(pipe: impl Read) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut reader = pipe.take(MAX_PROCESS_OUTPUT_BYTES as u64 + 1);
    reader
        .read_to_end(&mut out)
        .map_err(|e| format!("Failed reading process output: {e}"))?;
    if out.len() > MAX_PROCESS_OUTPUT_BYTES {
        return Err("Process output exceeded 4 MiB cap".into());
    }
    Ok(out)
}

pub(crate) fn detect_host_platform() -> (ZedOs, ZedArchitecture) {
    let os = match std::env::consts::OS {
        "macos" => ZedOs::Mac,
        "windows" => ZedOs::Windows,
        _ => ZedOs::Linux,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => ZedArchitecture::Aarch64,
        "x86" => ZedArchitecture::X86,
        _ => ZedArchitecture::X8664,
    };
    (os, arch)
}

struct DefaultNodeHandler;

fn validate_npm_segment(seg: &str, full_name: &str) -> Result<(), String> {
    if seg.is_empty()
        || seg.starts_with('.')
        || seg.starts_with('-')
        || seg.contains("..")
        || !seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(format!("Invalid npm package name '{full_name}'"));
    }
    Ok(())
}

fn validate_npm_package_name(name: &str) -> Result<Vec<String>, String> {
    if name.is_empty() || name.len() > 214 {
        return Err(format!("Invalid npm package name '{name}'"));
    }
    if let Some(rest) = name.strip_prefix('@') {
        let (scope, pkg) = rest
            .split_once('/')
            .ok_or_else(|| format!("Invalid scoped npm package '{name}'"))?;
        validate_npm_segment(scope, name)?;
        validate_npm_segment(pkg, name)?;
        Ok(vec![format!("@{scope}"), pkg.to_owned()])
    } else {
        validate_npm_segment(name, name)?;
        Ok(vec![name.to_owned()])
    }
}

fn validate_npm_version(version: &str) -> Result<(), String> {
    if version.is_empty()
        || version.len() > 128
        || version.starts_with('-')
        || !version.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+' | b'_' | b'~' | b'^')
        })
    {
        return Err(format!("Invalid npm version '{version}'"));
    }
    Ok(())
}

impl ZedNodeHandler for DefaultNodeHandler {
    fn node_binary_path(&self) -> Result<String, String> {
        which_in_path("node").ok_or_else(|| "Node.js binary not found on PATH".to_owned())
    }

    fn npm_package_latest_version(
        &self,
        package_name: &str,
        http: &dyn ZedHttpHandler,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<String, String> {
        let _parts = validate_npm_package_name(package_name)?;
        let encoded = package_name.replace('/', "%2F");
        let url = format!("https://registry.npmjs.org/{encoded}/latest");
        let req = ZedHttpRequest {
            method: ZedHttpMethod::Get,
            url,
            headers: vec![("accept".into(), "application/json".into())],
            body: None,
            redirect_policy: ZedRedirectPolicy::FollowLimit(3),
        };
        let resp = http.fetch(&req, deadline, cancel)?;
        let val: serde_json::Value = serde_json::from_slice(&resp.body)
            .map_err(|e| format!("Failed parsing npm registry metadata: {e}"))?;
        val.get("version")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| "Missing version in npm registry response".to_owned())
    }

    fn npm_package_installed_version(
        &self,
        workdir: &Path,
        package_name: &str,
    ) -> Result<Option<String>, String> {
        let parts = validate_npm_package_name(package_name)?;
        let Ok(mut dir) = open_dir_checked(workdir) else {
            return Ok(None);
        };
        match dir.symlink_metadata("node_modules") {
            Ok(meta) if meta.is_dir() && !meta.is_symlink() => {
                dir = dir
                    .open_dir("node_modules")
                    .map_err(|e| format!("Failed opening node_modules: {e}"))?;
            }
            Ok(_) => return Err("Refusing symlink node_modules".into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        }
        for seg in parts {
            match dir.symlink_metadata(&seg) {
                Ok(meta) if meta.is_dir() && !meta.is_symlink() => {
                    dir = dir.open_dir(&seg).map_err(|e| e.to_string())?;
                }
                Ok(_) => return Ok(None),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.to_string()),
            }
        }
        match dir.read_to_string("package.json") {
            Ok(raw) => {
                let json: serde_json::Value = serde_json::from_str(&raw)
                    .map_err(|e| format!("Invalid installed package.json: {e}"))?;
                Ok(json
                    .get("version")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn npm_install_package(
        &self,
        workdir: &Path,
        package_name: &str,
        version: &str,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let _parts = validate_npm_package_name(package_name)?;
        validate_npm_version(version)?;
        let npm = which_in_path("npm").ok_or("npm CLI not found on PATH")?;
        let spec = format!("{package_name}@{version}");
        let mut child = Command::new(npm)
            .args([
                "install",
                "--no-save",
                "--no-audit",
                "--no-fund",
                "--prefix",
                ".",
            ])
            .arg(&spec)
            .current_dir(workdir)
            .env_clear()
            .envs(sanitized_shell_env(&[]))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed starting npm install: {e}"))?;
        let stderr = child.stderr.take();
        let err_reader =
            std::thread::spawn(move || stderr.map(read_pipe_bounded).transpose().unwrap_or(None));
        let status = loop {
            if cancel.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = err_reader.join();
                return Err("npm install cancelled".into());
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                let _ = err_reader.join();
                return Err("npm install timed out".into());
            }
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => std::thread::sleep(Duration::from_millis(25)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = err_reader.join();
                    return Err(format!("Failed polling npm install: {e}"));
                }
            }
        };
        let err_bytes = err_reader.join().ok().flatten().unwrap_or_default();
        if status.success() {
            Ok(())
        } else {
            let msg = String::from_utf8_lossy(&err_bytes);
            Err(format!("npm install '{spec}' failed ({status}): {msg}"))
        }
    }
}

/// Register the Zed WIT host functions matching `api_version`, plus any
/// explicitly versioned `zed:extension/<iface>@<ver>` aliases present in imports.
pub(crate) fn populate_linker(
    linker: &mut Linker<ZedStoreState>,
    api_version: ZedApiVersion,
    component: &wasmtime::component::Component,
) -> Result<(), String> {
    wasmtime_wasi::p2::add_to_linker_sync(linker)
        .map_err(|e| format!("Failed linking WASI Preview 2 interfaces: {e:#}"))?;
    match api_version {
        ZedApiVersion::V0_8_0 => {
            v0_8_0::Extension::add_to_linker::<_, HasSelf<ZedStoreState>>(linker, |s| s)
        }
        ZedApiVersion::V0_6_0 => {
            v0_6_0::Extension::add_to_linker::<_, HasSelf<ZedStoreState>>(linker, |s| s)
        }
        ZedApiVersion::V0_5_0 => {
            v0_5_0::Extension::add_to_linker::<_, HasSelf<ZedStoreState>>(linker, |s| s)
        }
        ZedApiVersion::V0_4_0 => {
            v0_4_0::Extension::add_to_linker::<_, HasSelf<ZedStoreState>>(linker, |s| s)
        }
        ZedApiVersion::V0_3_0 => {
            v0_3_0::Extension::add_to_linker::<_, HasSelf<ZedStoreState>>(linker, |s| s)
        }
        ZedApiVersion::V0_2_0 => {
            v0_2_0::Extension::add_to_linker::<_, HasSelf<ZedStoreState>>(linker, |s| s)
        }
        ZedApiVersion::V0_1_0 => {
            v0_1_0::Extension::add_to_linker::<_, HasSelf<ZedStoreState>>(linker, |s| s)
        }
        ZedApiVersion::V0_0_6 => {
            v0_0_6::Extension::add_to_linker::<_, HasSelf<ZedStoreState>>(linker, |s| s)
        }
        ZedApiVersion::V0_0_4 => {
            v0_0_4::Extension::add_to_linker::<_, HasSelf<ZedStoreState>>(linker, |s| s)
        }
        ZedApiVersion::V0_0_1 => {
            v0_0_1::Extension::add_to_linker::<_, HasSelf<ZedStoreState>>(linker, |s| s)
        }
    }
    .map_err(|e| format!("Failed linking zed:extension host interfaces: {e:#}"))?;

    link_versioned_instance_aliases(linker, api_version, component)?;
    Ok(())
}

fn link_versioned_instance_aliases(
    linker: &mut Linker<ZedStoreState>,
    api_version: ZedApiVersion,
    component: &wasmtime::component::Component,
) -> Result<(), String> {
    let ty = component.component_type();
    let versioned_imports: Vec<String> = ty
        .imports(linker.engine())
        .filter_map(|(name, _)| {
            let (base, _) = name.split_once('@')?;
            base.starts_with("zed:extension/").then(|| name.to_owned())
        })
        .collect();
    for import_name in versioned_imports {
        let Some((base, ver)) = import_name.split_once('@') else {
            continue;
        };
        if semver::Version::parse(ver)
            .ok()
            .and_then(|v| ZedApiVersion::from_semver(&v).ok())
            .is_none()
        {
            return Err(format!(
                "Unsupported Zed interface version in '{import_name}'"
            ));
        }
        match base {
            "zed:extension/platform" => {
                if api_version >= ZedApiVersion::V0_8_0 {
                    let mut inst = linker
                        .instance(&import_name)
                        .map_err(|e| format!("{e:#}"))?;
                    inst.func_wrap(
                        "current-platform",
                        |mut ctx: wasmtime::StoreContextMut<'_, ZedStoreState>, ()| {
                            Ok((v0_8_0::zed::extension::platform::Host::current_platform(
                                ctx.data_mut(),
                            )?,))
                        },
                    )
                    .map_err(|e| format!("{e:#}"))?;
                } else {
                    let mut inst = linker
                        .instance(&import_name)
                        .map_err(|e| format!("{e:#}"))?;
                    inst.func_wrap(
                        "current-platform",
                        |mut ctx: wasmtime::StoreContextMut<'_, ZedStoreState>, ()| {
                            Ok((v0_6_0::zed::extension::platform::Host::current_platform(
                                ctx.data_mut(),
                            )?,))
                        },
                    )
                    .map_err(|e| format!("{e:#}"))?;
                }
            }
            "zed:extension/nodejs" => {
                let mut inst = linker
                    .instance(&import_name)
                    .map_err(|e| format!("{e:#}"))?;
                inst.func_wrap(
                    "node-binary-path",
                    |mut ctx: wasmtime::StoreContextMut<'_, ZedStoreState>, ()| {
                        Ok((v0_8_0::zed::extension::nodejs::Host::node_binary_path(
                            ctx.data_mut(),
                        )?,))
                    },
                )
                .map_err(|e| format!("{e:#}"))?;
                inst.func_wrap(
                    "npm-package-latest-version",
                    |mut ctx: wasmtime::StoreContextMut<'_, ZedStoreState>, (pkg,): (String,)| {
                        Ok((
                            v0_8_0::zed::extension::nodejs::Host::npm_package_latest_version(
                                ctx.data_mut(),
                                pkg,
                            )?,
                        ))
                    },
                )
                .map_err(|e| format!("{e:#}"))?;
                inst.func_wrap(
                    "npm-package-installed-version",
                    |mut ctx: wasmtime::StoreContextMut<'_, ZedStoreState>, (pkg,): (String,)| {
                        Ok((
                            v0_8_0::zed::extension::nodejs::Host::npm_package_installed_version(
                                ctx.data_mut(),
                                pkg,
                            )?,
                        ))
                    },
                )
                .map_err(|e| format!("{e:#}"))?;
                inst.func_wrap(
                    "npm-install-package",
                    |mut ctx: wasmtime::StoreContextMut<'_, ZedStoreState>,
                     (pkg, ver): (String, String)| {
                        Ok((v0_8_0::zed::extension::nodejs::Host::npm_install_package(
                            ctx.data_mut(),
                            pkg,
                            ver,
                        )?,))
                    },
                )
                .map_err(|e| format!("{e:#}"))?;
            }
            _ => {
                // Ensure custom versioned type/empty interface imports exist cleanly.
                let _ = linker
                    .instance(&import_name)
                    .map_err(|e| format!("{e:#}"))?;
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Shared interface host implementations
// ---------------------------------------------------------------------------

impl v0_8_0::zed::extension::common::Host for ZedStoreState {}

impl v0_8_0::zed::extension::context_server::Host for ZedStoreState {}

impl v0_8_0::zed::extension::slash_command::Host for ZedStoreState {}

impl v0_8_0::zed::extension::lsp::Host for ZedStoreState {}
impl v0_6_0::zed::extension::lsp::Host for ZedStoreState {}
impl v0_1_0::zed::extension::lsp::Host for ZedStoreState {}

impl v0_8_0::zed::extension::platform::Host for ZedStoreState {
    fn current_platform(
        &mut self,
    ) -> wasmtime::Result<(
        v0_8_0::zed::extension::platform::Os,
        v0_8_0::zed::extension::platform::Architecture,
    )> {
        let (os, arch) = ZedStoreState::current_platform(self);
        let wit_os = match os {
            ZedOs::Mac => v0_8_0::zed::extension::platform::Os::Mac,
            ZedOs::Linux => v0_8_0::zed::extension::platform::Os::Linux,
            ZedOs::Windows => v0_8_0::zed::extension::platform::Os::Windows,
        };
        let wit_arch = match arch {
            ZedArchitecture::Aarch64 => v0_8_0::zed::extension::platform::Architecture::Aarch64,
            ZedArchitecture::X86 | ZedArchitecture::X8664 => {
                v0_8_0::zed::extension::platform::Architecture::X8664
            }
        };
        Ok((wit_os, wit_arch))
    }
}

impl v0_6_0::zed::extension::platform::Host for ZedStoreState {
    fn current_platform(
        &mut self,
    ) -> wasmtime::Result<(
        v0_6_0::zed::extension::platform::Os,
        v0_6_0::zed::extension::platform::Architecture,
    )> {
        let (os, arch) = ZedStoreState::current_platform(self);
        let wit_os = match os {
            ZedOs::Mac => v0_6_0::zed::extension::platform::Os::Mac,
            ZedOs::Linux => v0_6_0::zed::extension::platform::Os::Linux,
            ZedOs::Windows => v0_6_0::zed::extension::platform::Os::Windows,
        };
        let wit_arch = match arch {
            ZedArchitecture::Aarch64 => v0_6_0::zed::extension::platform::Architecture::Aarch64,
            ZedArchitecture::X86 => v0_6_0::zed::extension::platform::Architecture::X86,
            ZedArchitecture::X8664 => v0_6_0::zed::extension::platform::Architecture::X8664,
        };
        Ok((wit_os, wit_arch))
    }
}

impl v0_8_0::zed::extension::nodejs::Host for ZedStoreState {
    fn node_binary_path(&mut self) -> wasmtime::Result<Result<String, String>> {
        if let Err(err) = self.check_budget() {
            return Ok(Err(err));
        }
        Ok(self.node_handler().node_binary_path())
    }

    fn npm_package_latest_version(
        &mut self,
        package_name: String,
    ) -> wasmtime::Result<Result<String, String>> {
        if let Err(err) = self.check_budget() {
            return Ok(Err(err));
        }
        if let Err(err) = validate_npm_package_name(&package_name) {
            return Ok(Err(err));
        }
        let encoded = package_name.replace('/', "%2F");
        if let Err(err) = self.authorize_capability(
            ZedCapabilityKind::HttpRequest,
            format!("https://registry.npmjs.org/{encoded}/latest"),
            "npm latest version lookup",
        ) {
            return Ok(Err(err));
        }
        Ok(self.node_handler().npm_package_latest_version(
            &package_name,
            self.callbacks.http.as_ref(),
            self.deadline,
            &self.cancelled,
        ))
    }

    fn npm_package_installed_version(
        &mut self,
        package_name: String,
    ) -> wasmtime::Result<Result<Option<String>, String>> {
        if let Err(err) = self.check_budget() {
            return Ok(Err(err));
        }
        if let Err(err) = validate_npm_package_name(&package_name) {
            return Ok(Err(err));
        }
        Ok(self
            .node_handler()
            .npm_package_installed_version(&self.workdir, &package_name))
    }

    fn npm_install_package(
        &mut self,
        package_name: String,
        version: String,
    ) -> wasmtime::Result<Result<(), String>> {
        if let Err(err) = validate_npm_package_name(&package_name) {
            return Ok(Err(err));
        }
        if let Err(err) = validate_npm_version(&version) {
            return Ok(Err(err));
        }
        if let Err(err) = self.authorize_capability(
            ZedCapabilityKind::NpmInstallPackage,
            format!("{package_name}@{version}"),
            "install npm package into extension workdir",
        ) {
            return Ok(Err(err));
        }
        Ok(self.node_handler().npm_install_package(
            &self.workdir,
            &package_name,
            &version,
            self.deadline,
            &self.cancelled,
        ))
    }
}

impl v0_8_0::zed::extension::process::Host for ZedStoreState {
    fn run_command(
        &mut self,
        command: v0_8_0::zed::extension::process::Command,
    ) -> wasmtime::Result<Result<v0_8_0::zed::extension::process::Output, String>> {
        let cmd = ZedCommand {
            command: command.command,
            args: command.args,
            env: command.env,
        };
        Ok(self
            .run_host_command(&cmd)
            .map(|out| v0_8_0::zed::extension::process::Output {
                status: out.status,
                stdout: out.stdout,
                stderr: out.stderr,
            }))
    }
}

impl v0_8_0::zed::extension::github::Host for ZedStoreState {
    fn latest_github_release(
        &mut self,
        repo: String,
        options: v0_8_0::zed::extension::github::GithubReleaseOptions,
    ) -> wasmtime::Result<Result<v0_8_0::zed::extension::github::GithubRelease, String>> {
        if let Err(err) = self.authorize_capability(
            ZedCapabilityKind::GithubApi,
            &repo,
            "latest GitHub release query",
        ) {
            return Ok(Err(err));
        }
        let opts = ZedGithubReleaseOptions {
            require_assets: options.require_assets,
            pre_release: options.pre_release,
        };
        Ok(latest_github_release(
            self.callbacks.http.as_ref(),
            &repo,
            opts,
            self.deadline,
            &self.cancelled,
        )
        .map(|rel| v0_8_0::zed::extension::github::GithubRelease {
            version: rel.version,
            assets: rel
                .assets
                .into_iter()
                .map(|a| v0_8_0::zed::extension::github::GithubReleaseAsset {
                    name: a.name,
                    download_url: a.download_url,
                    digest: a.digest,
                })
                .collect(),
        }))
    }

    fn github_release_by_tag_name(
        &mut self,
        repo: String,
        tag: String,
    ) -> wasmtime::Result<Result<v0_8_0::zed::extension::github::GithubRelease, String>> {
        if let Err(err) = self.authorize_capability(
            ZedCapabilityKind::GithubApi,
            format!("{repo}@{tag}"),
            "GitHub release by tag query",
        ) {
            return Ok(Err(err));
        }
        Ok(github_release_by_tag_name(
            self.callbacks.http.as_ref(),
            &repo,
            &tag,
            self.deadline,
            &self.cancelled,
        )
        .map(|rel| v0_8_0::zed::extension::github::GithubRelease {
            version: rel.version,
            assets: rel
                .assets
                .into_iter()
                .map(|a| v0_8_0::zed::extension::github::GithubReleaseAsset {
                    name: a.name,
                    download_url: a.download_url,
                    digest: a.digest,
                })
                .collect(),
        }))
    }
}

impl v0_6_0::zed::extension::github::Host for ZedStoreState {
    fn latest_github_release(
        &mut self,
        repo: String,
        options: v0_6_0::zed::extension::github::GithubReleaseOptions,
    ) -> wasmtime::Result<Result<v0_6_0::zed::extension::github::GithubRelease, String>> {
        if let Err(err) = self.authorize_capability(
            ZedCapabilityKind::GithubApi,
            &repo,
            "latest GitHub release query",
        ) {
            return Ok(Err(err));
        }
        let opts = ZedGithubReleaseOptions {
            require_assets: options.require_assets,
            pre_release: options.pre_release,
        };
        Ok(latest_github_release(
            self.callbacks.http.as_ref(),
            &repo,
            opts,
            self.deadline,
            &self.cancelled,
        )
        .map(|rel| v0_6_0::zed::extension::github::GithubRelease {
            version: rel.version,
            assets: rel
                .assets
                .into_iter()
                .map(|a| v0_6_0::zed::extension::github::GithubReleaseAsset {
                    name: a.name,
                    download_url: a.download_url,
                })
                .collect(),
        }))
    }

    fn github_release_by_tag_name(
        &mut self,
        repo: String,
        tag: String,
    ) -> wasmtime::Result<Result<v0_6_0::zed::extension::github::GithubRelease, String>> {
        if let Err(err) = self.authorize_capability(
            ZedCapabilityKind::GithubApi,
            format!("{repo}@{tag}"),
            "GitHub release by tag query",
        ) {
            return Ok(Err(err));
        }
        Ok(github_release_by_tag_name(
            self.callbacks.http.as_ref(),
            &repo,
            &tag,
            self.deadline,
            &self.cancelled,
        )
        .map(|rel| v0_6_0::zed::extension::github::GithubRelease {
            version: rel.version,
            assets: rel
                .assets
                .into_iter()
                .map(|a| v0_6_0::zed::extension::github::GithubReleaseAsset {
                    name: a.name,
                    download_url: a.download_url,
                })
                .collect(),
        }))
    }
}

fn to_http_request(req: v0_8_0::zed::extension::http_client::HttpRequest) -> ZedHttpRequest {
    use v0_8_0::zed::extension::http_client::{HttpMethod, RedirectPolicy};
    let method = match req.method {
        HttpMethod::Get => ZedHttpMethod::Get,
        HttpMethod::Head => ZedHttpMethod::Head,
        HttpMethod::Post => ZedHttpMethod::Post,
        HttpMethod::Put => ZedHttpMethod::Put,
        HttpMethod::Delete => ZedHttpMethod::Delete,
        HttpMethod::Options => ZedHttpMethod::Options,
        HttpMethod::Patch => ZedHttpMethod::Patch,
    };
    let redirect_policy = match req.redirect_policy {
        RedirectPolicy::NoFollow => ZedRedirectPolicy::NoFollow,
        RedirectPolicy::FollowLimit(n) => ZedRedirectPolicy::FollowLimit(n),
        RedirectPolicy::FollowAll => ZedRedirectPolicy::FollowAll,
    };
    ZedHttpRequest {
        method,
        url: req.url,
        headers: req.headers,
        body: req.body,
        redirect_policy,
    }
}

impl v0_8_0::zed::extension::http_client::Host for ZedStoreState {
    fn fetch(
        &mut self,
        req: v0_8_0::zed::extension::http_client::HttpRequest,
    ) -> wasmtime::Result<Result<v0_8_0::zed::extension::http_client::HttpResponse, String>> {
        let parsed = to_http_request(req);
        if let Err(err) = self.authorize_capability(
            ZedCapabilityKind::HttpRequest,
            &parsed.url,
            format!("{:?}", parsed.method),
        ) {
            return Ok(Err(err));
        }
        Ok(self
            .callbacks
            .http
            .fetch(&parsed, self.deadline, &self.cancelled)
            .map(|r| v0_8_0::zed::extension::http_client::HttpResponse {
                headers: r.headers,
                body: r.body,
            }))
    }

    fn fetch_stream(
        &mut self,
        req: v0_8_0::zed::extension::http_client::HttpRequest,
    ) -> wasmtime::Result<Result<Resource<ZedHttpStreamResource>, String>> {
        let parsed = to_http_request(req);
        if let Err(err) = self.authorize_capability(
            ZedCapabilityKind::HttpRequest,
            &parsed.url,
            format!("{:?} (stream)", parsed.method),
        ) {
            return Ok(Err(err));
        }
        let stream = match self
            .callbacks
            .http
            .fetch_stream(&parsed, self.deadline, &self.cancelled)
        {
            Ok(s) => s,
            Err(err) => return Ok(Err(err)),
        };
        let res = self
            .table
            .push(ZedHttpStreamResource {
                reader: stream.reader,
            })
            .map_err(|e| wasmtime::Error::msg(e.to_string()))?;
        Ok(Ok(res))
    }
}

impl v0_8_0::zed::extension::http_client::HostHttpResponseStream for ZedStoreState {
    fn next_chunk(
        &mut self,
        self_: Resource<ZedHttpStreamResource>,
    ) -> wasmtime::Result<Result<Option<Vec<u8>>, String>> {
        if let Err(err) = self.check_budget() {
            return Ok(Err(err));
        }
        let stream = self
            .table
            .get_mut(&self_)
            .map_err(|e| wasmtime::Error::msg(e.to_string()))?;
        let mut buf = vec![0u8; HTTP_STREAM_CHUNK_BYTES];
        match stream.reader.read(&mut buf) {
            Ok(0) => Ok(Ok(None)),
            Ok(n) => {
                buf.truncate(n);
                Ok(Ok(Some(buf)))
            }
            Err(e) => Ok(Err(format!("Failed reading HTTP stream chunk: {e}"))),
        }
    }

    fn drop(&mut self, rep: Resource<ZedHttpStreamResource>) -> wasmtime::Result<()> {
        let _ = self.table.delete(rep);
        Ok(())
    }
}

fn resolve_ephemeral_tcp_port(ip: IpAddr, requested: Option<u16>) -> Result<u16, String> {
    if !ip.is_loopback() {
        return Err(format!(
            "Refusing non-loopback DAP TCP address '{ip}'; only loopback (127.0.0.1 / ::1) is permitted"
        ));
    }
    if let Some(port) = requested {
        if port == 0 {
            return Err("DAP TCP port must be between 1 and 65535".into());
        }
        return Ok(port);
    }
    let listener = TcpListener::bind((ip, 0))
        .map_err(|e| format!("Failed binding ephemeral DAP TCP port: {e}"))?;
    listener
        .local_addr()
        .map(|addr| addr.port())
        .map_err(|e| format!("Failed querying local TCP port: {e}"))
}

impl v0_8_0::zed::extension::dap::Host for ZedStoreState {
    fn resolve_tcp_template(
        &mut self,
        template: v0_8_0::zed::extension::dap::TcpArgumentsTemplate,
    ) -> wasmtime::Result<Result<v0_8_0::zed::extension::dap::TcpArguments, String>> {
        if let Err(err) = self.check_budget() {
            return Ok(Err(err));
        }
        let (wit_host, ip) = match template.host {
            Some(v0_8_0::zed::extension::dap::IpAddress::Ipv4((a, b, c, d))) => (
                v0_8_0::zed::extension::dap::IpAddress::Ipv4((a, b, c, d)),
                IpAddr::V4(Ipv4Addr::new(a, b, c, d)),
            ),
            Some(v0_8_0::zed::extension::dap::IpAddress::Ipv6((a, b, c, d, e, f, g, h))) => (
                v0_8_0::zed::extension::dap::IpAddress::Ipv6((a, b, c, d, e, f, g, h)),
                IpAddr::V6(Ipv6Addr::new(a, b, c, d, e, f, g, h)),
            ),
            None => (
                v0_8_0::zed::extension::dap::IpAddress::Ipv4((127, 0, 0, 1)),
                IpAddr::V4(Ipv4Addr::LOCALHOST),
            ),
        };
        Ok(resolve_ephemeral_tcp_port(ip, template.port).map(|port| {
            v0_8_0::zed::extension::dap::TcpArguments {
                port,
                host: wit_host,
                timeout: template.timeout,
            }
        }))
    }
}

impl v0_6_0::zed::extension::dap::Host for ZedStoreState {
    fn resolve_tcp_template(
        &mut self,
        template: v0_6_0::zed::extension::dap::TcpArgumentsTemplate,
    ) -> wasmtime::Result<Result<v0_6_0::zed::extension::dap::TcpArguments, String>> {
        if let Err(err) = self.check_budget() {
            return Ok(Err(err));
        }
        let host_u32 = template
            .host
            .unwrap_or_else(|| Ipv4Addr::LOCALHOST.to_bits());
        let ip = IpAddr::V4(Ipv4Addr::from_bits(host_u32));
        Ok(resolve_ephemeral_tcp_port(ip, template.port).map(|port| {
            v0_6_0::zed::extension::dap::TcpArguments {
                port,
                host: host_u32,
                timeout: template.timeout,
            }
        }))
    }
}

// ---------------------------------------------------------------------------
// Root world hosts (`worktree`, `project`, `key-value-store`, root imports)
// ---------------------------------------------------------------------------

macro_rules! impl_root_worktree {
    ($mod_path:ident) => {
        impl $mod_path::HostWorktree for ZedStoreState {
            fn id(&mut self, self_: Resource<ZedWorktreeResource>) -> wasmtime::Result<u64> {
                Ok(self
                    .table
                    .get(&self_)
                    .map_err(|e| wasmtime::Error::msg(e.to_string()))?
                    .id)
            }

            fn root_path(
                &mut self,
                self_: Resource<ZedWorktreeResource>,
            ) -> wasmtime::Result<String> {
                Ok(self
                    .table
                    .get(&self_)
                    .map_err(|e| wasmtime::Error::msg(e.to_string()))?
                    .root_path
                    .to_string_lossy()
                    .into_owned())
            }

            fn read_text_file(
                &mut self,
                self_: Resource<ZedWorktreeResource>,
                path: String,
            ) -> wasmtime::Result<Result<String, String>> {
                if let Err(err) = self.check_budget() {
                    return Ok(Err(err));
                }
                let root = self
                    .table
                    .get(&self_)
                    .map_err(|e| wasmtime::Error::msg(e.to_string()))?
                    .root_path
                    .clone();
                Ok(read_worktree_text_file(&root, &path))
            }

            fn which(
                &mut self,
                _self_: Resource<ZedWorktreeResource>,
                binary_name: String,
            ) -> wasmtime::Result<Option<String>> {
                Ok(which_in_path(&binary_name))
            }

            fn shell_env(
                &mut self,
                self_: Resource<ZedWorktreeResource>,
            ) -> wasmtime::Result<Vec<(String, String)>> {
                let env = &self
                    .table
                    .get(&self_)
                    .map_err(|e| wasmtime::Error::msg(e.to_string()))?
                    .shell_env;
                Ok(sanitized_shell_env(env))
            }

            fn drop(&mut self, rep: Resource<ZedWorktreeResource>) -> wasmtime::Result<()> {
                let _ = self.table.delete(rep);
                Ok(())
            }
        }
    };
}

macro_rules! impl_root_project {
    ($mod_path:ident) => {
        impl $mod_path::HostProject for ZedStoreState {
            fn worktree_ids(
                &mut self,
                self_: Resource<ZedProjectResource>,
            ) -> wasmtime::Result<Vec<u64>> {
                Ok(self
                    .table
                    .get(&self_)
                    .map_err(|e| wasmtime::Error::msg(e.to_string()))?
                    .worktree_ids
                    .clone())
            }

            fn drop(&mut self, rep: Resource<ZedProjectResource>) -> wasmtime::Result<()> {
                let _ = self.table.delete(rep);
                Ok(())
            }
        }
    };
}

macro_rules! impl_root_kv {
    ($mod_path:ident) => {
        impl $mod_path::HostKeyValueStore for ZedStoreState {
            fn insert(
                &mut self,
                self_: Resource<ZedKeyValueResource>,
                key: String,
                value: String,
            ) -> wasmtime::Result<Result<(), String>> {
                if let Err(err) = self.check_budget() {
                    return Ok(Err(err));
                }
                if key.len() > 4096 || value.len() > (2 << 20) {
                    return Ok(Err("Key-value entry exceeds allowed size".into()));
                }
                let entries = self
                    .table
                    .get(&self_)
                    .map_err(|e| wasmtime::Error::msg(e.to_string()))?
                    .entries
                    .clone();
                let mut guard = entries.lock().unwrap_or_else(|e| e.into_inner());
                guard.insert(key, value);
                Ok(Ok(()))
            }

            fn drop(&mut self, rep: Resource<ZedKeyValueResource>) -> wasmtime::Result<()> {
                let _ = self.table.delete(rep);
                Ok(())
            }
        }
    };
}

macro_rules! impl_legacy_worktree {
    ($mod_path:ident) => {
        impl $mod_path::HostWorktree for ZedStoreState {
            fn read_text_file(
                &mut self,
                self_: Resource<ZedWorktreeResource>,
                path: String,
            ) -> wasmtime::Result<Result<String, String>> {
                if let Err(err) = self.check_budget() {
                    return Ok(Err(err));
                }
                let root = self
                    .table
                    .get(&self_)
                    .map_err(|e| wasmtime::Error::msg(e.to_string()))?
                    .root_path
                    .clone();
                Ok(read_worktree_text_file(&root, &path))
            }

            fn which(
                &mut self,
                _self_: Resource<ZedWorktreeResource>,
                binary_name: String,
            ) -> wasmtime::Result<Option<String>> {
                Ok(which_in_path(&binary_name))
            }

            fn shell_env(
                &mut self,
                self_: Resource<ZedWorktreeResource>,
            ) -> wasmtime::Result<Vec<(String, String)>> {
                let env = &self
                    .table
                    .get(&self_)
                    .map_err(|e| wasmtime::Error::msg(e.to_string()))?
                    .shell_env;
                Ok(sanitized_shell_env(env))
            }

            fn drop(&mut self, rep: Resource<ZedWorktreeResource>) -> wasmtime::Result<()> {
                let _ = self.table.delete(rep);
                Ok(())
            }
        }
    };
}

impl_root_worktree!(v0_8_0);
impl_root_worktree!(v0_6_0);
impl_root_worktree!(v0_5_0);
impl_root_worktree!(v0_4_0);
impl_root_worktree!(v0_3_0);
impl_root_worktree!(v0_2_0);
impl_root_worktree!(v0_1_0);
impl_root_worktree!(v0_0_6);
impl_legacy_worktree!(v0_0_4);
impl_legacy_worktree!(v0_0_1);

impl_root_project!(v0_8_0);
impl_root_project!(v0_6_0);
impl_root_project!(v0_5_0);
impl_root_project!(v0_4_0);
impl_root_project!(v0_3_0);
impl_root_project!(v0_2_0);

impl_root_kv!(v0_8_0);
impl_root_kv!(v0_6_0);
impl_root_kv!(v0_5_0);
impl_root_kv!(v0_4_0);
impl_root_kv!(v0_3_0);
impl_root_kv!(v0_2_0);
impl_root_kv!(v0_1_0);

// 0.8.0 root Host (has bzip2 variants)
impl v0_8_0::ExtensionImports for ZedStoreState {
    fn get_settings(
        &mut self,
        path: Option<v0_8_0::SettingsLocation>,
        category: String,
        key: Option<String>,
    ) -> wasmtime::Result<Result<String, String>> {
        let loc = path.map(|p| ZedSettingsLocation {
            worktree_id: p.worktree_id,
            path: p.path,
        });
        Ok(ZedStoreState::get_settings(
            self,
            loc,
            &category,
            key.as_deref(),
        ))
    }

    fn download_file(
        &mut self,
        url: String,
        file_path: String,
        file_type: v0_8_0::DownloadedFileType,
    ) -> wasmtime::Result<Result<(), String>> {
        let ty = match file_type {
            v0_8_0::DownloadedFileType::Bzip2 => ZedDownloadedFileType::Bzip2,
            v0_8_0::DownloadedFileType::Bzip2Tar => ZedDownloadedFileType::Bzip2Tar,
            v0_8_0::DownloadedFileType::Gzip => ZedDownloadedFileType::Gzip,
            v0_8_0::DownloadedFileType::GzipTar => ZedDownloadedFileType::GzipTar,
            v0_8_0::DownloadedFileType::Zip => ZedDownloadedFileType::Zip,
            v0_8_0::DownloadedFileType::Uncompressed => ZedDownloadedFileType::Uncompressed,
        };
        Ok(ZedStoreState::download_file(self, &url, &file_path, ty))
    }

    fn make_file_executable(&mut self, filepath: String) -> wasmtime::Result<Result<(), String>> {
        Ok(make_file_executable(&self.workdir, &filepath))
    }

    fn set_language_server_installation_status(
        &mut self,
        language_server_name: String,
        status: v0_8_0::LanguageServerInstallationStatus,
    ) -> wasmtime::Result<()> {
        let mapped = match status {
            v0_8_0::LanguageServerInstallationStatus::None => ZedLsInstallationStatus::None,
            v0_8_0::LanguageServerInstallationStatus::Downloading => {
                ZedLsInstallationStatus::Downloading
            }
            v0_8_0::LanguageServerInstallationStatus::CheckingForUpdate => {
                ZedLsInstallationStatus::CheckingForUpdate
            }
            v0_8_0::LanguageServerInstallationStatus::Failed(msg) => {
                ZedLsInstallationStatus::Failed(msg)
            }
        };
        self.set_ls_status(&language_server_name, mapped);
        Ok(())
    }
}

macro_rules! impl_modern_root_host {
    ($mod_path:ident) => {
        impl $mod_path::ExtensionImports for ZedStoreState {
            fn get_settings(
                &mut self,
                path: Option<$mod_path::SettingsLocation>,
                category: String,
                key: Option<String>,
            ) -> wasmtime::Result<Result<String, String>> {
                let loc = path.map(|p| ZedSettingsLocation {
                    worktree_id: p.worktree_id,
                    path: p.path,
                });
                Ok(ZedStoreState::get_settings(
                    self,
                    loc,
                    &category,
                    key.as_deref(),
                ))
            }

            fn download_file(
                &mut self,
                url: String,
                file_path: String,
                file_type: $mod_path::DownloadedFileType,
            ) -> wasmtime::Result<Result<(), String>> {
                let ty = match file_type {
                    $mod_path::DownloadedFileType::Gzip => ZedDownloadedFileType::Gzip,
                    $mod_path::DownloadedFileType::GzipTar => ZedDownloadedFileType::GzipTar,
                    $mod_path::DownloadedFileType::Zip => ZedDownloadedFileType::Zip,
                    $mod_path::DownloadedFileType::Uncompressed => {
                        ZedDownloadedFileType::Uncompressed
                    }
                };
                Ok(ZedStoreState::download_file(self, &url, &file_path, ty))
            }

            fn make_file_executable(
                &mut self,
                filepath: String,
            ) -> wasmtime::Result<Result<(), String>> {
                Ok(make_file_executable(&self.workdir, &filepath))
            }

            fn set_language_server_installation_status(
                &mut self,
                language_server_name: String,
                status: $mod_path::LanguageServerInstallationStatus,
            ) -> wasmtime::Result<()> {
                let mapped = match status {
                    $mod_path::LanguageServerInstallationStatus::None => {
                        ZedLsInstallationStatus::None
                    }
                    $mod_path::LanguageServerInstallationStatus::Downloading => {
                        ZedLsInstallationStatus::Downloading
                    }
                    $mod_path::LanguageServerInstallationStatus::CheckingForUpdate => {
                        ZedLsInstallationStatus::CheckingForUpdate
                    }
                    $mod_path::LanguageServerInstallationStatus::Failed(msg) => {
                        ZedLsInstallationStatus::Failed(msg)
                    }
                };
                self.set_ls_status(&language_server_name, mapped);
                Ok(())
            }
        }
    };
}

impl_modern_root_host!(v0_6_0);
impl_modern_root_host!(v0_5_0);
impl_modern_root_host!(v0_4_0);
impl_modern_root_host!(v0_3_0);
impl_modern_root_host!(v0_2_0);
impl_modern_root_host!(v0_1_0);
impl_modern_root_host!(v0_0_6);

impl v0_0_4::ExtensionImports for ZedStoreState {
    fn current_platform(
        &mut self,
    ) -> wasmtime::Result<(
        v0_6_0::zed::extension::platform::Os,
        v0_6_0::zed::extension::platform::Architecture,
    )> {
        v0_6_0::zed::extension::platform::Host::current_platform(self)
    }

    fn node_binary_path(&mut self) -> wasmtime::Result<Result<String, String>> {
        v0_8_0::zed::extension::nodejs::Host::node_binary_path(self)
    }

    fn npm_package_latest_version(
        &mut self,
        package_name: String,
    ) -> wasmtime::Result<Result<String, String>> {
        v0_8_0::zed::extension::nodejs::Host::npm_package_latest_version(self, package_name)
    }

    fn npm_package_installed_version(
        &mut self,
        package_name: String,
    ) -> wasmtime::Result<Result<Option<String>, String>> {
        v0_8_0::zed::extension::nodejs::Host::npm_package_installed_version(self, package_name)
    }

    fn npm_install_package(
        &mut self,
        package_name: String,
        version: String,
    ) -> wasmtime::Result<Result<(), String>> {
        v0_8_0::zed::extension::nodejs::Host::npm_install_package(self, package_name, version)
    }

    fn latest_github_release(
        &mut self,
        repo: String,
        options: v0_6_0::zed::extension::github::GithubReleaseOptions,
    ) -> wasmtime::Result<Result<v0_6_0::zed::extension::github::GithubRelease, String>> {
        v0_6_0::zed::extension::github::Host::latest_github_release(self, repo, options)
    }

    fn download_file(
        &mut self,
        url: String,
        file_path: String,
        file_type: v0_0_4::DownloadedFileType,
    ) -> wasmtime::Result<Result<(), String>> {
        let ty = match file_type {
            v0_0_4::DownloadedFileType::Gzip => ZedDownloadedFileType::Gzip,
            v0_0_4::DownloadedFileType::GzipTar => ZedDownloadedFileType::GzipTar,
            v0_0_4::DownloadedFileType::Zip => ZedDownloadedFileType::Zip,
            v0_0_4::DownloadedFileType::Uncompressed => ZedDownloadedFileType::Uncompressed,
        };
        Ok(ZedStoreState::download_file(self, &url, &file_path, ty))
    }

    fn make_file_executable(&mut self, filepath: String) -> wasmtime::Result<Result<(), String>> {
        Ok(make_file_executable(&self.workdir, &filepath))
    }

    fn set_language_server_installation_status(
        &mut self,
        server_name: String,
        status: v0_0_4::LanguageServerInstallationStatus,
    ) -> wasmtime::Result<()> {
        let mapped = match status {
            v0_0_4::LanguageServerInstallationStatus::None => ZedLsInstallationStatus::None,
            v0_0_4::LanguageServerInstallationStatus::Downloading => {
                ZedLsInstallationStatus::Downloading
            }
            v0_0_4::LanguageServerInstallationStatus::CheckingForUpdate => {
                ZedLsInstallationStatus::CheckingForUpdate
            }
            v0_0_4::LanguageServerInstallationStatus::Failed(msg) => {
                ZedLsInstallationStatus::Failed(msg)
            }
        };
        self.set_ls_status(&server_name, mapped);
        Ok(())
    }
}

impl v0_0_1::ExtensionImports for ZedStoreState {
    fn current_platform(
        &mut self,
    ) -> wasmtime::Result<(
        v0_6_0::zed::extension::platform::Os,
        v0_6_0::zed::extension::platform::Architecture,
    )> {
        v0_6_0::zed::extension::platform::Host::current_platform(self)
    }

    fn node_binary_path(&mut self) -> wasmtime::Result<Result<String, String>> {
        v0_8_0::zed::extension::nodejs::Host::node_binary_path(self)
    }

    fn npm_package_latest_version(
        &mut self,
        package_name: String,
    ) -> wasmtime::Result<Result<String, String>> {
        v0_8_0::zed::extension::nodejs::Host::npm_package_latest_version(self, package_name)
    }

    fn npm_package_installed_version(
        &mut self,
        package_name: String,
    ) -> wasmtime::Result<Result<Option<String>, String>> {
        v0_8_0::zed::extension::nodejs::Host::npm_package_installed_version(self, package_name)
    }

    fn npm_install_package(
        &mut self,
        package_name: String,
        version: String,
    ) -> wasmtime::Result<Result<(), String>> {
        v0_8_0::zed::extension::nodejs::Host::npm_install_package(self, package_name, version)
    }

    fn latest_github_release(
        &mut self,
        repo: String,
        options: v0_6_0::zed::extension::github::GithubReleaseOptions,
    ) -> wasmtime::Result<Result<v0_6_0::zed::extension::github::GithubRelease, String>> {
        v0_6_0::zed::extension::github::Host::latest_github_release(self, repo, options)
    }

    fn download_file(
        &mut self,
        url: String,
        output_filename: String,
        file_type: v0_0_1::DownloadedFileType,
    ) -> wasmtime::Result<Result<(), String>> {
        let ty = match file_type {
            v0_0_1::DownloadedFileType::Gzip => ZedDownloadedFileType::Gzip,
            v0_0_1::DownloadedFileType::GzipTar => ZedDownloadedFileType::GzipTar,
            v0_0_1::DownloadedFileType::Zip => ZedDownloadedFileType::Zip,
            v0_0_1::DownloadedFileType::Uncompressed => ZedDownloadedFileType::Uncompressed,
        };
        Ok(ZedStoreState::download_file(
            self,
            &url,
            &output_filename,
            ty,
        ))
    }

    fn set_language_server_installation_status(
        &mut self,
        server_name: String,
        status: v0_0_1::LanguageServerInstallationStatus,
    ) -> wasmtime::Result<()> {
        let mapped = match status {
            v0_0_1::LanguageServerInstallationStatus::CheckingForUpdate => {
                ZedLsInstallationStatus::CheckingForUpdate
            }
            v0_0_1::LanguageServerInstallationStatus::Downloaded
            | v0_0_1::LanguageServerInstallationStatus::Cached => ZedLsInstallationStatus::None,
            v0_0_1::LanguageServerInstallationStatus::Downloading => {
                ZedLsInstallationStatus::Downloading
            }
            v0_0_1::LanguageServerInstallationStatus::Failed(msg) => {
                ZedLsInstallationStatus::Failed(msg)
            }
        };
        self.set_ls_status(&server_name, mapped);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zed_runtime::http::{ZedHttpResponseData, ZedHttpResponseStreamData};

    struct MockRegistryHttp {
        seen: Mutex<Vec<String>>,
    }

    impl ZedHttpHandler for MockRegistryHttp {
        fn fetch(
            &self,
            req: &ZedHttpRequest,
            _deadline: Instant,
            _cancel: &AtomicBool,
        ) -> Result<ZedHttpResponseData, String> {
            self.seen.lock().unwrap().push(req.url.clone());
            Ok(ZedHttpResponseData {
                headers: vec![],
                body: br#"{"version":"1.2.3"}"#.to_vec(),
            })
        }

        fn fetch_stream(
            &self,
            _req: &ZedHttpRequest,
            _deadline: Instant,
            _cancel: &AtomicBool,
        ) -> Result<ZedHttpResponseStreamData, String> {
            unreachable!()
        }
    }

    #[test]
    fn npm_package_validation_rejects_protocol_and_specifier_injections() {
        assert_eq!(
            validate_npm_package_name("ark-lsp").unwrap(),
            vec!["ark-lsp"]
        );
        assert_eq!(
            validate_npm_package_name("@arkts/language-server").unwrap(),
            vec!["@arkts", "language-server"]
        );
        assert_eq!(
            validate_npm_package_name("@types/node_1.2").unwrap(),
            vec!["@types", "node_1.2"]
        );

        let rejected = [
            "",
            ".hidden",
            "-flag",
            "..",
            "a..b",
            "file:local",
            "git+https://example.invalid/pkg",
            "foo@bar",
            "foo@1.0.0",
            "foo?query=1",
            "foo#frag",
            "foo/bar",
            "foo\\bar",
            "foo bar",
            "@/pkg",
            "@scope/",
            "@scope",
            "@scope/a/b",
            "@a@b/pkg",
            "@scope/pkg@1.0.0",
            "@.scope/pkg",
            "@-scope/pkg",
            "@scope/.pkg",
            "@scope/-pkg",
            "@scope/a..b",
            "@a..b/pkg",
        ];

        let http = MockRegistryHttp {
            seen: Mutex::new(Vec::new()),
        };
        let node = DefaultNodeHandler;
        let cancel = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(5);
        let dir = tempfile::tempdir().unwrap();

        for bad in rejected {
            assert!(validate_npm_package_name(bad).is_err(), "accepted {bad:?}");
            assert!(
                node.npm_package_latest_version(bad, &http, deadline, &cancel)
                    .is_err(),
                "latest allowed {bad:?}"
            );
            assert!(
                node.npm_package_installed_version(dir.path(), bad).is_err(),
                "installed allowed {bad:?}"
            );
            assert!(
                node.npm_install_package(dir.path(), bad, "1.0.0", deadline, &cancel)
                    .is_err(),
                "install allowed {bad:?}"
            );
        }
        assert!(http.seen.lock().unwrap().is_empty());

        let ver = node
            .npm_package_latest_version("@arkts/language-server", &http, deadline, &cancel)
            .unwrap();
        assert_eq!(ver, "1.2.3");
        assert_eq!(
            http.seen.lock().unwrap().as_slice(),
            ["https://registry.npmjs.org/@arkts%2Flanguage-server/latest"]
        );
    }
}
