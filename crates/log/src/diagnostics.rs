//! Local diagnostics. Export structured, bounded entries with redacted messages.
use open_deveco_core::{CoreError, CoreResult, DiagnosticBundle};
use regex::Regex;
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::LazyLock,
};
use zip::{ZipWriter, write::SimpleFileOptions};

static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)authorization|bearer\s+|password|passwd|(?:ks|store|key)[-_.]?pass\b|",
        r"(?:^|[ _.-])pass\s*[:=]|token|(?:private|api|client|access).?key|secret|cookie|",
        r"https?://\S+[@?#]|gh[pousr]_|github_pat_|sk-[A-Za-z0-9]|[A-Za-z0-9_-]{40,}",
    ))
    .expect("secret filter")
});
static HOME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:[a-z]:)?[/\\](?:home|users)[/\\][^/\\\r\n]+").expect("home filter")
});
static LOG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\[([0-9T:Z.+\- ]{10,36})\] \[(INFO|WARN|ERROR)\] \[([a-zA-Z0-9_.:-]{1,96})\] (.*)$",
    )
    .expect("log format")
});

/// Redact one bounded local display line, including credentials in query strings.
pub fn redact(line: &str) -> String {
    let mut text = line.lines().next().unwrap_or_default().to_string();
    if SECRET.is_match(&text) {
        return "[redacted]".into();
    }
    if let Some(home) = open_deveco_core::path::expand_user_input_path("~")
        .to_str()
        .map(str::to_owned)
        .filter(|p| p.len() > 1)
    {
        text = text
            .replace(&home, "~")
            .replace(&home.replace('\\', "/"), "~");
    }
    HOME.replace_all(&text, "~").chars().take(1024).collect()
}

fn io_error(e: impl ToString) -> CoreError {
    CoreError::Internal(e.to_string())
}

fn files(dir: &Path) -> CoreResult<Vec<PathBuf>> {
    static LOG_NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^open-deveco-(\d{4}-\d{2}-\d{2})(?:\.([1-9]\d{0,3}))?\.log$")
            .expect("log name")
    });
    let mut logs = Vec::new();
    for f in fs::read_dir(dir).map_err(io_error)? {
        let f = f.map_err(io_error)?;
        let name = f.file_name();
        let Some(fields) = name.to_str().and_then(|s| LOG_NAME.captures(s)) else {
            continue;
        };
        if f.file_type().map_err(io_error)?.is_file() {
            // Within a day the active file is newest, followed by .1, .2, ...
            let index = fields
                .get(2)
                .map(|m| m.as_str().parse::<u32>())
                .transpose()
                .map_err(io_error)?
                .unwrap_or_default();
            logs.push((std::cmp::Reverse(fields[1].to_string()), index, f.path()));
        }
    }
    logs.sort_unstable();
    Ok(logs.into_iter().take(7).map(|(_, _, path)| path).collect())
}

