//! OpenHarmony SDK Manager：本地多 API 版本扫描、在线清单拉取、断点续传下载、
//! SHA-256 校验、跨平台安全解压、卸载与配置持久化。
//!
//! 在线下载源支持华为云开源镜像的版本目录（`<base>/<version>/ohos-sdk-*.tar.gz` +
//! `.sha256`），也兼容自研 JSON 清单 URL；HarmonyOS NEXT 闭源 SDK 仅允许通过本地
//! `sdk_path` 指向/导入已有目录。

use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    collect_installed_versions(sdk_root, 0, &mut versions)?;
    let mut seen = BTreeSet::new();
    versions.retain(|v| seen.insert(v.root.clone()));
    versions.sort_by(|a, b| {
        a.api_version
            .cmp(&b.api_version)
            .then_with(|| a.root.cmp(&b.root))
    });
    Ok(versions)
}

fn collect_installed_versions(
    dir: &Path,
    depth: usize,
    out: &mut Vec<SdkInstalledVersion>,
) -> CoreResult<()> {
    let entries = fs::read_dir(dir).map_err(|err| {
        CoreError::Internal(format!("failed to read SDK dir {}: {err}", dir.display()))
    })?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        // 只把明显带 API 版本特征的目录当作版本身，避免把 base/ets 子目录误当作版本。
        if name.starts_with("API") || name.starts_with("api") {
            let api_version = normalize_api_version(name);
            let components = detect_components(&path);
            let disk_size_bytes = dir_size(&path);
            out.push(SdkInstalledVersion {
                api_version,
                root: path,
                components,
                disk_size_bytes,
            });
            continue;
        }
        // 兼容 `<sdk>/default/openharmony/APIxx` 与 `<sdk>/openharmony/APIxx` 嵌套布局。
        if depth < 4 && matches!(name, "default" | "openharmony" | "hms" | "sdk") {
            collect_installed_versions(&path, depth + 1, out)?;
        }
    }
    Ok(())
}

fn normalize_api_version(raw: &str) -> String {
    let cleaned = raw
        .trim()
        .trim_matches(|c: char| !c.is_ascii_alphanumeric());
    cleaned.replace(['_', ' ', '-'], "")
}

fn detect_components(root: &Path) -> Vec<SdkComponentKind> {
    let mut out = Vec::new();
    let mut push = |kind| {
        if !out.contains(&kind) {
            out.push(kind);
        }
    };
    // 元数据根目录 `oh-uni-package.json` 常见位置：根目录或 `ets`/`toolchains`/`native` 子目录。
    for rel in [
        "ets",
        "ets/build-tools",
        "js",
        "native",
        "toolchains",
        "previewer",
        "arm64-v8a",
        "x86_64",
    ] {
        let p = root.join(rel);
        if p.exists() {
            match rel {
                "ets" | "ets/build-tools" => push(SdkComponentKind::Ets),
                "js" => push(SdkComponentKind::Js),
                "native" | "arm64-v8a" | "x86_64" => push(SdkComponentKind::Native),
                "toolchains" => push(SdkComponentKind::Toolchains),
                "previewer" => push(SdkComponentKind::Previewer),
                _ => {}
            }
        }
    }
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.contains("cangjie") || name.starts_with("cj") {
            push(SdkComponentKind::Cangjie);
        } else if name.contains("previewer") {
            push(SdkComponentKind::Previewer);
        } else if name.contains("native") || name.contains("ndk") {
            push(SdkComponentKind::Native);
        } else if name.contains("ets") || name.contains("arkts") {
            push(SdkComponentKind::Ets);
        }
    }
    let manifest = root.join("oh-uni-package.json");
    if let Ok(raw) = fs::read_to_string(&manifest)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
    {
        let api_version = val
            .get("apiVersion")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !api_version.is_empty() {
            let has_ets = root.join("ets").is_dir() || root.join("ets").exists();
            if has_ets {
                push(SdkComponentKind::Ets);
            }
        }
    }
    out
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
        fetch_mirror_packages(&agent, raw, sdk_root)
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
        let version_root = sdk_root.join(normalize_api_version(&api_version));
        let installed_components = if version_root.is_dir() {
            detect_components(&version_root)
        } else {
            Vec::new()
        };
        let installed = !installed_components.is_empty();
        out.push(SdkPackageInfo {
            api_version,
            component: SdkComponentKind::Bundle,
            name: format!("OpenHarmony SDK {version}"),
            version: version.clone(),
            platform: platform.to_owned(),
            size_bytes,
            sha256,
            url: format!("{base}/{version}/{archive}"),
            installed,
            installed_path: installed.then(|| version_root.clone()),
            disk_size_bytes: if installed {
                dir_size(&version_root)
            } else {
                0
            },
        });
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
    let v = version.trim();
    let mapped = if v.starts_with("4.0") {
        Some("API10")
    } else if v.starts_with("4.1") {
        Some("API11")
    } else if v.starts_with("5.0.0") {
        Some("API12")
    } else if v.starts_with("5.0.1") {
        Some("API13")
    } else if v.starts_with("5.0.2") {
        Some("API14")
    } else if v.starts_with("5.0.3") {
        Some("API15")
    } else if v.starts_with("5.1.0") {
        Some("API18")
    } else if v.starts_with("6.0") {
        Some("API20")
    } else if v.starts_with("6.1.1") {
        Some("API24")
    } else if v.starts_with("6.1") {
        Some("API23")
    } else if v.starts_with("7.0") {
        Some("API26")
    } else {
        None
    };
    mapped.map(str::to_owned).unwrap_or_else(|| {
        let base = v.trim_end_matches("-Release").trim_end_matches("-LTS");
        format!("API{base}")
    })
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

