//! Shared process and filesystem primitives for language adapters. No build
//! policy or language-specific command selection belongs here.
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

/// SDK preferences may point to the SDK container, an API version or the NDK.
pub fn ndk(settings: &open_deveco_core::ToolchainSettings) -> Option<PathBuf> {
    settings
        .sdk_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|sdk| {
            [
                "",
                "native",
                "openharmony/native",
                "default/openharmony/native",
                "default/hms/native",
            ]
            .iter()
            .map(|p| Path::new(sdk).join(p))
            .find(|p| {
                p.join("llvm").is_dir() || p.join("build/cmake/ohos.toolchain.cmake").is_file()
            })
        })
        .or_else(|| {
            std::env::var_os("OHOS_NDK_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
                .map(|p| {
                    if p.join("native").is_dir() {
                        p.join("native")
                    } else {
                        p
                    }
                })
        })
}
