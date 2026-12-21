//! Network sources use phase and socket timeouts, not a total transfer deadline.
use super::*;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};
use std::time::Duration;

pub(in crate::sdk_manager) fn build_agent(proxy_url: Option<&str>) -> CoreResult<ureq::Agent> {
    let mut cfg = ureq::Agent::config_builder()
        .timeout_resolve(Some(Duration::from_secs(15)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(15)))
        .timeout_per_write(Some(Duration::from_secs(15)))
        .http_status_as_error(false);
    if let Some(proxy) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        let p = ureq::Proxy::new(proxy)
            .map_err(|err| CoreError::InvalidInput(format!("invalid SDK HTTP proxy: {err}")))?;
        cfg = cfg.proxy(Some(p));
    }
    Ok(cfg.build().into())
}

// Display names and versions can collide across repositories and components.
// Resume only the same URL and expected bytes. Verified archives can be reused
// across mirrors because their content is checked again before extraction.
pub(in crate::sdk_manager) fn safe_cache_filename(pkg: &SdkPackageInfo) -> String {
    let id = Sha256::new()
        .chain_update(pkg.url.as_bytes())
        .chain_update([0])
        .chain_update(pkg.sha256.trim().to_ascii_lowercase())
        .finalize();
    format!("{id:x}.part")
}

fn local_path(url: &str) -> CoreResult<PathBuf> {
    if (url.starts_with("file:///") || url.starts_with("file://localhost/"))
        && !url.contains(['?', '#'])
        && let Some(path) = open_deveco_core::path::file_uri_to_path(url)
        && path.is_absolute()
        && !path.as_os_str().as_encoded_bytes().starts_with(b"//")
        && !path.as_os_str().as_encoded_bytes().starts_with(br"\\")
    {
        return Ok(path);
    }
    Err(invalid("SDK imports require a local file URI"))
}

fn content_range(value: &str, offset: u64) -> CoreResult<u64> {
    let parse = |n: &str| n.parse::<u64>().ok();
    if let Some((range, total)) = value.strip_prefix("bytes ").and_then(|v| v.split_once('/'))
        && let Some((from, end)) = range.split_once('-')
        && parse(from) == Some(offset)
        && let Some(total) = parse(total)
        && total > offset
        && parse(end) == Some(total - 1)
    {
        return Ok(total);
    }
    Err(invalid(
        "SDK download returned an inconsistent Content-Range",
    ))
}

pub(super) fn regular_size(path: &Path) -> CoreResult<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(m) => {
            if !m.is_file() {
                return Err(invalid(format!(
                    "Expected a regular SDK file: {}",
                    path.display()
                )));
            }
            #[cfg(unix)]
            if std::os::unix::fs::MetadataExt::nlink(&m) != 1 {
                return Err(invalid("SDK cache file has multiple hard links"));
            }
            Ok(Some(m.len()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(e)),
    }
}

fn fetch(
    agent: &ureq::Agent,
    pkg: &SdkPackageInfo,
    part: &Path,
    report: &Report<'_>,
    cancel: &Cancel<'_>,
) -> CoreResult<(u64, bool)> {
    let mut offset = regular_size(part)?.unwrap_or_default();
    if pkg.sha256.trim().is_empty()
        || offset > MAX_EXTRACTED_BYTES
        || (pkg.size_bytes > 0 && offset > pkg.size_bytes)
    {
        offset = 0;
    }
    if offset != 0 && offset == pkg.size_bytes {
        return Ok((offset, true));
    }
    check(cancel)?;
    let mut request = agent.get(&pkg.url).header("Accept-Encoding", "identity");
    if offset > 0 {
        request = request.header("Range", &format!("bytes={offset}-"));
    }
    let mut response = request.call().map_err(|e| {
        CoreError::ProcessFailed(format!("SDK download failed for {}: {e}", pkg.name))
    })?;
    let declared = response.body().content_length();
    let total = match response.status().as_u16() {
        200 => {
            offset = 0;
            declared.unwrap_or(pkg.size_bytes)
        }
        206 => {
            let header = response
                .headers()
                .get("content-range")
                .and_then(|h| h.to_str().ok())
                .unwrap_or_default();
            let total = content_range(header, offset)?;
            if declared.is_some_and(|len| len != total - offset) {
                return Err(invalid("Invalid SDK download range length"));
            }
            total
        }
        416 if offset > 0
            && pkg.size_bytes == 0
            && response
                .headers()
                .get("content-range")
                .is_some_and(|v| v.as_bytes() == format!("bytes */{offset}").as_bytes()) =>
        {
            return Ok((offset, true));
        }
        status => {
            return Err(CoreError::ProcessFailed(format!(
                "SDK download for {} returned HTTP {status}",
                pkg.name
            )));
        }
    };
    let resumed = offset > 0;
    validate_size(pkg, total)?;
    let mut options = fs::OpenOptions::new();
    options.create(true).write(true).truncate(offset == 0);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW);
    let mut out = options.open(part).map_err(io_error)?;
    out.seek(SeekFrom::Start(offset)).map_err(io_error)?;
    let mut body = response.body_mut().as_reader();
    let mut buf = [0; DOWNLOAD_CHUNK];
    let mut last = offset;
    loop {
        check(cancel)?;
        let n = body.read(&mut buf).map_err(|e| {
            CoreError::ProcessFailed(format!("SDK download interrupted for {}: {e}", pkg.name))
        })?;
        if n == 0 {
            break;
        }
        offset += n as u64;
        if (total > 0 && offset > total) || offset > MAX_EXTRACTED_BYTES {
            return Err(invalid("SDK download exceeds size limit"));
        }
        out.write_all(&buf[..n]).map_err(io_error)?;
        if offset - last >= (DOWNLOAD_CHUNK * 4) as u64 {
            report(SdkDownloadStage::Downloading, offset, total);
            last = offset;
        }
    }
    out.flush().map_err(io_error)?;
    if total != 0 && offset != total {
        return Err(invalid("Incomplete SDK download"));
    }
    report(SdkDownloadStage::Downloading, offset, offset);
    Ok((offset, resumed))
}

