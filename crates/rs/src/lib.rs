//! `open-deveco-rs` 独立 Rust 鸿蒙原生开发工具链适配模块。
//!
//! 对接 `ohpm-rs build`、`napi-ohos`、`harmony-contrib/openharmony-ability`
//! 以及 `rust-analyzer`（支持鸿蒙 `.so` 原生库与 ArkTS NAPI/UniFFI 互操作工程）。

use open_deveco_core::{
    Diagnostic, DiagnosticSeverity, LanguageBuildAction, LanguageBuildReport, LanguageBuildRequest,
};
use open_deveco_toolchain as tools;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use open_deveco_core::{
    CoreError, CoreResult, LanguageId, LanguageToolchainReport, LanguageToolchainService,
    ToolchainSettings,
};

mod bindings;
mod host;
use tools::ohos::{self, Abi, Profile};

/// Rust-on-OpenHarmony 工具链与工程探测管理器。
#[derive(Debug, Default)]
pub struct RustOhosManager;

impl RustOhosManager {
    pub fn new() -> Self {
        Self
    }

    fn resolve_bin(settings: &ToolchainSettings, names: &[&str]) -> Option<PathBuf> {
        if let Some(cargo_home) = settings
            .cargo_home
            .as_ref()
            .map(std::ffi::OsString::from)
            .or_else(|| env::var_os("CARGO_HOME"))
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
        {
            let bin = cargo_home.join("bin");
            for name in names {
                let p = bin.join(name);
                if p.is_absolute() && p.is_file() {
                    return Some(p);
                }
            }
        }
        if let Some(path_var) = env::var_os("PATH") {
            for dir in env::split_paths(&path_var) {
                for name in names {
                    let p = dir.join(name);
                    if p.is_absolute() && p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        // Finder-launched macOS applications may not inherit a shell PATH.
        let bin = env::home_dir()?.join(".cargo/bin");
        names
            .iter()
            .map(|name| bin.join(name))
            .find(|p| p.is_absolute() && p.is_file())
    }

    /// 扫描工作区中的 `Cargo.toml`、`ohpm-rs` 或 NAPI Rust 原生子工程。
    pub fn discover_rust_manifests(workspace_root: &Path) -> Vec<PathBuf> {
        tools::discover(workspace_root, false, |name| name == "Cargo.toml")
    }
}

impl LanguageToolchainService for RustOhosManager {
    fn name(&self) -> &'static str {
        "rs-manager(ohpm-rs+cargo+rust-analyzer)"
    }

    fn language(&self) -> LanguageId {
        LanguageId::Rust
    }

    fn detect_toolchain(
        &self,
        workspace_root: Option<&Path>,
        toolchain: &ToolchainSettings,
    ) -> LanguageToolchainReport {
        let cli = builder(toolchain).ok();
        let ra = Self::resolve_bin(
            toolchain,
            if cfg!(target_os = "windows") {
                &["rust-analyzer.exe", "rust-analyzer"]
            } else {
                &["rust-analyzer"]
            },
        );
        let sdk_root = toolchain
            .sdk_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let project_files = workspace_root
            .map(Self::discover_rust_manifests)
            .unwrap_or_default();
        let available = cli.is_some();
        log::info!(
            "Detected Rust OHOS toolchain (available={}, manifests={})",
            available,
            project_files.len()
        );

        LanguageToolchainReport {
            language: LanguageId::Rust,
            backend_name: self.name().to_owned(),
            available,
            sdk_or_root: sdk_root,
            compiler_path: Self::resolve_bin(
                toolchain,
                if cfg!(target_os = "windows") {
                    &["rustc.exe", "rustc"]
                } else {
                    &["rustc"]
                },
            ),
            package_manager_path: cli,
            lsp_server_path: ra,
            project_files,
            notes: "ohpm-rs >= 0.7.0 (native build), napi-ohos, rust-analyzer".to_owned(),
        }
    }

    fn build_command_preview(
        &self,
        root: &Path,
        settings: &ToolchainSettings,
    ) -> CoreResult<Vec<String>> {
        let cmd = build_command(
            builder(settings)?,
            settings,
            &Profile::load(root, settings)?,
        );
        Ok(std::iter::once(cmd.get_program())
            .chain(cmd.get_args())
            .map(|v| v.to_string_lossy().into_owned())
            .collect())
    }

    fn run(
        &self,
        action: LanguageBuildAction,
        job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        ohos::check_paths(job.root, job.toolchain, &["Cargo.toml"])?;
        if !job.root.join("Cargo.toml").is_file() {
            return Err(CoreError::InvalidInput(format!(
                "missing {}",
                job.root.join("Cargo.toml").display()
            )));
        }
        let mut cmd = match action {
            LanguageBuildAction::GenerateBindings => return self.generate_bindings(job),
            LanguageBuildAction::Build => {
                let profile = Profile::load(job.root, job.toolchain)?;
                for target in &profile.targets {
                    ohos::check_paths(
                        job.root,
                        job.toolchain,
                        &[
                            "dist",
                            "dist/index.d.ts",
                            &format!("dist/{}", target.directory()),
                        ],
                    )?;
                }
                build_command(builder(job.toolchain)?, job.toolchain, &profile)
            }
            LanguageBuildAction::Clean | LanguageBuildAction::Test => {
                let mut cmd = Command::new(
                    Self::resolve_bin(job.toolchain, &["cargo", "cargo.exe"])
                        .ok_or_else(|| tools::failure("cargo not found"))?,
                );
                if action == LanguageBuildAction::Test {
                    host::test_command(&mut cmd);
                } else {
                    cmd.arg("clean");
                }
                cmd
            }
        };
        cargo_env(&mut cmd, job.toolchain);
        let root = job.root;
        let mut messages = tools::CompilerMessages::default();
        let mut report = LanguageBuildReport::default();
        let mut missing_build = false;
        let mut failures = host::Failures::default();
        report.success = tools::stream(&mut cmd, job, |line| {
            missing_build |= line.contains("unrecognized subcommand 'build'");
            if action == LanguageBuildAction::Test {
                failures.observe(root, line);
            }
            if let Some(d) = rustc(root, line).or_else(|| messages.parse(root, line)) {
                report.diagnostics.push(d);
            }
        })?;
        if action == LanguageBuildAction::Test {
            failures.finish(root, &mut report);
        }
        if !report.success && missing_build && action == LanguageBuildAction::Build {
            return Err(tools::failure(format!(
                "{}: native builds require ohpm-rs >= 0.7.0 (ToolchainSettings.ohpm_path)",
                cmd.get_program().to_string_lossy()
            )));
        }
        if report.success && action == LanguageBuildAction::Build {
            report.artifacts = self.detect_bindings(root)?;
        }
        Ok(report)
    }

    fn detect_bindings(&self, root: &Path) -> CoreResult<Vec<PathBuf>> {
        if root.join("dist").is_symlink() {
            return Err(CoreError::InvalidInput("linked dist directory".into()));
        }
        Ok(tools::discover(&root.join("dist"), true, |n| {
            n.ends_with(".so") || n.ends_with(".d.ts")
        }))
    }

    fn generate_bindings(
        &self,
        job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        bindings::generate(self, job)
    }

    fn format_file(
        &self,
        path: &Path,
        content: &str,
        settings: &ToolchainSettings,
    ) -> CoreResult<String> {
        let bin = Self::resolve_bin(settings, &["rustfmt", "rustfmt.exe"])
            .ok_or(CoreError::MissingFormatter("rustfmt"))?;
        let mut cmd = Command::new(bin);
        cargo_env(&mut cmd, settings);
        if let Some(dir) = path.parent() {
            cmd.current_dir(dir);
        }
        cmd.args(["--emit", "stdout", "--edition", &edition(path)]);
        tools::format(&mut cmd, content)
    }
}

fn cargo_env(cmd: &mut Command, settings: &ToolchainSettings) {
    if let Some(home) = &settings.cargo_home {
        cmd.env("CARGO_HOME", home);
        let path = env::var_os("PATH").unwrap_or_default();
        let paths = std::iter::once(Path::new(home).join("bin")).chain(env::split_paths(&path));
        if let Ok(value) = env::join_paths(paths) {
            cmd.env("PATH", value);
        }
    }
}

fn edition(path: &Path) -> String {
    for dir in path.ancestors().skip(1) {
        let Ok(text) = fs::read_to_string(dir.join("Cargo.toml")) else {
            continue;
        };
        let Ok(data) = toml::from_str::<toml::Table>(&text) else {
            continue;
        };
        let package = data.get("package").and_then(|p| p.get("edition"));
        let workspace = data
            .get("workspace")
            .and_then(|w| w.get("package"))
            .and_then(|p| p.get("edition"));
        if let Some(value) = package
            .and_then(|v| v.as_str())
            .or_else(|| workspace.and_then(|v| v.as_str()))
        {
            return value.to_string();
        }
    }
    "2021".to_owned()
}

fn builder(settings: &ToolchainSettings) -> CoreResult<PathBuf> {
    // The general OHPM preference may point to the Node.js package manager.
    // Only the native CLI has the Rust build command.
    if let Some(path) = settings.ohpm_path.as_deref().map(str::trim).map(Path::new)
        && matches!(
            path.file_stem().and_then(|s| s.to_str()),
            Some("ohpm-rs" | "ohpmrs")
        )
    {
        if !path.is_absolute() || !path.is_file() {
            return Err(tools::failure(format!(
                "invalid ohpm-rs path: {}",
                path.display()
            )));
        }
        return Ok(path.to_owned());
    }
    RustOhosManager::resolve_bin(
        settings,
        &["ohpm-rs", "ohpm-rs.exe", "ohpmrs", "ohpmrs.exe"],
    )
    .ok_or_else(|| tools::failure("ohpm-rs >= 0.7.0 required for native builds"))
}

fn build_command(bin: PathBuf, settings: &ToolchainSettings, profile: &Profile) -> Command {
    let mut cmd = Command::new(bin);
    cmd.arg("build");
    for target in &profile.targets {
        cmd.args([
            "--arch",
            match target {
                Abi::Arm64 => "arm64",
                Abi::X86_64 => "x86_64",
                Abi::Arm32 => "arm32",
            },
        ]);
    }
    if let Some(dir) = tools::ndk(settings) {
        cmd.arg("--sdk-native").arg(dir);
    }
    cmd
}

fn rustc(root: &Path, line: &str) -> Option<Diagnostic> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let msg = if value["reason"] == "compiler-message" {
        &value["message"]
    } else {
        &value
    };
    let severity = match msg["level"].as_str()? {
        "error" | "failure-note" => DiagnosticSeverity::Error,
        "warning" => DiagnosticSeverity::Warning,
        "note" | "help" => DiagnosticSeverity::Information,
        _ => return None,
    };
    let spans = msg["spans"].as_array()?;
    let span = spans
        .iter()
        .find(|s| s["is_primary"] == true)
        .or_else(|| spans.first())?;
    let file = span["file_name"].as_str()?;
    // Cargo workspace member spans can be relative to the outer workspace.
    let path = root
        .ancestors()
        .map(|p| p.join(file))
        .find(|p| p.is_file())
        .unwrap_or_else(|| root.join(file));
    Some(Diagnostic {
        file: path,
        line: u32::try_from(span["line_start"].as_u64()?).ok()?,
        column: u32::try_from(span["column_start"].as_u64()?).ok()?,
        severity,
        code: msg["code"]["code"].as_str().map(str::to_owned),
        message: msg["message"].as_str()?.to_owned(),
        range: None,
    })
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn discovers_rust_manifests_and_reports_language() {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_rs_{uniq}"));
        let native_dir = dir.join("native");
        fs::create_dir_all(&native_dir).unwrap();
        fs::write(
            native_dir.join("Cargo.toml"),
            "[package]\nname = \"ohos_native\"\n",
        )
        .unwrap();

        let mgr = RustOhosManager::new();
        assert_eq!(mgr.language(), LanguageId::Rust);
        let report = mgr.detect_toolchain(Some(&dir), &ToolchainSettings::default());
        assert_eq!(report.project_files, vec![native_dir.join("Cargo.toml")]);

        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn rustc_primary_span_and_rendered_build_errors() {
        let root = Path::new("demo");
        let msg = serde_json::json!({"level":"error","code":{"code":"E0425"},"message":"unknown name",
            "spans":[{},{"is_primary":true,"file_name":"lib.rs","line_start":7,"column_start":2}]});
        let raw = rustc(root, &msg.to_string()).unwrap();
        let cargo = serde_json::json!({"reason":"compiler-message","message":msg});
        assert_eq!(rustc(root, &cargo.to_string()), Some(raw.clone()));
        assert_eq!(raw.file, root.join("lib.rs"));
        assert_eq!(
            (raw.line, raw.column, raw.code.as_deref()),
            (7, 2, Some("E0425"))
        );
        let mut text = tools::CompilerMessages::default();
        text.parse(root, "error[E0425]: unknown name");
        assert_eq!(
            text.parse(root, " --> src/lib.rs:7:2").unwrap().message,
            raw.message
        );
    }

    #[test]
    fn configured_native_cli_and_dist_are_scoped_to_the_selected_crate() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("demo project");
        fs::create_dir_all(root.join("native/llvm")).unwrap();
        fs::create_dir_all(root.join("dist/arm64-v8a")).unwrap();
        let cli = root.join("ohpm-rs");
        fs::write(&cli, "").unwrap();
        let settings = ToolchainSettings {
            ohpm_path: Some(cli.display().to_string()),
            sdk_path: Some(root.display().to_string()),
            ..Default::default()
        };
        let mgr = RustOhosManager;
        let args = mgr.build_command_preview(&root, &settings).unwrap();
        assert_eq!(args[0], cli.display().to_string());
        assert_eq!(args[1..5], ["build", "--arch", "arm64", "--sdk-native"]);
        assert_eq!(args[5], root.join("native").display().to_string());
        assert_eq!(args.len(), 6);
        for name in [
            "dist/arm64-v8a/libdemo.so",
            "dist/index.d.ts",
            "unrelated.d.ts",
        ] {
            fs::write(root.join(name), "").unwrap();
        }
        assert_eq!(mgr.detect_bindings(&root).unwrap().len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn old_package_manager_reports_the_required_native_cli() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("ohpm-rs");
        fs::write(tmp.path().join("Cargo.toml"), "[workspace]").unwrap();
        fs::write(
            &bin,
            "#!/bin/sh\necho \"error: unrecognized subcommand 'build'\" >&2\nexit 2\n",
        )
        .unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        let settings = ToolchainSettings {
            ohpm_path: Some(bin.display().to_string()),
            ..Default::default()
        };
        let mut job = LanguageBuildRequest {
            root: tmp.path(),
            toolchain: &settings,
            cancel: &Default::default(),
            output: &mut |_| {},
        };
        assert!(
            RustOhosManager
                .run_build(&mut job)
                .unwrap_err()
                .to_string()
                .contains("ohpm-rs >= 0.7.0")
        );
    }

    #[test]
    #[ignore = "requires OHPM_RS, OHOS_SDK_ROOT and the arm64 OHOS Rust target"]
    fn native_rust_smoke() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("native demo");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("Cargo.toml"),"[package]\nname='native_demo'\nversion='0.1.0'\nedition='2021'\n[lib]\ncrate-type=['cdylib']\n").unwrap();
        let file = root.join("src/lib.rs");
        fs::write(&file, "pub fn demo(){}").unwrap();
        let settings = ToolchainSettings {
            sdk_path: Some(env::var("OHOS_SDK_ROOT").unwrap()),
            ohpm_path: Some(env::var("OHPM_RS").unwrap()),
            ..Default::default()
        };
        let mut job = LanguageBuildRequest {
            root: &root,
            toolchain: &settings,
            cancel: &Default::default(),
            output: &mut |line| eprintln!("{line}"),
        };
        let report = RustOhosManager.generate_bindings(&mut job).unwrap();
        assert!(report.success);
        assert!(report.artifacts.iter().any(|p| p.ends_with("index.d.ts")));
        assert!(
            report
                .artifacts
                .iter()
                .any(|p| p.ends_with("libnative_demo.so"))
        );
        let formatted = RustOhosManager
            .format_file(&file, "pub fn draft( ){}", &settings)
            .unwrap();
        assert!(formatted.contains("draft()"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "pub fn demo(){}");
        fs::write(&file, "pub fn bad(){missing();}").unwrap();
        let report = RustOhosManager.run_build(&mut job).unwrap();
        assert!(!report.success);
        assert_eq!(report.diagnostics[0].file, file);
        assert_eq!(report.diagnostics[0].column, 14);
    }
}
