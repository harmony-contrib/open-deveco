//! Sanitized diagnostic archives: log files, application metadata and plugin
//! inventory only. Project sources and raw home paths never enter the ZIP.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use open_deveco_core::{
    BundlePlugin, CoreError, CoreResult, DiagnosticBundle, DiagnosticBundleRequest,
};
use serde::Serialize;

const MAX_FILE_BYTES: u64 = 5 << 20;
const MAX_TOTAL_BYTES: u64 = 20 << 20;

#[derive(Serialize)]
struct Manifest<'a> {
    app_version: &'a str,
    os: &'a str,
    plugins: &'a [BundlePlugin],
}

/// Redact home-directory prefixes and common credential patterns while keeping
/// the log line useful for support. Never returns raw secret values.
pub fn sanitize_line(line: &str, home: Option<&Path>) -> String {
    let mut out = line.replace('\r', "");
    if let Some(home) = home.and_then(Path::to_str).filter(|h| !h.is_empty()) {
        out = out.replace(home, "<HOME>");
        let alt = home.replace('\\', "/");
        if alt != home {
            out = out.replace(&alt, "<HOME>");
        }
    }
    redact_secrets(&out)
}

fn redact_secrets(line: &str) -> String {
    const KEYS: &[&str] = &[
        "token=",
        "token:",
        "access_token",
        "api_key",
        "apikey",
        "password",
        "passwd",
        "secret",
        "authorization:",
        "bearer ",
        "cookie:",
    ];
    let lower = line.to_ascii_lowercase();
    let Some(index) = KEYS.iter().filter_map(|key| lower.find(key)).min() else {
        return line.to_owned();
    };
    format!("{}[redacted]", &line[..index])
}

/// Extract the most recent lines logged at Error severity, newest last.
pub fn recent_error_lines(lines: &[String], limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    let mut errors: Vec<String> = lines
        .iter()
        .filter(|line| {
            line.contains("[ERROR]") || line.contains("[Error]") || line.contains("[error]")
        })
        .cloned()
        .collect();
    if errors.len() > limit {
        errors.drain(0..(errors.len() - limit));
    }
    errors
}

fn read_bounded(path: &Path, remaining: u64) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    if meta.len() > MAX_FILE_BYTES.min(remaining) {
        return Err(format!(
            "{} exceeds the archive size budget",
            path.display()
        ));
    }
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn safe_entry_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && !n.contains(['/', '\\']))
        .map(|n| {
            n.chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect()
        })
        .unwrap_or_else(|| "log.txt".to_owned())
}

/// Package sanitized log files and metadata into `request.archive`.
pub fn export_bundle(request: &DiagnosticBundleRequest) -> CoreResult<DiagnosticBundle> {
    let dir = request
        .archive
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| CoreError::InvalidInput("Missing archive directory".into()))?;
    fs::create_dir_all(dir)
        .map_err(|e| CoreError::Internal(format!("failed to create {}: {e}", dir.display())))?;
    let mut temp = tempfile::Builder::new()
        .prefix(".open-deveco-diag-")
        .suffix(".zip")
        .tempfile_in(dir)
        .map_err(|e| CoreError::Internal(format!("failed to create archive temp file: {e}")))?;

    let manifest = Manifest {
        app_version: &request.app_version,
        os: std::env::consts::OS,
        plugins: &request.plugins,
    };
    let mut entries = Vec::new();
    let mut total = 0u64;

    let write = |temp: &mut tempfile::NamedTempFile,
                 entries: &mut Vec<String>,
                 total: &mut u64|
     -> Result<(), Box<dyn std::error::Error>> {
        let mut zip = zip::ZipWriter::new(temp.as_file_mut());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("manifest.json", options)?;
        serde_json::to_writer_pretty(&mut zip, &manifest)?;
        entries.push("manifest.json".to_owned());
        let mut seen = std::collections::BTreeSet::new();
        for path in &request.log_files {
            if *total >= MAX_TOTAL_BYTES {
                break;
            }
            let content = match read_bounded(path, MAX_TOTAL_BYTES - *total) {
                Ok(content) => content,
                Err(err) => {
                    log::warn!("Skipping log file in diagnostic bundle: {err}");
                    continue;
                }
            };
            let mut name = safe_entry_name(path);
            if !seen.insert(name.clone()) {
                name = format!("{}-{}", seen.len(), name);
                seen.insert(name.clone());
            }
            let sanitized: String = content
                .lines()
                .map(|line| sanitize_line(line, request.home_dir.as_deref()))
                .collect::<Vec<_>>()
                .join("\n");
            *total += sanitized.len() as u64;
            zip.start_file(format!("logs/{name}"), options)?;
            zip.write_all(sanitized.as_bytes())?;
            entries.push(format!("logs/{name}"));
        }
        zip.finish()?;
        Ok(())
    };
    write(&mut temp, &mut entries, &mut total)
        .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
    let bytes = temp
        .as_file()
        .metadata()
        .map_err(|e| CoreError::Internal(e.to_string()))?
        .len();
    temp.persist(&request.archive)
        .map_err(|e| CoreError::Internal(format!("failed to save archive: {}", e.error)))?;
    Ok(DiagnosticBundle {
        archive: request.archive.clone(),
        entries,
        bytes,
    })
}