fn build_agent(proxy_url: Option<&str>) -> CoreResult<ureq::Agent> {
    let mut cfg = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .http_status_as_error(false);
    if let Some(proxy) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        let p = ureq::Proxy::new(proxy).map_err(|err| {
            CoreError::InvalidInput(format!("invalid SDK HTTP proxy '{proxy}': {err}"))
        })?;
        cfg = cfg.proxy(Some(p));
    }
    Ok(cfg.build().into())
}

fn parse_manifest(
    bytes: &[u8],
    sdk_root: &Path,
    _installed: &[SdkInstalledVersion],
) -> CoreResult<Vec<SdkPackageInfo>> {
    let val: Value = serde_json::from_slice(bytes)
        .map_err(|err| CoreError::InvalidInput(format!("invalid SDK manifest JSON: {err}")))?;
    let items = manifest_items(&val).ok_or_else(|| {
        CoreError::InvalidInput("SDK manifest must contain a 'packages' array".into())
    })?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let api_version =
            first_str(item, &["api_version", "apiVersion", "api"]).unwrap_or_default();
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
        let target_root = sdk_install_target(sdk_root, &api_version, &component);
        let installed_path = target_root.is_dir().then(|| target_root.clone());
        let installed = installed_path.is_some();
        out.push(SdkPackageInfo {
            api_version,
            component,
            name,
            version,
            platform,
            size_bytes,
            sha256,
            url,
            installed,
            installed_path,
            disk_size_bytes: if installed { dir_size(&target_root) } else { 0 },
        });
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

fn validate_archive_entry(name: &str) -> CoreResult<PathBuf> {
    validate_archive_path(Path::new(name))?.ok_or_else(|| {
        CoreError::InvalidInput(format!("empty archive entry path rejected: {name}"))
    })
}

fn validate_archive_path(path: &Path) -> CoreResult<Option<PathBuf>> {
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::InvalidInput(format!(
                    "unsafe archive entry path rejected: {}",
                    path.display()
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Ok(None);
    }
    Ok(Some(clean))
}

#[allow(clippy::too_many_arguments)]
pub fn install_packages(
    sdk_root: &Path,
    packages: &[SdkPackageInfo],
    _mirror_url: Option<&str>,
    proxy_url: Option<&str>,
    progress: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
    cancelled: &(dyn Fn() -> bool + Send + Sync),
) -> CoreResult<Vec<SdkInstalledVersion>> {
    if packages.is_empty() {
        return scan_installed_versions(sdk_root);
    }
    fs::create_dir_all(sdk_root).map_err(|err| {
        CoreError::Internal(format!(
            "failed to create SDK root {}: {err}",
            sdk_root.display()
        ))
    })?;
    let staging = sdk_root.join(".sdk-downloads");
    fs::create_dir_all(&staging).map_err(|err| {
        CoreError::Internal(format!(
            "failed to create SDK download cache {}: {err}",
            staging.display()
        ))
    })?;
    let agent = build_agent(proxy_url)?;
    for pkg in packages {
        progress(SdkDownloadProgress {
            package_name: pkg.name.clone(),
            downloaded_bytes: 0,
            total_bytes: pkg.size_bytes,
            stage: SdkDownloadStage::Queued,
            message: None,
        });
    }
    let next = AtomicUsize::new(0);
    let abort = AtomicBool::new(false);
    let workers = packages.len().clamp(1, 2);
    let mut first_error: Option<CoreError> = None;
    let staging_ref = &staging;
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let agent = agent.clone();
                let next = &next;
                let abort = &abort;
                scope.spawn(move || -> CoreResult<()> {
                    loop {
                        if cancelled() || abort.load(Ordering::Acquire) {
                            return if cancelled() {
                                Err(cancelled_err())
                            } else {
                                Ok(())
                            };
                        }
                        let index = next.fetch_add(1, Ordering::AcqRel);
                        let Some(pkg) = packages.get(index) else {
                            break;
                        };
                        let result = install_one_package(
                            &agent,
                            sdk_root,
                            staging_ref,
                            pkg,
                            progress,
                            cancelled,
                        );
                        if let Err(error) = result {
                            abort.store(true, Ordering::Release);
                            return Err(error);
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        for handle in handles {
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                    abort.store(true, Ordering::Release);
                }
                Err(_) => {
                    abort.store(true, Ordering::Release);
                    if first_error.is_none() {
                        first_error =
                            Some(CoreError::Internal("SDK install worker panicked".into()));
                    }
                }
            }
        }
    });
    if let Some(error) = first_error {
        return Err(error);
    }
    if cancelled() {
        return Err(cancelled_err());
    }
    let _ = fs::remove_dir(&staging);
    scan_installed_versions(sdk_root)
}

fn install_one_package(
    agent: &ureq::Agent,
    sdk_root: &Path,
    staging: &Path,
    pkg: &SdkPackageInfo,
    progress: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
    cancelled: &(dyn Fn() -> bool + Send + Sync),
) -> CoreResult<()> {
    if cancelled() {
        return Err(cancelled_err());
    }
    let cache_file = staging.join(safe_cache_filename(&pkg.name, &pkg.version));
    download_to_cache(agent, pkg, &cache_file, progress, cancelled)?;
    if cancelled() {
        return Err(cancelled_err());
    }
    progress(SdkDownloadProgress {
        package_name: pkg.name.clone(),
        downloaded_bytes: cache_file.metadata().map(|m| m.len()).unwrap_or(0),
        total_bytes: pkg.size_bytes,
        stage: SdkDownloadStage::Verifying,
        message: None,
    });
    verify_sha256(&cache_file, &pkg.sha256)?;
    if cancelled() {
        return Err(cancelled_err());
    }
    progress(SdkDownloadProgress {
        package_name: pkg.name.clone(),
        downloaded_bytes: cache_file.metadata().map(|m| m.len()).unwrap_or(0),
        total_bytes: pkg.size_bytes,
        stage: SdkDownloadStage::Extracting,
        message: None,
    });
    let target = sdk_install_target(sdk_root, &pkg.api_version, &pkg.component);
    safe_extract_archive(&cache_file, &target)?;
    let _ = fs::remove_file(&cache_file);
    progress(SdkDownloadProgress {
        package_name: pkg.name.clone(),
        downloaded_bytes: pkg.size_bytes,
        total_bytes: pkg.size_bytes,
        stage: SdkDownloadStage::Completed,
        message: None,
    });
    Ok(())
}

fn safe_cache_filename(name: &str, version: &str) -> String {
    let clean = |s: &str| {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>()
    };
    let mut base = format!("{}-{}", clean(name), clean(version));
    if base.trim_matches('_').is_empty() {
        base = "sdk-package".into();
    }
    for suffix in [".zip", ".tar.gz", ".tgz"] {
        if base.to_ascii_lowercase().ends_with(suffix) {
            base.truncate(base.len() - suffix.len());
        }
    }
    base.push_str(".part");
    base
}

fn download_to_cache(
    agent: &ureq::Agent,
    pkg: &SdkPackageInfo,
    cache_file: &Path,
    progress: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
    cancelled: &(dyn Fn() -> bool + Send + Sync),
) -> CoreResult<()> {
    validate_http_url(&pkg.url)?;
    let existing = cache_file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut offset = existing;
    if let Some(total) = (pkg.size_bytes > 0).then_some(pkg.size_bytes)
        && offset > total
    {
        let _ = fs::remove_file(cache_file);
        offset = 0;
    }
    if pkg.size_bytes > 0 && offset == pkg.size_bytes && offset > 0 {
        return Ok(());
    }
    let mut req = agent.get(&pkg.url).header("Accept-Encoding", "identity");
    if offset > 0 {
        req = req.header("Range", &format!("bytes={offset}-"));
    }
    let mut resp = req.call().map_err(|err| {
        CoreError::ProcessFailed(format!("SDK download failed for {}: {err}", pkg.name))
    })?;
    let status = resp.status().as_u16();
    if status == 416 && pkg.size_bytes > 0 && offset == pkg.size_bytes {
        return Ok(());
    }
    if status != 200 && status != 206 {
        return Err(CoreError::ProcessFailed(format!(
            "SDK download for {} returned HTTP {status}",
            pkg.name
        )));
    }
    // 服务端不支持 Range 时重新从头下载。
    if offset > 0 && status == 200 {
        offset = 0;
    }
    let total = pkg
        .size_bytes
        .max(resp.body().content_length().unwrap_or(0));
    let mut file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(cache_file)
        .map_err(|err| CoreError::Internal(format!("failed to open SDK download file: {err}")))?;
    if offset > 0 {
        file.seek(SeekFrom::Start(offset)).map_err(|err| {
            CoreError::Internal(format!("failed to seek SDK download file: {err}"))
        })?;
    } else {
        file.set_len(0).map_err(|err| {
            CoreError::Internal(format!("failed to truncate SDK download file: {err}"))
        })?;
    }
    let mut downloaded = offset;
    let mut reader = resp.body_mut().as_reader();
    let mut buf = [0u8; DOWNLOAD_CHUNK];
    let mut last_report = downloaded;
    loop {
        if cancelled() {
            return Err(cancelled_err());
        }
        let n = reader.read(&mut buf).map_err(|err| {
            CoreError::ProcessFailed(format!("SDK download read failed for {}: {err}", pkg.name))
        })?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|err| {
            CoreError::Internal(format!("failed to write SDK download cache: {err}"))
        })?;
        downloaded = downloaded.saturating_add(n as u64);
        if downloaded.saturating_sub(last_report) >= (DOWNLOAD_CHUNK as u64 * 4)
            || downloaded == total
        {
            last_report = downloaded;
            progress(SdkDownloadProgress {
                package_name: pkg.name.clone(),
                downloaded_bytes: downloaded,
                total_bytes: total,
                stage: SdkDownloadStage::Downloading,
                message: None,
            });
        }
    }
    file.flush()
        .map_err(|err| CoreError::Internal(format!("failed to flush SDK download: {err}")))?;
    progress(SdkDownloadProgress {
        package_name: pkg.name.clone(),
        downloaded_bytes: downloaded,
        total_bytes: total.max(downloaded),
        stage: SdkDownloadStage::Downloading,
        message: None,
    });
    Ok(())
}

fn verify_sha256(file: &Path, expected: &str) -> CoreResult<()> {
    let expected = expected.trim().to_ascii_lowercase();
    if expected.is_empty() {
        return Ok(());
    }
    let mut reader = fs::File::open(file)
        .map_err(|err| CoreError::Internal(format!("failed to open SDK archive: {err}")))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; DOWNLOAD_CHUNK];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|err| CoreError::Internal(format!("failed to hash SDK archive: {err}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    if actual != expected {
        return Err(CoreError::ProcessFailed(format!(
            "SDK archive SHA-256 mismatch: expected {expected}, got {actual}"
        )));
    }
    Ok(())
}

/// 跨平台安全解压（防 Zip Slip / 绝对路径 / 符号链接 / 压缩炸弹）。
///
/// 支持 `.zip` 以及 OpenHarmony 官方镜像的 `.tar.gz` 整包；整包内会查找当前平台
/// 的组件 `.zip` 并解压到目标版本目录。
pub fn safe_extract_archive(archive: &Path, target_dir: &Path) -> CoreResult<()> {
    fs::create_dir_all(target_dir).map_err(|err| {
        CoreError::Internal(format!(
            "failed to create SDK target dir {}: {err}",
            target_dir.display()
        ))
    })?;
    let lower = archive
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        return extract_tar_gz(archive, target_dir);
    }
    if lower.ends_with(".zip") {
        return extract_zip(archive, target_dir);
    }
    let mut magic = [0u8; 2];
    if let Ok(mut file) = fs::File::open(archive)
        && file.read_exact(&mut magic).is_ok()
        && magic == [0x1f, 0x8b]
    {
        return extract_tar_gz(archive, target_dir);
    }
    extract_zip(archive, target_dir)
}

