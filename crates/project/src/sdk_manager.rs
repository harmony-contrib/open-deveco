//! OpenHarmony SDK Manager：本地多 API 版本扫描、在线清单拉取、断点续传下载、
//! SHA-256 校验、跨平台安全解压、卸载与配置持久化。
//!
//! 在线下载源支持华为云开源镜像的版本目录（`<base>/<version>/ohos-sdk-*.tar.gz` +
//! `.sha256`），也兼容自研 JSON 清单 URL；HarmonyOS NEXT 闭源 SDK 仅允许通过本地
//! `sdk_path` 指向/导入已有目录。

mod metadata;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::time::Duration;

use open_deveco_core::{
    CoreError, CoreResult, SdkComponentKind, SdkDownloadProgress, SdkDownloadStage,
    SdkInstalledVersion, SdkPackageInfo,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

const DOWNLOAD_CHUNK: usize = 64 * 1024;
const MAX_MANIFEST_BYTES: usize = 2 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 100_000;
const MAX_EXTRACTED_BYTES: u64 = 32 * 1024 * 1024 * 1024;
const DEFAULT_SDK_MIRROR: &str = "https://repo.huaweicloud.com/openharmony/os";

type MirrorArchive = (String, String, u64);
type MirrorProbe = (String, CoreResult<Option<MirrorArchive>>);

/// SDK 管理器后端服务：无自有状态，配置持久化由调用方注入的存储闭包完成。
fn cancelled_err() -> CoreError {
    CoreError::ProcessFailed("SDK task cancelled".into())
}

/// 扫描本地 `sdk_root` 下已安装的 OpenHarmony / HarmonyOS API 版本与组件。
pub fn scan_installed_versions(sdk_root: &Path) -> CoreResult<Vec<SdkInstalledVersion>> {
    if !sdk_root.exists() {
        return Ok(Vec::new());
    }
    if !sdk_root.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "SDK root is not a directory: {}",
            sdk_root.display()
        )));
    }
    let mut versions = Vec::new();
    metadata::scan(sdk_root, 0, None, &mut versions)?;
    versions.sort_by_key(|v| metadata::api_number(&v.api_version));
    Ok(versions)
}

fn normalize_api_version(raw: &str) -> String {
    metadata::api_number(raw)
        .map(|n| format!("API{n}"))
        .unwrap_or_default()
}

/// Resolve an explicitly selected local package. The installer rechecks the
/// digest so an archive replaced after the user reviewed it is rejected.
pub fn offline_sdk_package(
    archive: &Path,
    api: &str,
    component: SdkComponentKind,
) -> CoreResult<SdkPackageInfo> {
    let api_version = normalize_api_version(api);
    let name = archive
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let extension = name.to_ascii_lowercase();
    if api_version.is_empty()
        || !archive.is_absolute()
        || !archive.is_file()
        || ![".zip", ".tar.gz", ".tgz"]
            .iter()
            .any(|suffix| extension.ends_with(suffix))
    {
        return Err(CoreError::InvalidInput(
            "Select a local ZIP or tar.gz archive and a valid SDK API level".into(),
        ));
    }
    let mut file = fs::File::open(archive).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    let mut sha = Sha256::new();
    let size_bytes =
        std::io::copy(&mut file, &mut sha).map_err(|e| CoreError::Internal(e.to_string()))?;
    if size_bytes == 0 {
        return Err(CoreError::InvalidInput("Empty SDK archive".into()));
    }
    Ok(SdkPackageInfo {
        name: name.into(),
        version: api_version.clone(),
        component,
        api_version,
        platform: mirror_platform_label().into(),
        size_bytes,
        sha256: format!("{:x}", sha.finalize()),
        url: open_deveco_core::path::path_to_file_uri(archive),
        installed: false,
        installed_path: None,
        installed_version: None,
        update_available: false,
        disk_size_bytes: 0,
    })
}

fn dir_size(path: &Path) -> u64 {
    fn walk(p: &Path, total: &mut u64) {
        let Ok(meta) = fs::symlink_metadata(p) else {
            return;
        };
        if meta.file_type().is_symlink() {
            return;
        }
        if meta.is_file() {
            *total = total.saturating_add(meta.len());
            return;
        }
        if meta.is_dir()
            && let Ok(entries) = fs::read_dir(p)
        {
            for entry in entries.flatten() {
                walk(&entry.path(), total);
            }
        }
    }
    let mut total = 0;
    walk(path, &mut total);
    total
}

