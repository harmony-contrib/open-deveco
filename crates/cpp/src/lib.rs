//! `open-deveco-cpp` 独立 C/C++ Native NDK 工具链与 CMake/clangd 适配模块。
//!
//! 负责探测 OpenHarmony / HarmonyOS NDK（`clang++`、`cmake`、`clangd`、`lldb-dap`），
//! 检索工程 `CMakeLists.txt` 与 Hvigor/CMake 生成的 `compile_commands.json`。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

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
        if let Some(sdk) = toolchain
            .sdk_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let root = Path::new(sdk);
            for c in [
                root.join("native"),
                root.join("default/openharmony/native"),
                root.join("default/hms/native"),
            ] {
                if c.is_dir() {
                    return Some(c);
                }
            }
        }
        env::var_os("OHOS_NDK_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
    }

    fn resolve_ndk_tool(ndk: Option<&Path>, subdirs: &[&str], names: &[&str]) -> Option<PathBuf> {
        if let Some(base) = ndk {
            for sub in subdirs {
                let dir = base.join(sub);
                for name in names {
                    let p = dir.join(name);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        if let Some(path_var) = env::var_os("PATH") {
            for dir in env::split_paths(&path_var) {
                for name in names {
                    let p = dir.join(name);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        None
    }

    /// 扫描工作区 `CMakeLists.txt` 与 `compile_commands.json`。
    pub fn discover_cpp_files(workspace_root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for rel in [
            "CMakeLists.txt",
            "entry/src/main/cpp/CMakeLists.txt",
            "compile_commands.json",
            "entry/.cxx/default/default/arm64-v8a/compile_commands.json",
        ] {
            let p = workspace_root.join(rel);
            if p.is_file() {
                found.push(p);
            }
        }
        if found.is_empty() {
            if let Ok(entries) = fs::read_dir(workspace_root) {
                for entry in entries.flatten() {
                    let cmake = entry.path().join("src/main/cpp/CMakeLists.txt");
                    if cmake.is_file() {
                        found.push(cmake);
                    }
                }
            }
        }
        found
    }
}

impl LanguageToolchainService for CppNdkManager {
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
        let cmake = Self::resolve_ndk_tool(
            ndk.as_deref(),
            &["build-tools/cmake/bin"],
            if cfg!(target_os = "windows") {
                &["cmake.exe", "cmake"]
            } else {
                &["cmake"]
            },
        );
        let clangd = Self::resolve_ndk_tool(
            ndk.as_deref(),
            &["llvm/bin"],
            if cfg!(target_os = "windows") {
                &["clangd.exe", "clangd"]
            } else {
                &["clangd"]
            },
        );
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
        workspace_root: &Path,
        toolchain: &ToolchainSettings,
    ) -> CoreResult<Vec<String>> {
        let report = self.detect_toolchain(Some(workspace_root), toolchain);
        let Some(cmake) = report.package_manager_path else {
            return Err(CoreError::ProcessFailed(
                "cmake executable not found in OpenHarmony NDK or PATH".to_owned(),
            ));
        };
        let mut args = vec![
            cmake.display().to_string(),
            "-S".to_owned(),
            workspace_root.display().to_string(),
            "-B".to_owned(),
            workspace_root.join("build/ohos-cpp").display().to_string(),
        ];
        if let Some(ndk) = report.sdk_or_root {
            let tc = ndk.join("build/cmake/ohos.toolchain.cmake");
            if tc.is_file() {
                args.push(format!("-DCMAKE_TOOLCHAIN_FILE={}", tc.display()));
            }
        }
        Ok(args)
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
}