fn extract_tar_gz(archive: &Path, target_dir: &Path) -> CoreResult<()> {
    let staging = target_dir.join(".sdk-tar-stage");
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(|err| {
            CoreError::Internal(format!(
                "failed to clean SDK staging dir {}: {err}",
                staging.display()
            ))
        })?;
    }
    fs::create_dir_all(&staging).map_err(|err| {
        CoreError::Internal(format!(
            "failed to create SDK staging dir {}: {err}",
            staging.display()
        ))
    })?;
    let result = extract_tar_gz_inner(archive, &staging, target_dir);
    let _ = fs::remove_dir_all(&staging);
    result
}

fn extract_tar_gz_inner(archive: &Path, staging: &Path, target_dir: &Path) -> CoreResult<()> {
    let file = fs::File::open(archive)
        .map_err(|err| CoreError::Internal(format!("failed to open tar archive: {err}")))?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut tar = tar::Archive::new(decoder);
    let entries = tar
        .entries()
        .map_err(|err| CoreError::InvalidInput(format!("invalid tar archive: {err}")))?;
    let mut total_written: u64 = 0;
    let mut count: usize = 0;
    for entry in entries {
        count += 1;
        if count > MAX_ARCHIVE_ENTRIES {
            return Err(CoreError::InvalidInput(format!(
                "SDK archive exceeds {MAX_ARCHIVE_ENTRIES} entries"
            )));
        }
        let mut entry = entry
            .map_err(|err| CoreError::InvalidInput(format!("tar entry {count} invalid: {err}")))?;
        let kind = entry.header().entry_type();
        if kind.is_symlink()
            || kind.is_hard_link()
            || kind.is_character_special()
            || kind.is_block_special()
            || kind.is_fifo()
        {
            return Err(CoreError::InvalidInput(
                "unsafe tar entry type rejected".into(),
            ));
        }
        let raw_path = entry
            .path()
            .map_err(|err| CoreError::InvalidInput(format!("tar entry path invalid: {err}")))?
            .into_owned();
        let Some(rel) = validate_archive_path(&raw_path)? else {
            continue;
        };
        let dest = staging.join(&rel);
        if kind.is_dir() {
            fs::create_dir_all(&dest).map_err(|err| {
                CoreError::Internal(format!("failed to create dir {}: {err}", dest.display()))
            })?;
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                CoreError::Internal(format!("failed to create dir {}: {err}", parent.display()))
            })?;
        }
        let mut out = fs::File::create(&dest).map_err(|err| {
            CoreError::Internal(format!("failed to create file {}: {err}", dest.display()))
        })?;
        let mut buf = [0u8; DOWNLOAD_CHUNK];
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|err| CoreError::ProcessFailed(format!("tar read failed: {err}")))?;
            if n == 0 {
                break;
            }
            total_written = total_written.saturating_add(n as u64);
            if total_written > MAX_EXTRACTED_BYTES {
                return Err(CoreError::InvalidInput(
                    "SDK archive extracted size exceeds limit".into(),
                ));
            }
            out.write_all(&buf[..n]).map_err(|err| {
                CoreError::Internal(format!("failed to write {}: {err}", dest.display()))
            })?;
        }
        set_unix_mode(&dest, entry.header().mode().ok());
    }

    let mut zips = Vec::new();
    collect_zip_files(staging, &mut zips)?;
    if zips.is_empty() {
        return Err(CoreError::InvalidInput(format!(
            "SDK archive {} contains no component zips",
            archive.display()
        )));
    }
    let chosen = select_os_zips(&zips);
    for zip in chosen {
        extract_zip(zip, target_dir)?;
    }
    Ok(())
}