/// 拉取 OpenHarmony SDK 组件清单。
///
/// `mirror_url` 可以是：
/// - 以 `.json` 结尾的自定义 JSON 清单地址；
/// - 镜像根目录（默认 `https://repo.huaweicloud.com/openharmony/os`），读取目录索引
///   并从 `<版本>/ohos-sdk-*.tar.gz` 与 `.sha256` 生成版本列表。
pub fn fetch_packages(
    sdk_root: &Path,
    mirror_url: Option<&str>,
    proxy_url: Option<&str>,
    installed: &[SdkInstalledVersion],
) -> CoreResult<Vec<SdkPackageInfo>> {
    let raw = mirror_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_SDK_MIRROR);
    validate_http_url(raw)?;
    let agent = build_agent(proxy_url)?;
    if raw
        .split(['?', '#'])
        .next()
        .unwrap_or(raw)
        .ends_with(".json")
    {
        fetch_json_manifest(&agent, raw, sdk_root, installed)
    } else {
        fetch_mirror_packages(&agent, raw, sdk_root, installed)
    }
}

fn fetch_json_manifest(
    agent: &ureq::Agent,
    url: &str,
    sdk_root: &Path,
    installed: &[SdkInstalledVersion],
) -> CoreResult<Vec<SdkPackageInfo>> {
    let (status, bytes) = http_get_bytes(agent, url, "application/json", MAX_MANIFEST_BYTES)?;
    if !(200..300).contains(&status) {
        return Err(CoreError::ProcessFailed(format!(
            "SDK manifest request returned HTTP {status}"
        )));
    }
    let packages = parse_manifest(&bytes, sdk_root, installed)?;
    let base = manifest_base_url(url);
    Ok(packages
        .into_iter()
        .map(|mut pkg| {
            pkg.url = resolve_package_url(&base, &pkg.url);
            pkg
        })
        .collect())
}

fn http_get_bytes(
    agent: &ureq::Agent,
    url: &str,
    accept: &str,
    limit: usize,
) -> CoreResult<(u16, Vec<u8>)> {
    let mut resp = agent
        .get(url)
        .header("Accept", accept)
        .call()
        .map_err(|err| CoreError::ProcessFailed(format!("SDK HTTP request failed: {err}")))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Ok((status, Vec::new()));
    }
    let mut bytes = Vec::new();
    resp.body_mut()
        .as_reader()
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|err| CoreError::ProcessFailed(format!("SDK HTTP read failed: {err}")))?;
    if bytes.len() > limit {
        return Err(CoreError::InvalidInput(format!(
            "SDK response from {url} exceeds {limit} bytes"
        )));
    }
    Ok((status, bytes))
}