/// Remove a crash marker once the user acknowledged it.
pub fn read_crash_report(path: &Path) -> CoreResult<Option<open_deveco_core::CrashReport>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| CoreError::InvalidInput(format!("invalid crash report: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(CoreError::Internal(e.to_string())),
    }
}

pub fn write_crash_report(path: &Path, report: &open_deveco_core::CrashReport) -> CoreResult<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| CoreError::Internal(e.to_string()))?;
    }
    let data = serde_json::to_vec_pretty(report).map_err(|e| CoreError::Internal(e.to_string()))?;
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))
        .map_err(|e| CoreError::Internal(e.to_string()))?;
    temp.write_all(&data)
        .map_err(|e| CoreError::Internal(e.to_string()))?;
    temp.persist(path)
        .map_err(|e| CoreError::Internal(e.to_string()))?;
    Ok(())
}

pub fn crash_report_path(log_dir: &Path) -> PathBuf {
    log_dir.join("crash-report.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("open_deveco_bundle_{tag}_{uniq}"))
    }

    #[test]
    fn sanitizes_home_paths_and_tokens() {
        let home = Path::new("/Users/alice");
        let line =
            "[2026-01-01T00:00:00Z] [ERROR] [build] failed reading /Users/alice/project/a.ets";
        let safe = sanitize_line(line, Some(home));
        assert!(!safe.contains("alice"));
        assert!(safe.contains("<HOME>"));
        let line = "[2026-01-01T00:00:00Z] [INFO] [auth] token=abc123 rest";
        let safe = sanitize_line(line, None);
        assert!(!safe.contains("abc123"));
        assert!(safe.contains("[redacted]"));
    }

    #[test]
    fn extracts_recent_errors_only() {
        let lines: Vec<String> = vec![
            "[t] [INFO] [a] ok".into(),
            "[t] [ERROR] [a] one".into(),
            "[t] [WARN] [a] warn".into(),
            "[t] [ERROR] [b] two".into(),
        ];
        let errors = recent_error_lines(&lines, 1);
        assert_eq!(errors, vec!["[t] [ERROR] [b] two".to_owned()]);
    }

    #[test]
    fn exports_sanitized_zip_without_reading_outside_logs() {
        let dir = temp_dir("export");
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("open-deveco-2026-01-01.log");
        fs::write(
            &log,
            "[2026-01-01T00:00:00Z] [ERROR] [ui] failed /home/bob/src/main.rs token=secret\n",
        )
        .unwrap();
        let archive = dir.join("diag.zip");
        let request = DiagnosticBundleRequest {
            archive: archive.clone(),
            app_version: "0.1.0".into(),
            log_files: vec![log.clone()],
            plugins: vec![BundlePlugin {
                id: "demo".into(),
                name: "Demo".into(),
                version: "1.0.0".into(),
                enabled: true,
            }],
            home_dir: Some(PathBuf::from("/home/bob")),
        };
        let bundle = export_bundle(&request).unwrap();
        assert!(bundle.archive.is_file());
        assert!(bundle.entries.iter().any(|e| e == "manifest.json"));
        let mut zip = zip::ZipArchive::new(fs::File::open(&archive).unwrap()).unwrap();
        for index in 0..zip.len() {
            let mut file = zip.by_index(index).unwrap();
            if file.name().map(|n| n.ends_with(".log")).unwrap_or(false) {
                let mut text = String::new();
                std::io::Read::read_to_string(&mut file, &mut text).unwrap();
                assert!(!text.contains("bob") && !text.contains("secret"));
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
