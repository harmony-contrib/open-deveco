//! Host-side libtest execution and panic locations. Cargo's final status,
//! rather than text printed by the program, determines the test outcome.
use super::{Diagnostic, DiagnosticSeverity, LanguageBuildReport, tools};
use std::{path::Path, process::Command};

pub(super) fn test_command(command: &mut Command) {
    // Override the OHOS target often set in the workspace's .cargo/config.toml.
    // Cargo resolves this alias for the user's toolchain, not the IDE's arch.
    command.args([
        "test",
        "--manifest-path",
        "Cargo.toml",
        "--target",
        "host-tuple",
        "--no-fail-fast",
        "--color",
        "never",
    ]);
}

#[derive(Default)]
pub(super) struct Failures {
    rows: Vec<Diagnostic>,
    awaiting_message: bool,
}

impl Failures {
    pub(super) fn observe(&mut self, root: &Path, line: &str) {
        let line = line.trim();
        if let Some((row, inline)) = panic_location(root, line) {
            self.rows.push(row);
            self.awaiting_message = !inline;
        } else if std::mem::take(&mut self.awaiting_message)
            && !line.is_empty()
            && !line.starts_with("note:")
            && !line.starts_with("stack backtrace:")
            && !line.starts_with("---- ")
            && let Some(last) = self.rows.last_mut()
        {
            last.message.push_str(": ");
            last.message.extend(line.chars().take(512));
        }
    }

    pub(super) fn finish(self, root: &Path, report: &mut LanguageBuildReport) {
        // A successful #[should_panic] test can print the panic hook too.
        if !report.success {
            report.diagnostics.extend(self.rows);
        }
        // Both rustc arrows and libtest panics may refer to files relative
        // to a parent workspace rather than the selected member.
        for row in &mut report.diagnostics {
            if !row.file.is_file()
                && let Ok(relative) = row.file.strip_prefix(root)
                && let Some(path) = root
                    .ancestors()
                    .skip(1)
                    .filter(|dir| dir.join("Cargo.toml").is_file())
                    .map(|dir| dir.join(relative))
                    .find(|path| path.is_file())
            {
                row.file = path;
            }
        }
    }
}

fn panic_location(root: &Path, line: &str) -> Option<(Diagnostic, bool)> {
    // Current rustc prints an optional thread id and puts the message
    // on the next line. Older versions placed it before the location.
    let (thread, rest) = line.strip_prefix("thread '")?.split_once(" panicked at ")?;
    let (name, _) = thread.rsplit_once('\'')?;
    let inline = rest.strip_prefix('\'').and_then(|s| s.rsplit_once("', "));
    let (message, location) = match inline {
        Some((reason, path)) => (format!("{name}: {reason}"), path),
        None => (format!("{name} panicked"), rest),
    };
    let mut row = tools::diagnostic(root, location, DiagnosticSeverity::Error, &message)?;
    row.code = Some("rust-test".into());
    Some((row, inline.is_some()))
}

#[cfg(test)]
mod tests;