fn fetch_mirror_packages(
    agent: &ureq::Agent,
    base: &str,
    sdk_root: &Path,
    installed: &[SdkInstalledVersion],
) -> CoreResult<Vec<SdkPackageInfo>> {
    let base = base.trim_end_matches('/');
    let listing_url = format!("{base}/");
    let (status, html) = http_get_bytes(
        agent,
        &listing_url,
        "text/html,application/xhtml+xml",
        MAX_MANIFEST_BYTES,
    )?;
    if !(200..300).contains(&status) {
        return Err(CoreError::ProcessFailed(format!(
            "SDK mirror listing request returned HTTP {status}: {listing_url}"
        )));
    }
    let html = String::from_utf8_lossy(&html);
    let mut versions: Vec<String> = extract_hrefs(&html)
        .into_iter()
        .filter_map(|href| {
            let path = href.split(['?', '#']).next()?.trim();
            let name = path
                .strip_prefix("./")
                .unwrap_or(path)
                .trim_end_matches('/');
            if name.is_empty()
                || name.contains('/')
                || !name.starts_with(|c: char| c.is_ascii_digit())
            {
                return None;
            }
            if !(name.contains("-Release") || name.contains("-LTS")) {
                return None;
            }
            Some(name.to_owned())
        })
        .collect();
    versions.sort();
    versions.dedup();
    versions.reverse();

    let archives = mirror_archive_candidates();
    let platform = mirror_platform_label();
    let workers = versions.len().clamp(1, 6);
    let chunk_size = versions.len().div_ceil(workers).max(1);
    let probed: Vec<MirrorProbe> = std::thread::scope(|scope| {
        let handles: Vec<_> = versions
            .chunks(chunk_size)
            .map(|chunk| {
                let agent = agent.clone();
                let base = base.to_owned();
                let chunk = chunk.to_vec();
                scope.spawn(move || {
                    chunk
                        .into_iter()
                        .map(|version| {
                            let result = find_mirror_archive(&agent, &base, &version, archives);
                            (version, result)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap_or_default())
            .collect()
    });
    let mut out = Vec::new();
    for (version, result) in probed {
        let Some((archive, sha256, size_bytes)) = result? else {
            continue;
        };
        let api_version = mirror_api_version(&version);
        if metadata::api_number(&api_version).is_none() {
            continue;
        }
        for component in [
            SdkComponentKind::Bundle,
            SdkComponentKind::Ets,
            SdkComponentKind::Js,
            SdkComponentKind::Native,
            SdkComponentKind::Previewer,
            SdkComponentKind::Toolchains,
        ] {
            let mut package = SdkPackageInfo {
                api_version: api_version.clone(),
                component,
                name: if component == SdkComponentKind::Bundle {
                    format!("OpenHarmony SDK {version}")
                } else {
                    format!("OpenHarmony {} {version}", component.label())
                },
                version: version.clone(),
                platform: platform.to_owned(),
                size_bytes,
                sha256: sha256.clone(),
                url: format!("{base}/{version}/{archive}"),
                installed: false,
                installed_version: None,
                update_available: false,
                installed_path: None,
                disk_size_bytes: 0,
            };
            metadata::annotate(&mut package, sdk_root, installed);
            out.push(package);
        }
    }
    if out.is_empty() {
        return Err(CoreError::ProcessFailed(format!(
            "No OpenHarmony SDK packages found at {base}/"
        )));
    }
    Ok(out)
}

fn extract_hrefs(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset < lower.len() {
        let Some(pos) = lower[offset..].find("href=") else {
            break;
        };
        let after = offset + pos + "href=".len();
        let rest = &lower[after..];
        let Some(first) = rest.chars().next() else {
            break;
        };
        let (value_start, value_len, consumed) = if first == '"' || first == '\'' {
            let tail = &rest[1..];
            let Some(end) = tail.find(first) else {
                break;
            };
            (after + 1, end, 1 + end + 1)
        } else {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '>')
                .unwrap_or(rest.len());
            (after, end, end)
        };
        let raw = html[value_start..value_start + value_len].trim();
        if !raw.is_empty() {
            out.push(raw.to_owned());
        }
        offset = after + consumed;
    }
    out
}

fn mirror_platform_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

fn mirror_archive_candidates() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &[
            "ohos-sdk-mac-public.tar.gz",
            "ohos-sdk-mac-public-signed.tar.gz",
        ]
    } else {
        &["ohos-sdk-windows_linux-public.tar.gz"]
    }
}

fn find_mirror_archive(
    agent: &ureq::Agent,
    base: &str,
    version: &str,
    candidates: &[&str],
) -> CoreResult<Option<MirrorArchive>> {
    for archive in candidates {
        let sha_url = format!("{base}/{version}/{archive}.sha256");
        let (status, bytes) = http_get_bytes(agent, &sha_url, "text/plain", 4096)?;
        if !(200..300).contains(&status) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let Some(sha256) = parse_sha256(&text) else {
            return Err(CoreError::InvalidInput(format!(
                "SDK checksum file has no SHA-256 hex: {sha_url}"
            )));
        };
        let tar_url = format!("{base}/{version}/{archive}");
        let head = agent
            .head(&tar_url)
            .call()
            .map_err(|err| CoreError::ProcessFailed(format!("SDK HEAD request failed: {err}")))?;
        let head_status = head.status().as_u16();
        let size_bytes = if (200..300).contains(&head_status) {
            head.body().content_length().unwrap_or_else(|| {
                head.headers()
                    .get("content-length")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.trim().parse::<u64>().ok())
                    .unwrap_or(0)
            })
        } else {
            0
        };
        return Ok(Some(((*archive).to_owned(), sha256, size_bytes)));
    }
    Ok(None)
}

fn parse_sha256(text: &str) -> Option<String> {
    text.split_whitespace().find_map(|token| {
        let token = token.trim();
        (token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| token.to_ascii_lowercase())
    })
}

fn mirror_api_version(version: &str) -> String {
    let release = version.trim().split('-').next().unwrap_or_default();
    let mut parts = release.split('.');
    let major = parts.next().and_then(|v| v.parse::<u32>().ok());
    let minor = parts.next().and_then(|v| v.parse::<u32>().ok());
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok();
    let level = match (major, minor, patch) {
        (Some(4), Some(0), _) => 10,
        (Some(4), Some(1), _) => 11,
        (Some(5), Some(0), Some(p @ 0..=5)) => 12 + p,
        (Some(5), Some(1), Some(p @ 0..=1)) => 18 + p,
        (Some(6), Some(0), Some(p @ 0..=2)) => 20 + p,
        (Some(6), Some(1), Some(p @ 0..=2)) => 23 + p,
        (Some(7), Some(0), _) | (Some(26), Some(0), _) => 26,
        _ => return String::new(),
    };
    format!("API{level}")
}

fn manifest_base_url(manifest_url: &str) -> String {
    let trimmed = manifest_url.trim_end_matches('/');
    if let Some(idx) = trimmed.rfind('/') {
        trimmed[..idx].to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn resolve_package_url(base: &str, raw: &str) -> String {
    let raw = raw.trim();
    if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_owned()
    } else if let Some(rest) = raw.strip_prefix('/') {
        format!("{base}/{rest}")
    } else {
        format!("{base}/{raw}")
    }
}

fn validate_http_url(url: &str) -> CoreResult<()> {
    if url.starts_with("https://") || url.starts_with("http://") {
        Ok(())
    } else {
        Err(CoreError::InvalidInput(format!(
            "SDK source URL must be http(s): {url}"
        )))
    }
}

mod archives;
use archives::build_agent;
pub use archives::install_packages;
#[cfg(test)]
use archives::{safe_cache_filename, safe_extract_archive};

fn parse_manifest(
    bytes: &[u8],
    sdk_root: &Path,
    installed: &[SdkInstalledVersion],
) -> CoreResult<Vec<SdkPackageInfo>> {
    let val: Value = serde_json::from_slice(bytes)
        .map_err(|err| CoreError::InvalidInput(format!("invalid SDK manifest JSON: {err}")))?;
    let items = manifest_items(&val).ok_or_else(|| {
        CoreError::InvalidInput("SDK manifest must contain a 'packages' array".into())
    })?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let api = ["api_version", "apiVersion", "api"]
            .iter()
            .find_map(|name| {
                let value = item.get(name)?;
                value
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| value.as_u64().map(|n| n.to_string()))
            })
            .unwrap_or_default();
        let api_version = normalize_api_version(&api);
        if api_version.is_empty() {
            return Err(CoreError::InvalidInput(format!(
                "Invalid SDK API level: {api}"
            )));
        }
        let raw_component = first_str(item, &["component", "kind", "type"]).unwrap_or_default();
        let component = SdkComponentKind::from_id(&raw_component).ok_or_else(|| {
            CoreError::InvalidInput(format!(
                "unknown SDK component kind '{raw_component}' in manifest"
            ))
        })?;
        let name = first_str(item, &["name", "id"]).unwrap_or_else(|| raw_component.clone());
        let version = first_str(item, &["version"]).unwrap_or_default();
        let platform = first_str(item, &["platform", "os"]).unwrap_or_else(|| "all".to_owned());
        let size_bytes = item
            .get("size")
            .or_else(|| item.get("size_bytes"))
            .or_else(|| item.get("sizeBytes"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let sha256 = first_str(item, &["sha256", "sha256sum", "checksum"]).unwrap_or_default();
        let url = first_str(item, &["url", "download_url", "downloadUrl"]).unwrap_or_default();
        if name.is_empty() || url.is_empty() {
            return Err(CoreError::InvalidInput(
                "SDK manifest package missing name or url".into(),
            ));
        }
        if url.trim_start().to_ascii_lowercase().starts_with("file:") || url.contains('\\') {
            return Err(CoreError::InvalidInput(
                "Remote SDK manifests cannot import local files".into(),
            ));
        }
        let mut package = SdkPackageInfo {
            api_version,
            component,
            name,
            version,
            platform,
            size_bytes,
            sha256,
            url,
            installed: false,
            installed_path: None,
            installed_version: None,
            update_available: false,
            disk_size_bytes: 0,
        };
        metadata::annotate(&mut package, sdk_root, installed);
        out.push(package);
    }
    Ok(out)
}

fn manifest_items(val: &Value) -> Option<&[Value]> {
    val.get("packages")
        .or_else(|| val.get("items"))
        .or_else(|| val.get("sdkPackages"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .or_else(|| val.as_array().map(Vec::as_slice))
}

fn first_str(item: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| {
        item.get(*k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    })
}

fn sdk_install_target(sdk_root: &Path, api_version: &str, component: &SdkComponentKind) -> PathBuf {
    let version_dir = if api_version.trim().is_empty() {
        "API-latest".to_owned()
    } else {
        normalize_api_version(api_version)
    };
    let version_root = sdk_root.join(version_dir);
    match component {
        SdkComponentKind::Bundle => version_root,
        _ => version_root.join(component.id()),
    }
}

/// 卸载指定 API 版本下的单个组件；`component` 为 `None` 时删除整个 API 版本目录。
pub fn uninstall_sdk_package(
    sdk_root: &Path,
    api_version: &str,
    component: Option<&str>,
) -> CoreResult<()> {
    let version_dir = safe_child(sdk_root, &normalize_api_version(api_version))?;
    if !version_dir.is_dir() || version_dir.is_symlink() {
        return Err(CoreError::InvalidInput(format!(
            "No managed SDK {api_version} under {}",
            sdk_root.display()
        )));
    }
    let Some(component) = component else {
        fs::remove_dir_all(&version_dir).map_err(|err| {
            CoreError::Internal(format!(
                "failed to uninstall SDK directory {}: {err}",
                version_dir.display()
            ))
        })?;
        return Ok(());
    };
    let kind = SdkComponentKind::from_id(component).ok_or_else(|| {
        CoreError::InvalidInput(format!("unknown SDK component kind '{component}'"))
    })?;
    let target = version_dir.join(kind.id());
    // Only the tree created by this manager is writable. A second installation
    // of the same API in a bundled or nested SDK is independent.
    if !target.is_dir() || target.is_symlink() {
        return Err(CoreError::InvalidInput(format!(
            "SDK component '{}' is not installed in {}",
            kind.id(),
            version_dir.display()
        )));
    }
    fs::remove_dir_all(&target).map_err(|err| {
        CoreError::Internal(format!(
            "failed to remove SDK component {}: {err}",
            target.display()
        ))
    })?;
    // 如果版本目录已空，则顺带清理空目录。
    if let Err(err) = fs::remove_dir(&version_dir)
        && err.kind() != std::io::ErrorKind::DirectoryNotEmpty
    {
        return Err(CoreError::Internal(format!(
            "failed to clean up SDK {}: {err}",
            version_dir.display()
        )));
    }
    Ok(())
}

fn safe_child(root: &Path, name: &str) -> CoreResult<PathBuf> {
    let clean = name.trim();
    if clean.is_empty()
        || clean.contains('/')
        || clean.contains('\\')
        || clean == "."
        || clean == ".."
    {
        return Err(CoreError::InvalidInput(format!(
            "invalid SDK child path '{name}'"
        )));
    }
    Ok(root.join(clean))
}

/// 配置持久化键名（供 `crates/project/src/db.rs` 复用）。
pub const CONFIG_KEY_INSTALL_DIR: &str = "sdk.install_dir";
pub const CONFIG_KEY_MIRROR: &str = "sdk.mirror_url";
pub const CONFIG_KEY_PROXY: &str = "sdk.proxy_url";
pub const CONFIG_KEY_ACTIVE_VERSION: &str = "sdk.active_version";

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    fn make_tar_gz(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut builder = tar::Builder::new(encoder);
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, *name, *data).unwrap();
        }
        let encoder = builder.into_inner().unwrap();
        encoder.finish().unwrap()
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_sdk_{tag}_{uniq}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let options: zip::write::SimpleFileOptions = Default::default();
            for (name, data) in entries {
                writer.start_file(*name, options).unwrap();
                writer.write_all(data).unwrap();
            }
            writer.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    struct MockServer {
        addr: String,
        stop: Arc<AtomicBool>,
        hits: Arc<Mutex<Vec<String>>>,
    }

    impl MockServer {
        fn start(routes: Vec<(String, Vec<u8>, u16)>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap().to_string();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let hits = Arc::new(Mutex::new(Vec::new()));
            let stop_clone = stop.clone();
            let hits_clone = hits.clone();
            std::thread::spawn(move || {
                while !stop_clone.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            // Accepted sockets inherit O_NONBLOCK on macOS. The first
                            // packet need not arrive with accept or contain all headers.
                            stream.set_nonblocking(false).unwrap();
                            stream
                                .set_read_timeout(Some(Duration::from_secs(5)))
                                .unwrap();
                            let mut header_buf = [0u8; 4096];
                            let mut n = 0;
                            while !header_buf[..n].ends_with(b"\r\n\r\n") {
                                assert!(n < header_buf.len(), "HTTP request header too large");
                                let count = stream.read(&mut header_buf[n..]).unwrap();
                                if count == 0 {
                                    break;
                                }
                                n += count;
                            }
                            if n == 0 {
                                continue;
                            }
                            let req = String::from_utf8_lossy(&header_buf[..n]).to_string();
                            let first_line = req.lines().next().unwrap_or_default();
                            let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                            let is_head = first_line.starts_with("HEAD ");
                            hits_clone.lock().unwrap().push(req.clone());
                            let range_start = req.lines().find_map(|l| {
                                let lower = l.to_ascii_lowercase();
                                lower
                                    .strip_prefix("range: bytes=")
                                    .and_then(|v| v.split('-').next())
                                    .and_then(|v| v.parse::<usize>().ok())
                            });
                            if let Some((_, body, status)) =
                                routes.iter().find(|(p, _, _)| p == path)
                            {
                                if !is_head
                                    && let (Some(start), 200) = (range_start, *status)
                                    && start < body.len()
                                {
                                    let slice = &body[start..];
                                    let head = format!(
                                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                                        slice.len(),
                                        start,
                                        body.len() - 1,
                                        body.len()
                                    );
                                    let _ = stream.write_all(head.as_bytes());
                                    let _ = stream.write_all(slice);
                                    continue;
                                }
                                let head = format!(
                                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(head.as_bytes());
                                if !is_head {
                                    let _ = stream.write_all(body);
                                }
                            } else {
                                let _ = stream.write_all(
                                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                );
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self { addr, stop, hits }
        }

        fn url(&self, path: &str) -> String {
            format!("http://{}{path}", self.addr)
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
        }
    }

    #[test]
    fn scans_numeric_and_bundled_sdks_without_cross_channel_removal() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for path in [
            "12/ets",
            "openharmony/17/native",
            "default/openharmony/API22/native",
            "API22/native",
        ] {
            fs::create_dir_all(root.join(path)).unwrap();
        }
        for (dir, name, api) in [
            ("default/hms/ets", "oh-uni-package.json", r#""26""#),
            ("default/openharmony/native", "uni-package.json", "26"),
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
            fs::write(
                root.join(dir).join(name),
                format!(r#"{{"apiVersion":{api},"version":"26.0.0"}}"#),
            )
            .unwrap();
        }
        let found = scan_installed_versions(root).unwrap();
        assert_eq!(
            found
                .iter()
                .map(|v| v.api_version.as_str())
                .collect::<Vec<_>>(),
            ["API12", "API17", "API22", "API22", "API26", "API26"]
        );
        assert!(uninstall_sdk_package(root, "12", None).is_err());
        assert!(uninstall_sdk_package(root, "../API22", None).is_err());
        assert!(uninstall_sdk_package(root, "-22", None).is_err());
        uninstall_sdk_package(root, "API22", Some("native")).unwrap();
        assert!(root.join("default/openharmony/API22/native").exists());
        assert!(!root.join("API22").exists());
        let catalog = br#"{"packages":[{"api":26,"component":"ets","url":"ets.zip"}]}"#;
        assert!(!parse_manifest(catalog, root, &found).unwrap()[0].installed);
    }

    #[test]
    fn detects_numeric_patch_upgrades_and_rejects_remote_file_urls() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("openharmony/16/ets")).unwrap();
        fs::write(
            root.join("openharmony/16/ets/oh-uni-package.json"),
            r#"{"version":"5.0.9"}"#,
        )
        .unwrap();
        let installed = scan_installed_versions(root).unwrap();
        for (revision, upgrade) in [
            ("5.0.10-Release", true),
            ("5.0.9.0", false),
            ("5.0.8", false),
        ] {
            let manifest = serde_json::json!({"packages":[{"apiVersion":16,"component":"ets","version":revision,"url":"ets.zip"}]});
            let package = parse_manifest(manifest.to_string().as_bytes(), root, &installed)
                .unwrap()
                .remove(0);
            assert_eq!(package.installed_version.as_deref(), Some("5.0.9"));
            assert!(package.installed);
            assert_eq!(package.update_available, upgrade);
        }
        assert!(
            parse_manifest(
                br#"{"packages":[{"api":16,"component":"ets","url":"file:///local.zip"}]}"#,
                root,
                &installed
            )
            .is_err()
        );
    }

    #[test]
    fn offline_archive_pins_contents_and_requires_an_explicit_level() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test #1.zip");
        let bytes = make_zip(&[("native/tool", b"contents")]);
        fs::write(&path, &bytes).unwrap();
        let package = offline_sdk_package(&path, "API 22", SdkComponentKind::Native).unwrap();
        assert_eq!(package.sha256, sha256_hex(&bytes));
        assert_eq!(package.size_bytes, bytes.len() as u64);
        assert_eq!(
            open_deveco_core::path::file_uri_to_path(&package.url),
            Some(path.clone())
        );
        assert!(offline_sdk_package(&path, "", SdkComponentKind::Native).is_err());
    }

    #[test]
    fn recognizes_platform_release_api_levels() {
        for (release, api) in [
            ("5.0.4", 16),
            ("5.0.5", 17),
            ("5.1.0", 18),
            ("5.1.1", 19),
            ("6.0.0", 20),
            ("6.0.1", 21),
            ("6.0.2", 22),
            ("6.1.0", 23),
            ("6.1.1", 24),
            ("26.0.0", 26),
        ] {
            assert_eq!(
                mirror_api_version(&format!("{release}-Release")),
                format!("API{api}")
            );
        }
        assert_eq!(mirror_api_version("unknown"), "");
    }

    #[test]
    fn scans_multiple_installed_api_versions_and_components() {
        let root = temp_dir("scan");
        let api12 = root.join("API12");
        fs::create_dir_all(api12.join("ets")).unwrap();
        fs::create_dir_all(api12.join("toolchains")).unwrap();
        fs::write(
            api12.join("ets/oh-uni-package.json"),
            r#"{"name":"ets","apiVersion":"12"}"#,
        )
        .unwrap();
        fs::create_dir_all(root.join("default/openharmony/API15/native")).unwrap();
        fs::create_dir_all(root.join("default/openharmony/API15/ets")).unwrap();

        let scanned = scan_installed_versions(&root).unwrap();
        assert_eq!(scanned.len(), 2);
        let api12_entry = scanned.iter().find(|v| v.api_version == "API12").unwrap();
        assert!(api12_entry.components.contains(&SdkComponentKind::Ets));
        assert!(
            api12_entry
                .components
                .contains(&SdkComponentKind::Toolchains)
        );
        assert!(api12_entry.disk_size_bytes > 0);
        let api15 = scanned.iter().find(|v| v.api_version == "API15").unwrap();
        assert!(api15.components.contains(&SdkComponentKind::Native));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_path_traversal_and_extracts_safe_entries() {
        let root = temp_dir("safe_extract");
        let zip_bytes = make_zip(&[
            ("ets/oh-uni-package.json", b"{\"apiVersion\":\"12\"}"),
            ("toolchains/hdc", b"hdc-binary"),
        ]);
        let archive = root.join("safe.zip");
        fs::write(&archive, &zip_bytes).unwrap();
        let target = root.join("out");
        safe_extract_archive(&archive, &target).unwrap();
        assert_eq!(
            fs::read_to_string(target.join("ets/oh-uni-package.json")).unwrap(),
            "{\"apiVersion\":\"12\"}"
        );
        assert!(target.join("toolchains/hdc").is_file());

        let evil = path_to_unsafe_zip();
        let evil_archive = root.join("evil.zip");
        fs::write(&evil_archive, &evil).unwrap();
        let evil_target = root.join("evil_out");
        let err = safe_extract_archive(&evil_archive, &evil_target).unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)), "{err:?}");
        assert!(!root.join("escaped.txt").exists());
        let _ = fs::remove_dir_all(&root);
    }

    fn path_to_unsafe_zip() -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let options: zip::write::SimpleFileOptions = Default::default();
            writer.start_file("../escaped.txt", options).unwrap();
            writer.write_all(b"evil").unwrap();
            writer.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn downloads_with_range_resume_verifies_sha256_and_installs() {
        let root = temp_dir("download");
        let zip_bytes = make_zip(&[
            ("ets/oh-uni-package.json", b"{\"apiVersion\":\"14\"}"),
            (
                "ets/build-tools/ets-loader/loader.js",
                b"module.exports={};",
            ),
        ]);
        let hash = sha256_hex(&zip_bytes);
        // 固定端口不可预知：MockServer 支持把 /manifest 中 url 留空由客户端补全的能力，
        // 这里让 manifest 返回相对路径，并让 MockServer 支持相对 path 解析。
        let manifest = serde_json::json!({
            "packages": [{
                "api_version": "API14",
                "component": "ets",
                "name": "ets-API14.zip",
                "version": "1.0.0",
                "platform": "linux",
                "size": zip_bytes.len(),
                "sha256": hash,
                "url": "/ets-API14.zip"
            }]
        })
        .to_string()
        .into_bytes();
        let server = MockServer::start(vec![
            ("/sdk-manifest.json".into(), manifest, 200),
            ("/ets-API14.zip".into(), zip_bytes.clone(), 200),
        ]);
        let mirror = server.url("/sdk-manifest.json");
        let packages = fetch_packages(&root, Some(&mirror), None, &[]).unwrap();
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].component, SdkComponentKind::Ets);
        assert!(!packages[0].installed);
        assert!(!root.join("API14/ets").exists());
        let progress_log = Mutex::new(Vec::new());
        let progress = |p: SdkDownloadProgress| progress_log.lock().unwrap().push(p.stage);
        let installed =
            install_packages(&root, &packages, Some(&mirror), None, &progress, &|| false).unwrap();
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].api_version, "API14");
        assert!(installed[0].components.contains(&SdkComponentKind::Ets));
        assert!(
            root.join("API14/ets/build-tools/ets-loader/loader.js")
                .is_file()
        );
        assert!(!root.join("API14/ets/ets").exists());
        let stages = progress_log.lock().unwrap().clone();
        assert!(stages.contains(&SdkDownloadStage::Downloading));
        assert!(stages.contains(&SdkDownloadStage::Verifying));
        assert!(stages.contains(&SdkDownloadStage::Extracting));
        assert!(stages.contains(&SdkDownloadStage::Completed));

        let cache_dir = root.join(".sdk-downloads");
        let verified = cache_dir.join(format!("{hash}.verified"));
        let part = cache_dir.join(safe_cache_filename(&packages[0]));
        let mut other = packages[0].clone();
        other.url = server.url("/another-mirror.zip");
        assert_ne!(part, cache_dir.join(safe_cache_filename(&other)));
        let hits = || server.hits.lock().unwrap().len();
        let previous = hits();
        install_packages(&root, &[other], Some(&mirror), None, &progress, &|| false).unwrap();
        assert_eq!(hits(), previous, "verified bytes can be shared by mirrors");

        // A damaged cache must never reach extraction, even with the correct size.
        fs::write(&verified, vec![0; zip_bytes.len()]).unwrap();
        install_packages(&root, &packages, Some(&mirror), None, &progress, &|| false).unwrap();
        assert_eq!(hits(), previous + 1);
        assert_eq!(fs::read(&verified).unwrap(), zip_bytes);

        fs::remove_file(&verified).unwrap();
        let partial = &zip_bytes[..zip_bytes.len() / 2];
        fs::write(&part, partial).unwrap();
        let installed2 =
            install_packages(&root, &packages, Some(&mirror), None, &progress, &|| false).unwrap();
        assert_eq!(installed2.len(), 1);
        assert!(
            server
                .hits
                .lock()
                .unwrap()
                .iter()
                .any(|h| h.to_ascii_lowercase().contains("range: bytes="))
        );

        fs::remove_file(&verified).unwrap();
        fs::write(&part, vec![0; partial.len()]).unwrap();
        let before_repair = hits();
        install_packages(&root, &packages, Some(&mirror), None, &progress, &|| false).unwrap();
        assert_eq!(hits(), before_repair + 2, "discard a corrupt prefix");
        assert_eq!(fs::read(&verified).unwrap(), zip_bytes);
        assert!(!part.exists());

        uninstall_sdk_package(&root, "API14", Some("ets")).unwrap();
        assert!(!root.join("API14").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_corrupt_sha256_and_supports_cancellation() {
        let root = temp_dir("sha");
        let body = make_zip(&[("ets/a.txt", b"x")]);
        let manifest = serde_json::json!({
            "packages": [{
                "api_version": "API14",
                "component": "ets",
                "name": "ets.zip",
                "version": "1",
                "platform": "linux",
                "size": body.len(),
                "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
                "url": "/ets.zip"
            }]
        })
        .to_string()
        .into_bytes();
        let server = MockServer::start(vec![
            ("/manifest.json".into(), manifest, 200),
            ("/ets.zip".into(), body, 200),
        ]);
        let mirror = server.url("/manifest.json");
        let packages = fetch_packages(&root, Some(&mirror), None, &[]).unwrap();
        let err = install_packages(&root, &packages, Some(&mirror), None, &|_| {}, &|| false)
            .unwrap_err();
        assert!(matches!(err, CoreError::ProcessFailed(_)), "{err:?}");

        let cancelled_err =
            install_packages(&root, &packages, Some(&mirror), None, &|_| {}, &|| true).unwrap_err();
        assert!(matches!(cancelled_err, CoreError::ProcessFailed(_)));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fetches_real_mirror_directory_layout_and_installs_tar_gz_bundle() {
        let root = temp_dir("mirror");
        let tar_bytes = make_tar_gz(&[
            (
                "ohos-sdk/linux/ets-linux-x64-5.0.2-Release.zip",
                &make_zip(&[
                    (
                        "ets/oh-uni-package.json",
                        br#"{"apiVersion":"14","platform":"linux"}"#,
                    ),
                    ("toolchains/hdc", b"#!/bin/sh\n"),
                ]),
            ),
            (
                "ohos-sdk/windows/ets-windows-x64-5.0.2-Release.zip",
                &make_zip(&[
                    (
                        "ets/oh-uni-package.json",
                        br#"{"apiVersion":"14","platform":"windows"}"#,
                    ),
                    ("toolchains/hdc.exe", b"hdc"),
                ]),
            ),
            (
                "ohos-sdk/macos/ets-macos-x64-5.0.2-Release.zip",
                &make_zip(&[
                    (
                        "ets/oh-uni-package.json",
                        br#"{"apiVersion":"14","platform":"macos"}"#,
                    ),
                    ("toolchains/hdc", b"hdc-mac"),
                ]),
            ),
        ]);
        let hash = sha256_hex(&tar_bytes);
        let archive = mirror_archive_candidates()[0];
        let html = "<html><body><a href=\"../\">..</a><a href=\"5.0.2-Release/\">5.0.2-Release/</a><a href=\"5.0.1-Release/\">5.0.1-Release/</a><a href=\"6.0-Beta1/\">6.0-Beta1/</a></body></html>";
        let server = MockServer::start(vec![
            ("/".into(), html.as_bytes().to_vec(), 200),
            (
                format!("/5.0.2-Release/{archive}.sha256"),
                format!("{hash}\n").into_bytes(),
                200,
            ),
            (format!("/5.0.2-Release/{archive}"), tar_bytes.clone(), 200),
        ]);
        let base = server.url("/").trim_end_matches('/').to_owned();
        let packages = fetch_packages(&root, Some(&base), None, &[]).unwrap();
        assert_eq!(packages.len(), 6);
        assert!(
            packages
                .iter()
                .any(|p| p.component == SdkComponentKind::Native)
        );
        let pkg = &packages[0];
        assert_eq!(pkg.api_version, "API14");
        assert_eq!(pkg.component, SdkComponentKind::Bundle);
        assert_eq!(pkg.sha256, hash);
        assert_eq!(pkg.size_bytes as usize, tar_bytes.len());
        assert!(pkg.url.ends_with(&format!("/5.0.2-Release/{archive}")));

        let installed =
            install_packages(&root, &packages[..1], Some(&base), None, &|_| {}, &|| false).unwrap();
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].api_version, "API14");
        assert!(installed[0].components.contains(&SdkComponentKind::Ets));
        assert!(
            installed[0]
                .components
                .contains(&SdkComponentKind::Toolchains)
        );
        let manifest = fs::read_to_string(root.join("API14/ets/oh-uni-package.json")).unwrap();
        assert!(
            manifest.contains(&format!("\"platform\":\"{}\"", mirror_platform_label())),
            "{manifest}"
        );
        assert!(!root.join("API14/.sdk-tar-stage").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "requires network access to repo.huaweicloud.com"]
    fn fetches_default_mirror_listing_without_404() {
        let root = temp_dir("live_mirror");
        let packages = fetch_packages(&root, None, None, &[]).unwrap();
        assert!(
            packages
                .iter()
                .any(|p| p.api_version == "API14" && p.component == SdkComponentKind::Bundle),
            "{packages:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
