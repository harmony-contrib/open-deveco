//! `open-deveco-cpp` 独立 C/C++ Native NDK 工具链与 CMake/clangd 适配模块。
//!
//! 负责探测 OpenHarmony / HarmonyOS NDK（`clang++`、`cmake`、`clangd`、`lldb-dap`），
//! 检索工程 `CMakeLists.txt` 与 Hvigor/CMake 生成的 `compile_commands.json`。

mod bindings;
mod cmake;
#[cfg(test)]
use cmake::OUT;
mod assistant;
mod source_lists;
mod tidy;
use open_deveco_core::{LanguageBuildAction, LanguageBuildReport, LanguageBuildRequest};
use open_deveco_toolchain as tools;
use std::env;
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use open_deveco_core::{
    CoreError, CoreResult, LanguageId, LanguageToolchainReport, LanguageToolchainService,
    ToolchainSettings,
};

/// C/C++ NDK 与 CMake/clangd 工具链管理器。
#[derive(Debug, Default)]
pub struct CppNdkManager;

impl CppNdkManager {
    pub fn new() -> Self {
        Self
    }

    pub fn ndk_root(toolchain: &ToolchainSettings) -> Option<PathBuf> {
        tools::ndk(toolchain)
    }

    fn resolve_ndk_tool(ndk: Option<&Path>, subdirs: &[&str], names: &[&str]) -> Option<PathBuf> {
        if let Some(base) = ndk {
            for sub in subdirs {
                let dir = base.join(sub);
                for name in names {
                    let p = dir.join(name);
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

    /// 扫描工作区 `CMakeLists.txt` 与 `compile_commands.json`。
    pub fn discover_cpp_files(workspace_root: &Path) -> Vec<PathBuf> {
        let mut files = tools::discover(workspace_root, false, |name| name == "CMakeLists.txt");
        files.extend(tools::discover(workspace_root, true, |name| {
            name == "compile_commands.json"
        }));
        files
    }
}

impl LanguageToolchainService for CppNdkManager {
    fn cpp_assistant(&self) -> Option<&dyn open_deveco_core::cpp::CppAssistant> {
        Some(self)
    }
    fn name(&self) -> &'static str {
        "cpp-manager(cmake+clangd+lldb)"
    }

    fn language(&self) -> LanguageId {
        LanguageId::Cpp
    }

    fn detect_toolchain(
        &self,
        workspace_root: Option<&Path>,
        toolchain: &ToolchainSettings,
    ) -> LanguageToolchainReport {
        let ndk = Self::ndk_root(toolchain);
        let clang = Self::resolve_ndk_tool(
            ndk.as_deref(),
            &["llvm/bin"],
            if cfg!(target_os = "windows") {
                &["clang++.exe", "clang++"]
            } else {
                &["clang++"]
            },
        );
        let cmake = toolchain
            .cmake
            .as_ref()
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file())
            .or_else(|| {
                toolchain
                    .cmake
                    .is_none()
                    .then(|| {
                        Self::resolve_ndk_tool(
                            ndk.as_deref(),
                            &["build-tools/cmake/bin"],
                            if cfg!(target_os = "windows") {
                                &["cmake.exe", "cmake"]
                            } else {
                                &["cmake"]
                            },
                        )
                    })
                    .flatten()
            });
        let clangd = toolchain
            .clangd
            .as_ref()
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file())
            .or_else(|| {
                toolchain
                    .clangd
                    .is_none()
                    .then(|| {
                        Self::resolve_ndk_tool(
                            ndk.as_deref(),
                            &["llvm/bin"],
                            if cfg!(target_os = "windows") {
                                &["clangd.exe", "clangd"]
                            } else {
                                &["clangd"]
                            },
                        )
                    })
                    .flatten()
            });
        let project_files = workspace_root
            .map(Self::discover_cpp_files)
            .unwrap_or_default();
        let available = clang.is_some() || cmake.is_some();
        log::info!(
            "Detected C/C++ NDK toolchain (available={}, manifests={})",
            available,
            project_files.len()
        );

        LanguageToolchainReport {
            language: LanguageId::Cpp,
            backend_name: self.name().to_owned(),
            available,
            sdk_or_root: ndk,
            compiler_path: clang,
            package_manager_path: cmake,
            lsp_server_path: clangd,
            project_files,
            notes:
                "Supports OpenHarmony NDK clang++/cmake, compile_commands.json, clangd & lldb-dap"
                    .to_owned(),
        }
    }

    fn build_command_preview(
        &self,
        root: &Path,
        settings: &ToolchainSettings,
    ) -> CoreResult<Vec<String>> {
        let cmd = cmake::preview(root, settings)?;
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
        if action == LanguageBuildAction::GenerateBindings {
            return self.generate_bindings(job);
        }
        cmake::run(action, job)
    }

    fn detect_bindings(&self, root: &Path) -> CoreResult<Vec<PathBuf>> {
        Ok(tools::discover(root, false, |name| {
            matches!(name, "index.d.ts" | "napi_init.cpp")
        }))
    }

    fn binding_edit(
        &self,
        file: &Path,
        text: &str,
        cursor: open_deveco_core::TextPosition,
        buffers: &std::collections::BTreeMap<PathBuf, String>,
    ) -> CoreResult<Option<open_deveco_core::BindingEdit>> {
        bindings::suggest(file, text, cursor, buffers)
    }
    fn generate_bindings(
        &self,
        job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        bindings::generate(job)
    }

    fn format_file(
        &self,
        path: &Path,
        content: &str,
        settings: &ToolchainSettings,
    ) -> CoreResult<String> {
        Self::format_cpp(path, content, settings, None)
    }
    fn format_file_with_style(
        &self,
        path: &Path,
        content: &str,
        settings: &ToolchainSettings,
        style: open_deveco_core::model::LanguageStyle,
    ) -> CoreResult<String> {
        Self::format_cpp(path, content, settings, Some(style))
    }
    fn clang_tidy_config(
        &self,
        root: &Path,
        file: &Path,
    ) -> CoreResult<Option<open_deveco_core::cpp::ClangTidyConfig>> {
        tidy::config(root, file)
    }
    fn clang_tidy(
        &self,
        root: &Path,
        file: &Path,
        settings: &ToolchainSettings,
    ) -> CoreResult<Vec<open_deveco_core::Diagnostic>> {
        tidy::run(root, file, settings)
    }
}

impl CppNdkManager {
    fn format_cpp(
        path: &Path,
        content: &str,
        settings: &ToolchainSettings,
        style: Option<open_deveco_core::model::LanguageStyle>,
    ) -> CoreResult<String> {
        let bin = Self::resolve_ndk_tool(
            Self::ndk_root(settings).as_deref(),
            &["llvm/bin"],
            &["clang-format", "clang-format.exe"],
        )
        .ok_or(CoreError::MissingFormatter("clang-format"))?;
        let mut cmd = Command::new(bin);
        cmd.arg(format!("--assume-filename={}", path.display()));
        if let Some(style) = style {
            let indent = style.indent_width.clamp(1, 16);
            let tab = style.tab_width.clamp(1, 16);
            let tabs = if style.spaces {
                "Never"
            } else {
                "ForIndentation"
            };
            let braces = if style.brace_next_line {
                "Allman"
            } else {
                "Attach"
            };
            cmd.arg(format!("--style={{BasedOnStyle: LLVM, IndentWidth: {indent}, TabWidth: {tab}, UseTab: {tabs}, BreakBeforeBraces: {braces}, ColumnLimit: {}}}",style.line_width));
        }
        tools::format(&mut cmd, content)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn discovers_cpp_cmake_and_reports_language() {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_cpp_{uniq}"));
        let cpp_dir = dir.join("entry/src/main/cpp");
        fs::create_dir_all(&cpp_dir).unwrap();
        fs::write(
            cpp_dir.join("CMakeLists.txt"),
            "cmake_minimum_required(VERSION 3.16)\n",
        )
        .unwrap();

        let mgr = CppNdkManager::new();
        assert_eq!(mgr.language(), LanguageId::Cpp);
        let report = mgr.detect_toolchain(Some(&dir), &ToolchainSettings::default());
        assert_eq!(report.project_files, vec![cpp_dir.join("CMakeLists.txt")]);

        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn discovers_hvigor_databases_and_parses_clang_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp
            .path()
            .join("other/.cxx/product/debug/arm64-v8a/compile_commands.json");
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        fs::write(&db, "[]").unwrap();
        assert_eq!(CppNdkManager::discover_cpp_files(tmp.path()), [db]);
        let d = tools::located_message(
            tmp.path(),
            "dir/file name.cpp:8:12: fatal error: missing: header",
        )
        .unwrap();
        assert_eq!(d.file, tmp.path().join("dir/file name.cpp"));
        assert_eq!(
            (d.line, d.column, d.message.as_str()),
            (8, 12, "missing: header")
        );
        let sdk = tmp.path().join("native");
        let bin = sdk.join("build-tools/cmake/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(sdk.join("build/cmake")).unwrap();
        fs::write(sdk.join("build/cmake/ohos.toolchain.cmake"), "").unwrap();
        fs::write(bin.join("cmake"), "").unwrap();
        let settings = ToolchainSettings {
            sdk_path: Some(tmp.path().display().to_string()),
            ..Default::default()
        };
        let args = CppNdkManager
            .build_command_preview(tmp.path(), &settings)
            .unwrap();
        assert_eq!(args[1], "-S");
        assert_eq!(args[4], tmp.path().join(OUT).display().to_string());
        assert!(args.contains(&"-DCMAKE_EXPORT_COMPILE_COMMANDS=ON".to_owned()));
        assert!(
            args.iter()
                .any(|s| s.starts_with("-DCMAKE_TOOLCHAIN_FILE="))
        );
    }

    #[test]
    #[ignore = "requires OHOS_SDK_ROOT with CMake, clang-format and the native toolchain"]
    fn native_cpp_smoke() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("cpp demo");
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        fs::write(root.join("CMakeLists.txt"),"cmake_minimum_required(VERSION 3.16)\nproject(demo)\nadd_library(demo SHARED demo.cpp)\n").unwrap();
        let file = root.join("demo.cpp");
        fs::write(&file, "int demo(){return 1;}").unwrap();
        let settings = ToolchainSettings {
            sdk_path: Some(env::var("OHOS_SDK_ROOT").unwrap()),
            ..Default::default()
        };
        let mut job = LanguageBuildRequest {
            root: &root,
            toolchain: &settings,
            cancel: &Default::default(),
            output: &mut |line| eprintln!("{line}"),
        };
        let report = CppNdkManager.run_build(&mut job).unwrap();
        assert!(report.success);
        assert!(
            report
                .artifacts
                .iter()
                .any(|p| p.ends_with("compile_commands.json"))
        );
        assert!(report.artifacts.iter().any(|p| p.ends_with("libdemo.so")));
        assert!(
            CppNdkManager
                .format_file(&file, "int x=1;", &settings)
                .unwrap()
                .contains("x = 1")
        );
        fs::write(&file, "int demo(){return missing;}").unwrap();
        let failed = CppNdkManager.run_build(&mut job).unwrap();
        assert!(!failed.success);
        assert_eq!(failed.diagnostics[0].file, file);
        assert_eq!(failed.diagnostics[0].line, 1);
        assert!(CppNdkManager.run_clean(&mut job).unwrap().success);
    }
}
