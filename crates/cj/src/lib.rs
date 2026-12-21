//! `open-deveco-cj` 独立仓颉（Cangjie）语言与工具链适配模块。
//!
//! 负责探测 `CANGJIE_HOME`、`cjc`、`cjpm`、`cjfmt` 与 `LSPServer`，
//! 识别工程内 `cjpm.toml`、`*.cj` 及 HarmonyOS `@Interop` 互操作工程骨架。

mod bindings;
use open_deveco_core::{LanguageBuildAction, LanguageBuildReport, LanguageBuildRequest};
use open_deveco_toolchain as tools;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tools::ohos::{self, Abi, Profile};

use open_deveco_core::{
    CoreError, CoreResult, LanguageId, LanguageToolchainReport, LanguageToolchainService,
    ToolchainSettings,
};

/// 仓颉工具链与 `cjpm` / ArkTS `@Interop` 适配管理器。
#[derive(Debug, Default)]
pub struct CangjieManager;

impl CangjieManager {
    pub fn new() -> Self {
        Self
    }

    pub fn cangjie_home(toolchain: &ToolchainSettings) -> Option<PathBuf> {
        if let Some(dir) = &toolchain.cangjie_home {
            return Some(PathBuf::from(dir));
        }
        if let Some(sdk) = toolchain
            .sdk_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let root = Path::new(sdk);
            for candidate in [
                root.join("cangjie"),
                root.join("default/cangjie"),
                root.join("toolchains/cangjie"),
            ] {
                if candidate.is_dir() {
                    return Some(candidate);
                }
            }
        }
        if let Some(env_home) = env::var_os("CANGJIE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
        {
            return Some(env_home);
        }
        None
    }