fn collect_zip_files(dir: &Path, out: &mut Vec<PathBuf>) -> CoreResult<()> {
    let entries = fs::read_dir(dir).map_err(|err| {
        CoreError::Internal(format!("failed to read dir {}: {err}", dir.display()))
    })?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_zip_files(&path, out)?;
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            out.push(path);
        }
    }
    Ok(())
}

fn select_os_zips(zips: &[PathBuf]) -> Vec<&PathBuf> {
    let tags: &[&str] = if cfg!(target_os = "macos") {
        &["macos", "mac", "darwin", "osx"]
    } else if cfg!(target_os = "windows") {
        &["windows"]
    } else {
        &["linux"]
    };
    let matched: Vec<&PathBuf> = zips
        .iter()
        .filter(|path| {
            let lower = path.to_string_lossy().to_ascii_lowercase();
            lower
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|segment| tags.contains(&segment))
        })
        .collect();
    if matched.is_empty() {
        zips.iter().collect()
    } else {
        matched
    }
}

fn set_unix_mode(path: &Path, mode: Option<u32>) {
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o777));
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
}

fn extract_zip(archive: &Path, target_dir: &Path) -> CoreResult<()> {
    let file = fs::File::open(archive)
        .map_err(|err| CoreError::Internal(format!("failed to open zip archive: {err}")))?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|err| CoreError::InvalidInput(format!("invalid zip archive: {err}")))?;
    if zip.len() > MAX_ARCHIVE_ENTRIES {
        return Err(CoreError::InvalidInput(format!(
            "SDK archive exceeds {MAX_ARCHIVE_ENTRIES} entries"
        )));
    }
    let mut total_written: u64 = 0;
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|err| CoreError::InvalidInput(format!("zip entry {i} invalid: {err}")))?;
        let raw_name = entry.name().to_owned();
        let rel = validate_archive_entry(&raw_name)?;
        let dest = target_dir.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&dest).map_err(|err| {
                CoreError::Internal(format!("failed to create dir {}: {err}", dest.display()))
            })?;
            continue;
        }
        let mode = entry.unix_mode();
        if mode.is_some_and(|m| (m & 0o170000) == 0o120000) {
            return Err(CoreError::InvalidInput(format!(
                "unsafe symlink zip entry rejected: {raw_name}"
            )));
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                CoreError::Internal(format!("failed to create dir {}: {err}", parent.display()))
            })?;
        }
        let mut out = fs::File::create(&dest).map_err(|err| {
            CoreError::Internal(format!("failed to create file {}: {err}", dest.display()))
        })?;
        let mut buf = [0u8; DOWNLOAD_CHUNK];
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|err| CoreError::ProcessFailed(format!("zip read failed: {err}")))?;
            if n == 0 {
                break;
            }
            total_written = total_written.saturating_add(n as u64);
            if total_written > MAX_EXTRACTED_BYTES {
                let _ = fs::remove_file(&dest);
                return Err(CoreError::InvalidInput(
                    "SDK archive extracted size exceeds limit".into(),
                ));
            }
            out.write_all(&buf[..n]).map_err(|err| {
                CoreError::Internal(format!("failed to write {}: {err}", dest.display()))
            })?;
        }
        drop(out);
        set_unix_mode(&dest, mode);
    }
    Ok(())
}

