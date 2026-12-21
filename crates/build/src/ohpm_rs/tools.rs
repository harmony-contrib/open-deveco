//! Each operation has a read-only review step followed by explicit confirmation.
//! Stage archive inputs twice so the bytes submitted cannot change after review.
mod archive;
mod cli;

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Instant,
};

use crate::{BuildRunner, runner::push_stream_line};
use ohpm_core::config::Config;
use open_deveco_core::{
    BuildReport, CoreError, CoreResult,
    ohpm::{Plan, Tool, ToolRequest},
};
use sha2::{Digest, Sha256};

fn invalid(reason: &str) -> CoreError {
    CoreError::InvalidInput(reason.into())
}
fn io_error(e: io::Error) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}
fn ohpm_error(e: ohpm_core::OhpmError) -> CoreError {
    CoreError::ProcessFailed(format!("OHPM: {}", e.code))
}
fn canonical(path: &Path) -> CoreResult<PathBuf> {
    if !path.is_absolute() || path.symlink_metadata().map_err(io_error)?.is_symlink() {
        return Err(invalid(
            "Expected an absolute OHPM path without symbolic links",
        ));
    }
    fs::canonicalize(path).map_err(io_error)
}
fn path_string(path: &Path) -> CoreResult<&str> {
    path.to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or_else(|| invalid("Invalid OHPM path"))
}
fn checked_file(path: &Path, limit: u64) -> CoreResult<fs::File> {
    let meta = path.symlink_metadata().map_err(io_error)?;
    if !meta.is_file() || meta.len() > limit {
        return Err(invalid("Invalid or oversized OHPM input file"));
    }
    fs::File::open(path).map_err(io_error)
}