    fn resolve_tool(home: Option<&Path>, names: &[&str]) -> Option<PathBuf> {
        if let Some(base) = home {
            for sub in [base.join("bin"), base.join("tools/bin"), base.to_path_buf()] {
                for name in names {
                    let p = sub.join(name);
                    if p.is_absolute() && p.is_file() {
                        return Some(p);
                    }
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
        None
    }

    /// 在工作区中检索 `cjpm.toml` 与典型仓颉配置文件（用于工程识别与构建预览）。
    pub fn discover_cangjie_manifests(workspace_root: &Path) -> Vec<PathBuf> {
        tools::discover(workspace_root, false, |name| name == "cjpm.toml")
    }
}

impl LanguageToolchainService for CangjieManager {
    fn name(&self) -> &'static str {
        "cj-manager(cjc+cjpm+LSPServer)"
    }

    fn language(&self) -> LanguageId {
        LanguageId::Cangjie
    }

    fn detect_toolchain(
        &self,
        workspace_root: Option<&Path>,
        toolchain: &ToolchainSettings,
    ) -> LanguageToolchainReport {
        let home = Self::cangjie_home(toolchain);
        let cjc = Self::resolve_tool(
            home.as_deref(),
            if cfg!(target_os = "windows") {
                &["cjc.exe", "cjc"]
            } else {
                &["cjc"]
            },
        );
        let cjpm = Self::resolve_tool(
            home.as_deref(),
            if cfg!(target_os = "windows") {
                &["cjpm.exe", "cjpm"]
            } else {
                &["cjpm"]
            },
        );
        let lsp = Self::resolve_tool(
            home.as_deref(),
            if cfg!(target_os = "windows") {
                &["LSPServer.exe", "LSPServer"]
            } else {
                &["LSPServer"]
            },
        );
        let project_files = workspace_root
            .map(Self::discover_cangjie_manifests)
            .unwrap_or_default();
        let packages = project_files
            .iter()
            .filter_map(|p| {
                let root = p.parent()?;
                match manifest(root) {
                    Ok(data) => Some(
                        data.get("package")
                            .and_then(|p| p.get("name"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("workspace")
                            .to_owned(),
                    ),
                    Err(e) => Some(e.to_string()),
                }
            })
            .collect::<Vec<_>>();
        let available = cjc.is_some() || cjpm.is_some();
        log::info!(
            "Detected Cangjie toolchain (available={}, manifests={})",
            available,
            project_files.len()
        );

        LanguageToolchainReport {
            language: LanguageId::Cangjie,
            backend_name: self.name().to_owned(),
            available,
            sdk_or_root: home,
            compiler_path: cjc,
            package_manager_path: cjpm,
            lsp_server_path: lsp,
            project_files,
            notes: format!(
                "cjc/cjpm, cjfmt, LSPServer, @Interop[ArkTS] {}",
                packages.join(", ")
            ),
        }
    }

    fn build_command_preview(
        &self,
        root: &Path,
        settings: &ToolchainSettings,
    ) -> CoreResult<Vec<String>> {
        let targets = targets(root, settings)?;
        let executable = cjpm(settings)?.display().to_string();
        let mut preview = Vec::new();
        for triple in targets {
            if !preview.is_empty() {
                preview.push("\n".into());
            }
            preview.extend([
                executable.clone(),
                "build".into(),
                "--target".into(),
                triple.to_owned(),
            ]);
        }
        Ok(preview)
    }

    fn run(
        &self,
        action: LanguageBuildAction,
        job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        ohos::check_paths(job.root, job.toolchain, &["cjpm.toml"])?;
        let manifest = manifest(job.root)?;
        let (command, targets) = match action {
            LanguageBuildAction::GenerateBindings => return self.generate_bindings(job),
            LanguageBuildAction::Build => {
                ohos::check_paths(job.root, job.toolchain, &["target", "build", "dist"])?;
                let triples = targets(job.root, job.toolchain)?;
                for file in self.detect_bindings(job.root)? {
                    (job.output)(format!("[@Interop[ArkTS]] {}", file.display()));
                }
                ("build", triples.into_iter().map(Some).collect::<Vec<_>>())
            }
            LanguageBuildAction::Clean => ("clean", vec![None]),
            LanguageBuildAction::Test => ("test", vec![None]),
        };
        if let Some(name) = manifest
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(|v| v.as_str())
        {
            (job.output)(format!("[cjpm] {name}"));
        }
        let mut report = LanguageBuildReport::default();
        let root = job.root;
        let executable = cjpm(job.toolchain)?;
        for triple in targets {
            let mut cmd = Command::new(&executable);
            cmd.arg(command);
            if let Some(triple) = triple {
                cmd.args(["--target", triple]);
            }
            if let Some(home) = Self::cangjie_home(job.toolchain) {
                cmd.env("CANGJIE_HOME", home);
            }
            let mut messages = tools::CompilerMessages::default();
            report.success = tools::stream(&mut cmd, job, |line| {
                if let Some(d) = messages.parse(root, line) {
                    report.diagnostics.push(d);
                }
            })?;
            if !report.success {
                return Ok(report);
            }
        }
        if action == LanguageBuildAction::Build {
            ohos::check_paths(root, job.toolchain, &["target", "build", "dist"])?;
            for dir in ["target", "build", "dist"] {
                report
                    .artifacts
                    .extend(tools::discover(&root.join(dir), true, |name| {
                        name.ends_with(".so") || name.ends_with(".d.ts")
                    }));
            }
        }
        Ok(report)
    }

    fn generate_bindings(
        &self,
        job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        bindings::generate(self, job)
    }

    fn detect_bindings(&self, root: &Path) -> CoreResult<Vec<PathBuf>> {
        let mut files = Vec::new();
        for path in tools::discover(root, false, |name| name.ends_with(".cj")) {
            if path
                .ancestors()
                .skip(1)
                .take_while(|p| *p != root)
                .any(|p| p.join("cjpm.toml").is_file())
            {
                continue;
            }
            let text = fs::read_to_string(&path).map_err(tools::failure)?;
            if has_interop(&text) {
                files.push(path);
            }
        }
        Ok(files)
    }

    fn format_file(
        &self,
        path: &Path,
        content: &str,
        settings: &ToolchainSettings,
    ) -> CoreResult<String> {
        let home = Self::cangjie_home(settings);
        let bin = Self::resolve_tool(home.as_deref(), &["cjfmt", "cjfmt.exe"])
            .ok_or(CoreError::MissingFormatter("cjfmt"))?;
        let tmp = tempfile::tempdir().map_err(tools::failure)?;
        let input = tmp.path().join("input.cj");
        let output = tmp.path().join("output.cj");
        fs::write(&input, content).map_err(tools::failure)?;
        let mut cmd = Command::new(bin);
        if let Some(home) = home {
            cmd.env("CANGJIE_HOME", home);
        }
        cmd.current_dir(path.parent().unwrap_or(tmp.path()))
            .arg("-f")
            .arg(input)
            .arg("-o")
            .arg(&output);
        tools::format(&mut cmd, "")?;
        let formatted = fs::read_to_string(output).map_err(tools::failure)?;
        if !content.trim().is_empty() && formatted.trim().is_empty() {
            return Err(tools::failure("cjfmt returned empty output"));
        }
        Ok(formatted)
    }
}

fn targets(root: &Path, settings: &ToolchainSettings) -> CoreResult<Vec<&'static str>> {
    Profile::load(root, settings)?
        .targets
        .into_iter()
        .map(|target| match target {
            Abi::Arm64 => Ok("aarch64-linux-ohos"),
            Abi::X86_64 => Ok("x86_64-linux-ohos"),
            Abi::Arm32 => Err(CoreError::InvalidInput(
                "cjpm does not support the selected OHOS armeabi-v7a target".into(),
            )),
        })
        .collect()
}

fn manifest(root: &Path) -> CoreResult<toml::Table> {
    let file = root.join("cjpm.toml");
    let text = fs::read_to_string(&file)
        .map_err(|e| tools::failure(format!("{}: {e}", file.display())))?;
    let data = toml::from_str::<toml::Table>(&text)
        .map_err(|e| CoreError::InvalidInput(format!("{}: {e}", file.display())))?;
    if !data.contains_key("package") && !data.contains_key("workspace") {
        return Err(CoreError::InvalidInput(format!(
            "{}: missing [package] or [workspace]",
            file.display()
        )));
    }
    Ok(data)
}

fn cjpm(settings: &ToolchainSettings) -> CoreResult<PathBuf> {
    CangjieManager::resolve_tool(
        CangjieManager::cangjie_home(settings).as_deref(),
        &["cjpm", "cjpm.exe"],
    )
    .ok_or_else(|| tools::failure("cjpm not found in CANGJIE_HOME or PATH"))
}

fn has_interop(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    let mut depth = 0;
    while let Some(ch) = chars.next() {
        match ch {
            '/' if chars.next_if_eq(&'*').is_some() => depth += 1,
            '*' if depth > 0 && chars.next_if_eq(&'/').is_some() => depth -= 1,
            _ if depth > 0 => (),
            '/' if chars.next_if_eq(&'/').is_some() => {
                chars.by_ref().find(|c| *c == '\n');
            }
            '"' | '\'' => {
                while let Some(c) = chars.next() {
                    if c == '\\' {
                        chars.next();
                    } else if c == ch {
                        break;
                    }
                }
            }
            '@' if chars
                .clone()
                .filter(|c| !c.is_whitespace())
                .take(14)
                .eq("Interop[ArkTS]".chars()) =>
            {
                return true;
            }
            _ => (),
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn discovers_cjpm_manifests_and_reports_language() {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_cj_{uniq}"));
        let cj_dir = dir.join("entry/src/main/cangjie");
        fs::create_dir_all(&cj_dir).unwrap();
        fs::write(
            cj_dir.join("cjpm.toml"),
            "[package]\nname = \"ohos_app_cangjie_entry\"\n",
        )
        .unwrap();

        let mgr = CangjieManager::new();
        assert_eq!(mgr.language(), LanguageId::Cangjie);
        let report = mgr.detect_toolchain(Some(&dir), &ToolchainSettings::default());
        assert_eq!(report.project_files, vec![cj_dir.join("cjpm.toml")]);

        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn interop_and_target_checks_are_package_local() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let child = root.join("child");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("cjpm.toml"), "[package]").unwrap();
        fs::write(child.join("foo.cj"), "@Interop[ArkTS] public func f() {}").unwrap();
        assert!(CangjieManager.detect_bindings(root).unwrap().is_empty());
        assert_eq!(CangjieManager.detect_bindings(&child).unwrap().len(), 1);
        let settings = ToolchainSettings::default();
        assert_eq!(targets(root, &settings).unwrap(), ["aarch64-linux-ohos"]);
        fs::write(
            root.join("build-profile.json5"),
            "{buildOption:{externalNativeOptions:{abiFilters:['x86_64']}}}",
        )
        .unwrap();
        assert_eq!(targets(root, &settings).unwrap(), ["x86_64-linux-ohos"]);
        fs::write(
            root.join("build-profile.json5"),
            "{buildOption:{externalNativeOptions:{abiFilters:['armeabi-v7a']}}}",
        )
        .unwrap();
        assert!(targets(root, &settings).is_err());
    }

    #[test]
    fn interop_ignores_comments_and_strings() {
        assert!(has_interop("@Interop [ ArkTS ] public func demo() {}"));
        assert!(!has_interop(
            "// @Interop[ArkTS]\n/* @Interop[ArkTS] */ let x = \"@Interop[ArkTS]\""
        ));
        let mut parser = tools::CompilerMessages::default();
        let root = Path::new("sample");
        parser.parse(root, "error: expected identifier");
        let d = parser.parse(root, "  ==> src/main.cj:12:7:").unwrap();
        assert_eq!(
            (d.line, d.column, d.message.as_str()),
            (12, 7, "expected identifier")
        );
        assert_eq!(d.file, root.join("src/main.cj"));
    }

    #[test]
    #[cfg(unix)]
    fn cjpm_actions_and_formatting_use_the_selected_sdk() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let bin = root.join("cangjie/bin");
        fs::create_dir_all(&bin).unwrap();
        for (name, script) in [
            (
                "cjpm",
                "echo \"$1\"; if [ \"$1\" = build ]; then echo 'main.cj:3:4: error: bad type' >&2; exit 1; fi",
            ),
            (
                "cjfmt",
                "test \"$1\" = -f && test \"$3\" = -o && tr a-z A-Z < \"$2\" > \"$4\"",
            ),
        ] {
            let file = bin.join(name);
            fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let settings = ToolchainSettings {
            sdk_path: Some(root.display().to_string()),
            ..Default::default()
        };
        let src = root.join("main.cj");
        fs::write(&src, "@Interop[ArkTS]").unwrap();
        fs::write(root.join("cjpm.toml"), "[package]\nname='demo'").unwrap();
        assert_eq!(
            CangjieManager.detect_bindings(root).unwrap(),
            std::slice::from_ref(&src)
        );
        let mut lines = Vec::new();
        let mut job = LanguageBuildRequest {
            root,
            toolchain: &settings,
            cancel: &Default::default(),
            output: &mut |line| lines.push(line),
        };
        let report = CangjieManager.run_build(&mut job).unwrap();
        assert!(!report.success);
        assert_eq!(report.diagnostics[0].file, src);
        assert!(CangjieManager.run_clean(&mut job).unwrap().success);
        assert!(
            CangjieManager
                .run(LanguageBuildAction::Test, &mut job)
                .unwrap()
                .success
        );
        assert!(
            ["build", "clean", "test"]
                .iter()
                .all(|a| lines.iter().any(|l| l == a))
        );
        assert_eq!(
            CangjieManager
                .format_file(&src, "draft", &settings)
                .unwrap(),
            "DRAFT"
        );
        assert_eq!(fs::read_to_string(src).unwrap(), "@Interop[ArkTS]");
    }
}