/// 卸载指定 API 版本下的单个组件；`component` 为 `None` 时删除整个 API 版本目录。
pub fn uninstall_sdk_package(
    sdk_root: &Path,
    api_version: &str,
    component: Option<&str>,
) -> CoreResult<()> {
    let version_dir = safe_child(sdk_root, &normalize_api_version(api_version))?;
    if !version_dir.exists() {
        // 兼容 `<sdk>/default/openharmony/<API>` 等嵌套布局
        let mut alt = None;
        for nested in ["default/openharmony", "default", "openharmony", "hms"] {
            let candidate = sdk_root
                .join(nested)
                .join(normalize_api_version(api_version));
            if candidate.is_dir() {
                alt = Some(candidate);
                break;
            }
        }
        let Some(found) = alt else {
            return Err(CoreError::InvalidInput(format!(
                "SDK API version '{api_version}' is not installed under {}",
                sdk_root.display()
            )));
        };
        return uninstall_sdk_package_inner(&found, component, sdk_root);
    }
    uninstall_sdk_package_inner(&version_dir, component, sdk_root)
}

fn uninstall_sdk_package_inner(
    version_dir: &Path,
    component: Option<&str>,
    sdk_root: &Path,
) -> CoreResult<()> {
    let Some(component) = component else {
        fs::remove_dir_all(version_dir).map_err(|err| {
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
    let mut removed = false;
    if target.exists() {
        if target.is_dir() {
            fs::remove_dir_all(&target).map_err(|err| {
                CoreError::Internal(format!(
                    "failed to remove SDK component dir {}: {err}",
                    target.display()
                ))
            })?;
        } else {
            fs::remove_file(&target).map_err(|err| {
                CoreError::Internal(format!(
                    "failed to remove SDK component {}: {err}",
                    target.display()
                ))
            })?;
        }
        removed = true;
    }
    // 兼容从 SDK 根/嵌套布局安装的组件：查找同版本目录下的常见组件子目录
    let nested_roots = [
        sdk_root.join("default").join("openharmony"),
        sdk_root.join("openharmony"),
    ];
    for nested in nested_roots {
        let nested_version = nested.join(
            version_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default(),
        );
        let candidate = nested_version.join(kind.id());
        if candidate.exists() {
            if candidate.is_dir() {
                let _ = fs::remove_dir_all(&candidate);
            } else {
                let _ = fs::remove_file(&candidate);
            }
            removed = true;
        }
    }
    if !removed {
        return Err(CoreError::InvalidInput(format!(
            "SDK component '{}' is not installed in {}",
            kind.id(),
            version_dir.display()
        )));
    }
    // 如果版本目录已空，则顺带清理空目录。
    let _ = fs::remove_dir(version_dir);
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
        let progress_log = Mutex::new(Vec::new());
        let progress = |p: SdkDownloadProgress| progress_log.lock().unwrap().push(p.stage);
        let installed =
            install_packages(&root, &packages, Some(&mirror), None, &progress, &|| false).unwrap();
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].api_version, "API14");
        assert!(installed[0].components.contains(&SdkComponentKind::Ets));
        assert!(
            root.join("API14/ets/ets/build-tools/ets-loader/loader.js")
                .is_file()
        );
        let stages = progress_log.lock().unwrap().clone();
        assert!(stages.contains(&SdkDownloadStage::Downloading));
        assert!(stages.contains(&SdkDownloadStage::Verifying));
        assert!(stages.contains(&SdkDownloadStage::Extracting));
        assert!(stages.contains(&SdkDownloadStage::Completed));

        // Resume test: partial cache file should trigger Range request and succeed.
        let cache_dir = root.join(".sdk-downloads");
        fs::create_dir_all(&cache_dir).unwrap();
        let partial = &zip_bytes[..zip_bytes.len() / 2];
        fs::write(
            cache_dir.join(safe_cache_filename(&packages[0].name, &packages[0].version)),
            partial,
        )
        .unwrap();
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
        assert_eq!(packages.len(), 1);
        let pkg = &packages[0];
        assert_eq!(pkg.api_version, "API14");
        assert_eq!(pkg.component, SdkComponentKind::Bundle);
        assert_eq!(pkg.sha256, hash);
        assert_eq!(pkg.size_bytes as usize, tar_bytes.len());
        assert!(pkg.url.ends_with(&format!("/5.0.2-Release/{archive}")));

        let installed =
            install_packages(&root, &packages, Some(&base), None, &|_| {}, &|| false).unwrap();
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
