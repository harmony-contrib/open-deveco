//! Shared process and filesystem primitives for language adapters. No build
//! policy or language-specific command selection belongs here.
pub mod ohos;
mod runner;
use open_deveco_core::{CoreError, Diagnostic, DiagnosticSeverity};
pub use runner::{format, stream};
use std::path::{Path, PathBuf};

pub fn failure(e: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}

/// Bounded discovery, never following symlinks into a dependency or another project.
pub fn discover(root: &Path, outputs: bool, matches: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut dirs = std::collections::VecDeque::from([(root.to_owned(), 0)]);
    for _ in 0..8192 {
        let Some((dir, depth)) = dirs.pop_front() else {
            break;
        };
        let Ok(entries) = dir.read_dir() else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_file() && matches(&name) {
                files.push(entry.path());
            } else if kind.is_dir()
                && depth < 16
                && !matches!(
                    &*name,
                    ".git"
                        | ".idea"
                        | ".hvigor"
                        | "node_modules"
                        | "oh_modules"
                        | ".cargo"
                        | "incremental"
                        | ".fingerprint"
                )
                && (outputs || !matches!(&*name, "build" | "target" | ".cxx" | "dist"))
            {
                dirs.push_back((entry.path(), depth + 1));
            }
        }
    }
    files.sort_by(|a, b| {
        a.components()
            .count()
            .cmp(&b.components().count())
            .then(a.cmp(b))
    });
    files
}

/// Right-split paths so drive letters and colons in directory names survive.
pub fn diagnostic(
    root: &Path,
    location: &str,
    severity: DiagnosticSeverity,
    message: &str,
) -> Option<Diagnostic> {
    let mut parts = location.trim().trim_end_matches(':').rsplitn(3, ':');
    let column = parts.next()?.parse::<u32>().ok()?.max(1);
    let line = parts.next()?.parse::<u32>().ok()?.max(1);
    let file = parts.next()?.trim();
    if file.is_empty() {
        return None;
    }
    Some(Diagnostic {
        file: root.join(file),
        line,
        column,
        severity,
        code: None,
        message: message.trim().to_owned(),
        range: None,
    })
}

pub fn located_message(root: &Path, line: &str) -> Option<Diagnostic> {
    for (marker, severity) in [
        (": fatal error:", DiagnosticSeverity::Error),
        (": error:", DiagnosticSeverity::Error),
        (": warning:", DiagnosticSeverity::Warning),
        (": note:", DiagnosticSeverity::Information),
    ] {
        if let Some((location, message)) = line.split_once(marker)
            && let Some(d) = diagnostic(root, location, severity, message)
        {
            return Some(d);
        }
    }
    None
}

/// rustc and cjc both emit a severity header followed by a source arrow.
#[derive(Default)]
pub struct CompilerMessages(Option<(DiagnosticSeverity, String)>);
impl CompilerMessages {
    pub fn parse(&mut self, root: &Path, line: &str) -> Option<Diagnostic> {
        let line = line.trim();
        if let Some(at) = line
            .strip_prefix("-->")
            .or_else(|| line.strip_prefix("==>"))
        {
            let (severity, message) = self.0.take()?;
            return diagnostic(root, at, severity, &message);
        }
        if let Some(d) = located_message(root, line) {
            self.0 = None;
            return Some(d);
        }
        if let Some((label, message)) = line.split_once(':') {
            let severity = match label.split('[').next()? {
                "error" | "fatal error" => DiagnosticSeverity::Error,
                "warning" => DiagnosticSeverity::Warning,
                _ => return None,
            };
            self.0 = Some((severity, message.trim().to_owned()));
        }
        None
    }
}

fn native_at(base: &Path) -> Option<PathBuf> {
    [
        "",
        "native",
        "openharmony/native",
        "default/openharmony/native",
        "default/hms/native",
    ]
    .into_iter()
    .map(|suffix| base.join(suffix))
    .find(|dir| dir.join("llvm").is_dir() || dir.join("build/cmake/ohos.toolchain.cmake").is_file())
}

fn ndk_in_sdk(sdk: &Path) -> Option<PathBuf> {
    if let Some(dir) = native_at(sdk) {
        return Some(dir);
    }
    [
        sdk.to_owned(),
        sdk.join("openharmony"),
        sdk.join("default/openharmony"),
    ]
    .into_iter()
    .filter_map(|base| std::fs::read_dir(base).ok())
    .flatten()
    .flatten()
    .filter_map(|entry| {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let api = name
            .strip_prefix("api")
            .unwrap_or(&name)
            .parse::<u32>()
            .ok()?;
        Some((api, native_at(&entry.path())?))
    })
    .max()
    .map(|(_, path)| path)
}

/// An explicit NDK overrides SDK discovery. Prefer a bundled NDK over
/// versioned installations and select the newest usable API numerically.
pub fn ndk(settings: &open_deveco_core::ToolchainSettings) -> Option<PathBuf> {
    let configured = |raw: &str| {
        let value = raw.trim();
        (!value.is_empty())
            .then(|| ndk_in_sdk(Path::new(value)))
            .flatten()
    };
    settings
        .ndk_path
        .as_deref()
        .and_then(configured)
        .or_else(|| settings.sdk_path.as_deref().and_then(configured))
        .or_else(|| {
            let root = PathBuf::from(std::env::var_os("OHOS_NDK_HOME")?);
            ndk_in_sdk(&root).or_else(|| root.is_dir().then_some(root))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_ndk_wins_and_sdk_search_skips_incomplete_newer_versions() {
        let dir = tempfile::tempdir().unwrap();
        let mut settings = open_deveco_core::ToolchainSettings {
            sdk_path: Some(dir.path().display().to_string()),
            ..Default::default()
        };
        for path in [
            "API9/native/llvm",
            "API20/native/llvm",
            "API21/native",
            "custom/llvm",
        ] {
            std::fs::create_dir_all(dir.path().join(path)).unwrap();
        }
        assert_eq!(ndk(&settings), Some(dir.path().join("API20/native")));
        std::fs::create_dir_all(dir.path().join("openharmony/22/native/llvm")).unwrap();
        assert_eq!(
            ndk(&settings),
            Some(dir.path().join("openharmony/22/native"))
        );
        std::fs::create_dir_all(dir.path().join("default/openharmony/native/llvm")).unwrap();
        assert_eq!(
            ndk(&settings),
            Some(dir.path().join("default/openharmony/native"))
        );
        settings.ndk_path = Some(dir.path().join("custom").display().to_string());
        assert_eq!(ndk(&settings), Some(dir.path().join("custom")));
    }
}
