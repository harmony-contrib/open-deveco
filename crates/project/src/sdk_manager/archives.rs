//! One verified archive can supply several components. Assemble all requested
//! trees privately before replacing any installed directory.
mod download;
mod extract;
mod publish;
#[cfg(test)]
mod tests;

use super::{
    CoreError, CoreResult, DOWNLOAD_CHUNK, MAX_ARCHIVE_ENTRIES, MAX_EXTRACTED_BYTES,
    SdkComponentKind as Kind, SdkDownloadProgress, SdkDownloadStage, SdkInstalledVersion,
    SdkPackageInfo, cancelled_err, scan_installed_versions, sdk_install_target,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub(super) use download::build_agent;
#[cfg(test)]
pub(super) use download::safe_cache_filename;

type Cancel<'a> = dyn Fn() -> bool + Send + Sync + 'a;
type Report<'a> = dyn Fn(SdkDownloadStage, u64, u64) + 'a;

fn check(cancel: &Cancel<'_>) -> CoreResult<()> {
    if cancel() {
        Err(cancelled_err())
    } else {
        Ok(())
    }
}
fn invalid(msg: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(msg.into())
}
fn io_error(e: std::io::Error) -> CoreError {
    CoreError::Internal(format!("SDK archive I/O error: {e}"))
}
fn stage(root: &Path) -> CoreResult<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix(".sdk-install-")
        .tempdir_in(root)
        .map_err(io_error)
}

#[cfg(test)]
pub(super) fn safe_extract_archive(archive: &Path, target_dir: &Path) -> CoreResult<()> {
    let target = std::path::absolute(target_dir).map_err(io_error)?;
    let parent = target
        .parent()
        .ok_or_else(|| invalid("An SDK destination is required"))?;
    fs::create_dir_all(parent).map_err(io_error)?;
    let scratch = stage(parent)?;
    let mut roots = extract::prepare(archive, scratch.path(), &[Kind::Bundle], &|| false)?;
    publish::commit(scratch, vec![(roots.remove(0), target)], &|| false)
}

fn target(root: &Path, pkg: &SdkPackageInfo) -> CoreResult<PathBuf> {
    let path = sdk_install_target(root, &pkg.api_version, &pkg.component);
    let relative = path
        .strip_prefix(root)
        .map_err(|_| invalid("Invalid SDK install target"))?;
    let depth = if pkg.component == Kind::Bundle { 1 } else { 2 };
    if relative.components().count() != depth
        || relative.components().any(|part| {
            !matches!(part, std::path::Component::Normal(_))
                || part
                    .as_os_str()
                    .to_str()
                    .is_none_or(|s| s.starts_with('.') || s.contains([':', '\\']))
        })
    {
        return Err(invalid("Invalid SDK version or component path"));
    }
    Ok(path)
}

fn report(
    pkg: &SdkPackageInfo,
    stage: SdkDownloadStage,
    downloaded: u64,
    total: u64,
) -> SdkDownloadProgress {
    SdkDownloadProgress {
        package_name: pkg.name.clone(),
        downloaded_bytes: downloaded,
        total_bytes: total,
        stage,
        message: None,
    }
}

pub fn install_packages(
    sdk_root: &Path,
    packages: &[SdkPackageInfo],
    _mirror_url: Option<&str>,
    proxy_url: Option<&str>,
    progress: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
    cancelled: &(dyn Fn() -> bool + Send + Sync),
) -> CoreResult<Vec<SdkInstalledVersion>> {
    check(cancelled)?;
    if packages.is_empty() {
        return scan_installed_versions(sdk_root);
    }
    let mut groups: BTreeMap<&str, Vec<&SdkPackageInfo>> = BTreeMap::new();
    let mut targets: Vec<PathBuf> = Vec::new();
    let mut online = false;
    for pkg in packages {
        let destination = target(sdk_root, pkg)?;
        if targets
            .iter()
            .any(|p| p.starts_with(&destination) || destination.starts_with(p))
        {
            return Err(invalid("SDK packages have overlapping destinations"));
        }
        targets.push(destination);
        online |= !pkg.url.starts_with("file:");
        let jobs = groups.entry(&pkg.url).or_default();
        if let Some(first) = jobs.first()
            && (pkg.sha256 != first.sha256
                || pkg.size_bytes != first.size_bytes
                || pkg.api_version != first.api_version)
        {
            return Err(invalid(
                "Conflicting SDK package metadata for a shared archive",
            ));
        }
        jobs.push(pkg);
        progress(report(pkg, SdkDownloadStage::Queued, 0, pkg.size_bytes));
    }
    let agent = online.then(|| build_agent(proxy_url)).transpose()?;
    fs::create_dir_all(sdk_root).map_err(io_error)?;
    let cache = sdk_root.join(".sdk-downloads");
    publish::directory(&cache)?;
    // Several project windows can point at the same SDK. Never concurrently
    // modify a partial file or publish a competing upgrade to this root.
    let lock_path = cache.join("install.lock");
    download::regular_size(&lock_path)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(io_error)?;
    lock.try_lock()
        .map_err(|e| CoreError::ProcessFailed(format!("SDK installation lock: {e}")))?;
    let scratch = stage(sdk_root)?;
    let mut pending = Vec::new();
    let mut ready = Vec::new();
    for (index, jobs) in groups.into_values().enumerate() {
        check(cancelled)?;
        let emit = |stage, done, total| {
            for pkg in &jobs {
                progress(report(pkg, stage, done, total));
            }
        };
        let local = jobs[0].url.starts_with("file:");
        let transient = jobs[0].sha256.trim().is_empty() && !local;
        let (archive, size) = download::source(agent.as_ref(), jobs[0], &cache, &emit, cancelled)?;
        if local {
            let path = archive.canonicalize().map_err(io_error)?;
            for target in &targets {
                if target.try_exists().map_err(io_error)?
                    && path.starts_with(target.canonicalize().map_err(io_error)?)
                {
                    return Err(invalid(
                        "Move the SDK archive outside the installation target",
                    ));
                }
            }
        }
        check(cancelled)?;
        emit(SdkDownloadStage::Extracting, size, size);
        let wanted = jobs.iter().map(|p| p.component).collect::<Vec<_>>();
        let payloads = extract::prepare(
            &archive,
            &scratch.path().join(index.to_string()),
            &wanted,
            cancelled,
        )?;
        for (pkg, source) in jobs.into_iter().zip(payloads) {
            pending.push((source, target(sdk_root, pkg)?));
            ready.push((pkg, size));
        }
        if transient {
            fs::remove_file(&archive).map_err(io_error)?;
        }
    }
    publish::commit(scratch, pending, cancelled)?;
    for (pkg, size) in ready {
        progress(report(pkg, SdkDownloadStage::Completed, size, size));
    }
    scan_installed_versions(sdk_root)
}