fn hash_file(hash: &mut Sha256, path: &Path) -> CoreResult<()> {
    hash.update(path_string(path)?.as_bytes());
    let mut digest = Sha256::new();
    io::copy(&mut checked_file(path, 512 << 20)?, &mut digest).map_err(io_error)?;
    hash.update(digest.finalize());
    Ok(())
}
fn changed() -> CoreError {
    invalid("OHPM inputs changed. Review the operation again.")
}
fn check(runner: &BuildRunner) -> CoreResult<()> {
    if runner.cancel_flag.load(Ordering::SeqCst) {
        Err(CoreError::ProcessFailed("OHPM cancelled".into()))
    } else {
        Ok(())
    }
}
fn cache_root(root: &Path, workspace: &Path) -> CoreResult<(PathBuf, Vec<String>)> {
    let parent = root.parent().ok_or_else(changed)?;
    let actual = canonical(root)?;
    if !actual.is_dir()
        || canonical(parent)?.join("cache") != actual
        || actual.starts_with(workspace)
        || workspace.starts_with(&actual)
    {
        return Err(invalid("Invalid OHPM cache directory"));
    }
    let mut entries = vec![];
    for name in ["content-v1", "harball", "extracted-v1"] {
        let path = actual.join(name);
        match path.symlink_metadata() {
            Ok(m) if m.is_dir() => entries.push(name.to_owned()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(invalid("Invalid OHPM cache entry")),
        }
    }
    if entries.is_empty() {
        return Err(invalid("No OHPM cache entries to clean"));
    }
    Ok((actual, entries))
}

pub(crate) fn prepare(request: &ToolRequest) -> CoreResult<Plan> {
    let temp = tempfile::tempdir().map_err(io_error)?;
    inspect(request, temp.path())
}
fn inspect(request: &ToolRequest, temp: &Path) -> CoreResult<Plan> {
    let workspace = canonical(&request.workspace)?;
    let module = canonical(&request.module)?;
    if !module.starts_with(&workspace) || !module.is_dir() {
        return Err(invalid("OHPM module outside workspace"));
    }
    let mut hash = Sha256::new();
    hash.update(path_string(&workspace)?.as_bytes());
    hash.update(path_string(&module)?.as_bytes());
    hash.update(format!("{:?}", request.tool));
    if request.tool != Tool::CacheClean {
        hash_file(&mut hash, &module.join("oh-package.json5"))?;
    }
    let (target, details) = match request.tool {
        Tool::Pack => archive::pack(&module, request.file.as_deref(), temp, &mut hash)?,
        Tool::Publish => archive::review(request, temp, &mut hash)?,
        Tool::CacheClean => cache_root(&ohpm_core::config::default::default_cache(), &workspace)?,
        Tool::Audit | Tool::Frozen => cli::review(request, &workspace, &module, temp, &mut hash)?,
    };
    hash.update(path_string(&target)?.as_bytes());
    for line in &details {
        hash.update(line.as_bytes());
        hash.update([0]);
    }
    Ok(Plan {
        request: request.clone(),
        target,
        details,
        fingerprint: hash.finalize().into(),
    })
}

pub(crate) fn run(runner: &BuildRunner, plan: &Plan) -> CoreResult<BuildReport> {
    let start = Instant::now();
    check(runner)?;
    let temp = tempfile::tempdir().map_err(io_error)?;
    let req = &plan.request;
    let line =
        |s: &str| push_stream_line(&runner.stream_output, format!("[OHPM] {:?}: {s}", req.tool));
    line("rechecking reviewed inputs");
    if inspect(req, temp.path())? != *plan {
        return Err(changed());
    }
    check(runner)?;
    let mut report = BuildReport {
        success: true,
        ..Default::default()
    };
    match req.tool {
        Tool::Pack => {
            line("writing HAR");
            let mut file =
                tempfile::NamedTempFile::new_in(plan.target.parent().ok_or_else(changed)?)
                    .map_err(io_error)?;
            io::copy(
                &mut fs::File::open(temp.path().join("package.har")).map_err(io_error)?,
                &mut file,
            )
            .map_err(io_error)?;
            check(runner)?;
            file.persist_noclobber(&plan.target)
                .map_err(|e| io_error(e.error))?;
            report.logs.push(plan.target.display().to_string());
        }
        Tool::Publish => {
            line("validating package and registry");
            report
                .logs
                .push(archive::publish(runner, req, temp.path())?);
        }
        Tool::CacheClean => {
            line("cleaning reviewed cache entries");
            // Do not load a project rc; a checkout may redirect cache to any path.
            let mut config = Config::new();
            config.set_cli("cache", path_string(&plan.target)?);
            if config.cache_dir() != plan.target {
                return Err(changed());
            }
            ohpm_core::cache::clean_all(&config).map_err(ohpm_error)?;
            report.logs = plan.details.clone();
        }
        Tool::Audit | Tool::Frozen => {
            line("checking configured ohpmrs capabilities");
            report = cli::execute(runner, plan, temp.path())?;
        }
    }
    line(if report.success {
        "completed"
    } else {
        "completed with findings"
    });
    report.elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(root: &Path, tool: Tool) -> ToolRequest {
        ToolRequest {
            tool,
            workspace: root.into(),
            module: root.into(),
            file: None,
            registry: None,
            tag: "latest".into(),
            cli: None,
            proxy: None,
        }
    }
    #[test]
    fn review_rejects_private_packages_and_links_before_any_network_activity() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let req = request(root, Tool::Pack);
        fs::write(
            root.join("oh-package.json5"),
            "{name:'demo',version:'1.0.0',publish:false}",
        )
        .unwrap();
        let plan = prepare(&req).unwrap();
        run(&BuildRunner::new(), &plan).unwrap();
        let mut publish = request(root, Tool::Publish);
        publish.file = Some(plan.target.clone());
        publish.registry = Some("https://example.test/".into());
        assert!(prepare(&publish).is_err());
        #[cfg(unix)]
        {
            fs::remove_file(plan.target).unwrap();
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), root.join("linked")).unwrap();
            assert!(prepare(&req).is_err());
        }
    }
    #[test]
    fn staged_archive_excludes_private_files_and_cannot_override_a_newer_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let req = request(root, Tool::Pack);
        fs::write(
            root.join("oh-package.json5"),
            r#"{name:"demo",version:"1.0.0"}"#,
        )
        .unwrap();
        for name in [
            ".ohpmrc",
            ".env.local",
            "local.properties",
            "key.pem",
            "Index.ets",
        ] {
            fs::write(root.join(name), "fixture").unwrap();
        }
        let plan = prepare(&req).unwrap();
        assert!(plan.details.iter().any(|s| s.contains("Index.ets")));
        assert!(!plan.details.iter().any(|s| s.contains(".ohpmrc")
            || s.contains(".env")
            || s.contains("key.pem")
            || s.contains("properties")));
        let runner = BuildRunner::new();
        fs::write(root.join("Index.ets"), "edited").unwrap();
        assert!(run(&runner, &plan).is_err());
        assert!(!plan.target.exists());
        let plan = prepare(&req).unwrap();
        run(&runner, &plan).unwrap();
        assert!(plan.target.is_file());
        assert!(prepare(&req).is_err());
        let mut publish = request(root, Tool::Publish);
        publish.file = Some(plan.target.clone());
        publish.registry = Some("https://registry.example.test/private/".into());
        let approved = prepare(&publish).unwrap();
        publish.registry = Some("https://bad:secret@registry.example.test".into());
        assert!(prepare(&publish).is_err());
        fs::write(&plan.target, b"replaced").unwrap();
        // Replaced archives must fail during the second review before any credentials are read.
        assert!(prepare(&approved.request).is_err());
    }
    #[test]
    #[cfg(unix)]
    fn configured_mock_requires_capabilities_and_refuses_drift_before_execution() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app with spaces");
        fs::create_dir(&root).unwrap();
        let lock = root.join("oh-package-lock.json5");
        let manifest = root.join("oh-package.json5");
        let cli = tmp.path().join("ohpmrs");
        let feed = tmp.path().join("feed.json");
        fs::write(&lock, "{}").unwrap();
        fs::write(manifest, "{name:'demo',version:'1.0.0'}").unwrap();
        fs::write(
            &feed,
            r#"{"version":1,"advisories":[{"id":"T","package":"demo","range":"<1.0.0"}]}"#,
        )
        .unwrap();
        fs::write(
            &cli,
            r#"#!/bin/sh
if [ "$2" = "--help" ]; then
  echo "--frozen-lockfile --advisories"
  exit 0
fi
[ "$2" = "--prefix" ] && [ "$3" = "$PWD" ] || exit 20
if [ "$1" = "audit" ]; then
  [ "$4" = "--advisories" ] && [ -f "$5" ] || exit 22
  echo '{"status":"no_match","findings":[]}'
elif [ "$1" = "install" ]; then
  [ "$4" = "--frozen-lockfile" ] || exit 23
  echo "$4" > called
else
  exit 24
fi
"#,
        )
        .unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
        let runner = BuildRunner::new();
        let mut req = request(&root, Tool::Audit);
        assert!(prepare(&req).is_err());
        req.cli = Some(cli.clone());
        req.file = Some(feed);
        assert!(run(&runner, &prepare(&req).unwrap()).unwrap().success);
        req.tool = Tool::Frozen;
        req.file = None;
        let pending = prepare(&req).unwrap();
        fs::write(&lock, "{changed:true}").unwrap();
        assert!(run(&runner, &pending).is_err());
        assert!(!root.join("called").exists());
        let plan = prepare(&req).unwrap();
        assert!(run(&runner, &plan).unwrap().success);
        assert_eq!(
            fs::read_to_string(root.join("called")).unwrap().trim(),
            "--frozen-lockfile"
        );
        assert_eq!(fs::read_to_string(&lock).unwrap(), "{changed:true}");
        fs::write(&cli, "#!/bin/sh\necho --lockfile-only\n").unwrap();
        assert!(run(&runner, &prepare(&req).unwrap()).is_err());
        req.cli = Some(root.join("ohpmrs"));
        std::os::unix::fs::symlink(&cli, req.cli.as_ref().unwrap()).unwrap();
        assert!(prepare(&req).is_err());
        fs::remove_file(req.cli.as_ref().unwrap()).unwrap();
        fs::rename(cli, req.cli.as_ref().unwrap()).unwrap();
        assert!(prepare(&req).is_err());
    }

    #[test]
    fn cache_review_never_accepts_a_checkout_or_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let canonical_root = canonical(dir.path()).unwrap();
        let root = canonical_root.as_path();
        let cache = root.join("cache");
        fs::create_dir_all(cache.join("content-v1")).unwrap();
        assert!(cache_root(&cache, root).is_err());
        assert_eq!(
            cache_root(&cache, &root.join("app")).unwrap().1,
            ["content-v1"]
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root, cache.join("harball")).unwrap();
            assert!(cache_root(&cache, &root.join("app")).is_err());
        }
    }
}