fn validate_size(pkg: &SdkPackageInfo, size: u64) -> CoreResult<()> {
    if size > MAX_EXTRACTED_BYTES || (pkg.size_bytes != 0 && pkg.size_bytes != size) {
        return Err(invalid(format!(
            "Invalid SDK archive size for {}",
            pkg.name
        )));
    }
    Ok(())
}

fn verify(file: &Path, expected: &str, cancel: &Cancel<'_>) -> CoreResult<bool> {
    let mut reader = fs::File::open(file).map_err(io_error)?;
    let mut hash = Sha256::new();
    let mut buf = [0; DOWNLOAD_CHUNK];
    loop {
        check(cancel)?;
        let n = reader.read(&mut buf).map_err(io_error)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()) == expected)
}

pub(super) fn source(
    agent: Option<&ureq::Agent>,
    pkg: &SdkPackageInfo,
    cache: &Path,
    report: &Report<'_>,
    cancel: &Cancel<'_>,
) -> CoreResult<(PathBuf, u64)> {
    let digest = pkg.sha256.trim().to_ascii_lowercase();
    if !digest.is_empty() && (digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(invalid("Invalid SDK SHA-256 checksum"));
    }
    if pkg.url.starts_with("file:") {
        let path = local_path(&pkg.url)?;
        let size = fs::metadata(&path).map_err(io_error)?;
        if !size.is_file() {
            return Err(invalid("SDK import is not a file"));
        }
        validate_size(pkg, size.len())?;
        report(SdkDownloadStage::Verifying, size.len(), size.len());
        if !digest.is_empty() && !verify(&path, &digest, cancel)? {
            return Err(CoreError::ProcessFailed(
                "SDK archive SHA-256 mismatch".into(),
            ));
        }
        return Ok((path, size.len()));
    }
    super::super::validate_http_url(&pkg.url)?;
    let agent = agent.ok_or_else(|| invalid("Missing SDK download agent"))?;
    let cache_file = cache.join(safe_cache_filename(pkg));
    let verified = cache.join(format!("{digest}.verified"));
    if !digest.is_empty()
        && let Some(size) = regular_size(&verified)?
    {
        report(SdkDownloadStage::Verifying, size, size);
        if size <= MAX_EXTRACTED_BYTES && verify(&verified, &digest, cancel)? {
            validate_size(pkg, size)?;
            return Ok((verified, size));
        }
        fs::remove_file(&verified).map_err(io_error)?;
    }
    let size = loop {
        let (size, resumed) = fetch(agent, pkg, &cache_file, report, cancel)?;
        report(SdkDownloadStage::Verifying, size, size);
        if digest.is_empty() {
            return Ok((cache_file, size));
        }
        if verify(&cache_file, &digest, cancel)? {
            break size;
        }
        fs::remove_file(&cache_file).map_err(io_error)?;
        // A corrupt prefix cannot be fixed by another Range. Discard it and
        // request the complete archive once. A fresh mismatch is final.
        if !resumed {
            return Err(CoreError::ProcessFailed(
                "SDK archive SHA-256 mismatch".into(),
            ));
        }
    };
    fs::rename(cache_file, &verified).map_err(io_error)?;
    Ok((verified, size))
}

#[test]
fn range_and_local_file_sources_have_strict_boundaries() {
    assert_eq!(content_range("bytes 150-199/200", 150).unwrap(), 200);
    for value in [
        "bytes 0-199/200",
        "bytes 150-198/200",
        "bytes */200",
        "bytes 150-149/150",
    ] {
        assert!(content_range(value, 150).is_err());
    }
    for uri in [
        "file://remote/share/sdk.zip",
        "file:local.zip",
        "../sdk.zip",
        "file:///a/%2Fescape",
        "file:///a.zip?foo",
    ] {
        assert!(local_path(uri).is_err());
    }
}