fn tail(path: &Path) -> CoreResult<String> {
    const LIMIT: u64 = 1024 * 1024;
    let mut file = fs::File::open(path).map_err(io_error)?;
    let offset = file
        .metadata()
        .map_err(io_error)?
        .len()
        .saturating_sub(LIMIT);
    file.seek(SeekFrom::Start(offset)).map_err(io_error)?;
    let mut bytes = Vec::new();
    file.take(LIMIT).read_to_end(&mut bytes).map_err(io_error)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn recent_errors(dir: &Path, limit: usize) -> CoreResult<Vec<String>> {
    let mut errors = Vec::new();
    for path in files(dir)? {
        if errors.len() >= limit {
            break;
        }
        for line in tail(&path)?.lines().rev() {
            if let Some(c) = LOG.captures(line)
                && &c[2] == "ERROR"
            {
                errors.push(format!("{}  {}  {}", &c[1], redact(&c[3]), redact(&c[4])));
                if errors.len() >= limit {
                    break;
                }
            }
        }
    }
    Ok(errors)
}

pub fn diagnostic_bundle(dir: &Path, enabled: &[(String, String)]) -> CoreResult<DiagnosticBundle> {
    let mut output = tempfile::Builder::new()
        .prefix("open-deveco-diagnostics-")
        .suffix(".zip")
        .tempfile_in(dir)
        .map_err(io_error)?;
    let mut zip = ZipWriter::new(output.as_file_mut());
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("system.txt", opt).map_err(io_error)?;
    writeln!(
        zip,
        "Open-DevEco {}\n{} {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
    .map_err(io_error)?;
    zip.start_file("plugins.txt", opt).map_err(io_error)?;
    for (id, version) in enabled {
        if [id, version].iter().all(|s| {
            s.len() <= 160
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._+".contains(&b))
        }) {
            writeln!(zip, "{} {}", redact(id), redact(version)).map_err(io_error)?;
        }
    }
    let mut count = 2;
    for path in files(dir)? {
        zip.start_file(
            format!("logs/{}", path.file_name().unwrap().to_string_lossy()),
            opt,
        )
        .map_err(io_error)?;
        count += 1;
        for line in tail(&path)?.lines() {
            let Some(c) = LOG.captures(line) else {
                continue;
            };
            // Only known host module paths are useful here. A plugin may choose its own target.
            let module = if c[3].starts_with("open_deveco_") {
                redact(&c[3])
            } else {
                "app".into()
            };
            writeln!(
                zip,
                "[{}] [{}] [{}] {}",
                &c[1],
                &c[2],
                module,
                redact(&c[4])
            )
            .map_err(io_error)?;
        }
    }
    zip.finish()
        .map_err(io_error)?
        .sync_all()
        .map_err(io_error)?;
    let bytes = output.as_file().metadata().map_err(io_error)?.len();
    let (_, path) = output.keep().map_err(io_error)?;
    Ok(DiagnosticBundle {
        path,
        files: count,
        bytes,
    })
}

/// Store a report without raw panic payloads or absolute stack paths.
pub fn record_panic(
    dir: &Path,
    location: Option<(&str, u32)>,
    message: &str,
) -> CoreResult<PathBuf> {
    let mut report = tempfile::NamedTempFile::new_in(dir).map_err(io_error)?;
    writeln!(
        report,
        "Open-DevEco {} · {} {}\n{}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        crate::time::UtcTimestamp::now().iso_string()
    )
    .map_err(io_error)?;
    if let Some((file, line)) = location {
        writeln!(
            report,
            "{}:{line}",
            redact(file.rsplit(['/', '\\']).next().unwrap_or_default())
        )
        .map_err(io_error)?;
    }
    writeln!(report, "{}", redact(message)).map_err(io_error)?;
    for line in std::backtrace::Backtrace::force_capture()
        .to_string()
        .lines()
        .take(96)
    {
        if !line.contains(['/', '\\']) {
            writeln!(report, "{}", redact(line)).map_err(io_error)?;
        }
    }
    let path = dir.join("last-panic.txt");
    report.persist(&path).map_err(io_error)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_excludes_program_text_credentials_and_unrelated_files() {
        let dir = tempfile::tempdir().unwrap();
        let stamp = "[2026-02-01T12:00:01.000Z]";
        fs::write(dir.path().join("open-deveco-2026-02-01.log"),format!("{stamp} [ERROR] [open_deveco_log] failed /Users/alice/app\n{stamp} [INFO] [compiler] const SECRET_NUMBER = 3\n{stamp} [ERROR] [api] token=hidden\n{stamp} [WARN] [build] ARKUIX_STORE_PASS=hidden\nmore source")).unwrap();
        fs::write(dir.path().join("page.ets"), "module source").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            dir.path().join("page.ets"),
            dir.path().join("open-deveco-2026-03-01.log"),
        )
        .unwrap();
        let errors = recent_errors(dir.path(), 2).unwrap();
        assert!(errors[0].contains("[redacted]"));
        assert!(errors[1].contains("~/app"));
        let bundle = diagnostic_bundle(dir.path(), &[("sample".into(), "1.0".into())]).unwrap();
        let mut zip = zip::ZipArchive::new(fs::File::open(bundle.path).unwrap()).unwrap();
        assert_eq!(zip.len(), 3);
        let mut text = String::new();
        for n in 0..zip.len() {
            zip.by_index(n).unwrap().read_to_string(&mut text).unwrap();
        }
        assert!(
            text.contains("sample 1.0") && text.contains("[ERROR] [open_deveco_log] failed ~/app")
        );
        assert!(text.contains("[ERROR] [app] [redacted]"));
        assert!(text.contains("[WARN] [app] [redacted]"));
        for bad in ["alice", "source", "hidden", "SECRET_NUMBER"] {
            assert!(!text.contains(bad));
        }
    }

    #[test]
    fn recent_errors_read_rotations_in_order_and_obey_limit() {
        let dir = tempfile::tempdir().unwrap();
        for (suffix, body) in [("", "current"), (".2", "older"), (".1", "previous")] {
            fs::write(
                dir.path()
                    .join(format!("open-deveco-2026-03-11{suffix}.log")),
                format!("[2026-03-11T00:00:00Z] [ERROR] [test] {body}\n"),
            )
            .unwrap();
        }
        let errors = recent_errors(dir.path(), 2).unwrap();
        assert_eq!(errors.len(), 2);
        assert!(errors[0].ends_with("current") && errors[1].ends_with("previous"));
        assert!(recent_errors(dir.path(), 0).unwrap().is_empty());
    }

    #[test]
    fn strips_credentials_and_home_from_crash_reports() {
        assert_eq!(redact(r"C:\Users\Alice\work"), r"~\work");
        assert_eq!(redact("Authorization: Bearer xyz"), "[redacted]");
        for message in [
            "ARKUIX_STORE_PASS=hidden",
            "ARKUIX_KEY_PASS=hidden",
            "--ks-pass pass:hidden",
            "-storepass hidden",
            "-keypass:env VAR",
            "--key-pass hidden",
            "api-key=hidden",
        ] {
            assert_eq!(redact(message), "[redacted]");
        }
        assert_eq!(redact("Build passed"), "Build passed");
        let dir = tempfile::tempdir().unwrap();
        let path = record_panic(
            dir.path(),
            Some(("/home/alice/main.rs", 13)),
            "api_key=secret-data",
        )
        .unwrap();
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains("main.rs:13"));
        assert!(!text.contains("alice") && !text.contains("secret-data"));
    }
}
