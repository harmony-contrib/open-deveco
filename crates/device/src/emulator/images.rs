use super::*;
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::time::Duration;

const RELEASES: &str = "https://api.github.com/repos/harmony-contrib/ohos-qemu/releases?per_page=5";
const ASSETS: &str = "https://github.com/harmony-contrib/ohos-qemu/releases/download/";
const GIB: u64 = 1 << 30;

fn client(seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .build()
        .into()
}

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}
#[derive(serde::Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

fn asset(tag: &str, asset: Asset) -> Option<EmulatorImageInfo> {
    if tag.len() < 2 || !tag.starts_with('v') || !tag[1..].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let stem = asset.name.strip_suffix(".tar.gz")?;
    let arch = stem.strip_prefix("openharmony-qemu-")?.split('-').next()?;
    if !matches!(arch, "arm64" | "x86_64") {
        return None;
    }
    let kind = stem.strip_prefix(&format!("openharmony-qemu-{arch}-{arch}_virt-"))?;
    if !matches!(kind, "phone" | "2in1" | "tablet" | "foldable" | "wearable") {
        return None;
    }
    let hash = asset.digest.as_deref()?.strip_prefix("sha256:")?;
    if hash.len() != 64
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        || asset.size == 0
        || asset.size > 8 * GIB
        || asset.browser_download_url != format!("{ASSETS}{tag}/{}", asset.name)
    {
        return None;
    }
    Some(EmulatorImageInfo {
        id: format!("{tag}/{stem}"),
        version: tag.into(),
        api_version: None,
        arch: arch.into(),
        kind: kind.into(),
        bytes: asset.size,
        sha256: hash.to_ascii_lowercase(),
        url: asset.browser_download_url,
        installed: None,
        removable: false,
    })
}
// A verified, bundled catalog also supports hosts behind a shared GitHub API quota.
pub(super) fn bundled() -> CoreResult<Vec<EmulatorImageInfo>> {
    let release: Release = serde_json::from_str(include_str!("catalog.json")).map_err(failed)?;
    Ok(release
        .assets
        .into_iter()
        .filter_map(|a| asset(&release.tag_name, a))
        .collect())
}

pub(super) fn catalog() -> CoreResult<Vec<EmulatorImageInfo>> {
    let mut response = client(25)
        .get(RELEASES)
        .header("User-Agent", "Open-DevEco")
        .call()
        .map_err(failed)?;
    let releases: Vec<Release> =
        serde_json::from_reader(response.body_mut().with_config().limit(4 << 20).reader())
            .map_err(failed)?;
    let images: Vec<_> = releases
        .into_iter()
        .flat_map(|r| {
            r.assets
                .into_iter()
                .filter_map(move |a| asset(&r.tag_name, a))
        })
        .collect();
    if images.is_empty() {
        return Err(failed(
            "No compatible OpenHarmony releases with SHA-256 digests",
        ));
    }
    Ok(images)
}

pub(super) fn discover(scan: &mut EmulatorInventory) {
    let mut roots = vec![scan.directory.join("images")];
    if let Some(home) = dirs::home_dir() {
        roots.push(home.join(".ohos-qemu"));
    }
    if let Some(p) = std::env::var_os("OHOS_QEMU_PREFIX") {
        roots.push(p.into());
    }
    for root in roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        let mut paths = vec![root.clone()];
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && !p.is_symlink() {
                if entry.file_name().to_string_lossy().starts_with('v') {
                    if let Ok(sub) = fs::read_dir(&p) {
                        paths.extend(sub.flatten().map(|e| e.path()));
                    }
                } else {
                    paths.push(p);
                }
            }
        }
        for dir in paths {
            if !dir.join("manifest.json").is_file() {
                continue;
            }
            match local(&dir) {
                Ok(mut info) if !scan.images.iter().any(|i| i.installed == info.installed) => {
                    // The same release can exist under both the managed directory and a
                    // user prefix. Keep existing profiles bound to their original path.
                    info.removable &= scan.directory.join("images").join(&info.id) == dir;
                    if scan.images.iter().any(|i| i.id == info.id) {
                        info.id = format!(
                            "local:{:x}",
                            Sha256::digest(dir.as_os_str().as_encoded_bytes())
                        );
                    }
                    scan.images.push(info)
                }
                Ok(_) => (),
                Err(e) => scan.warnings.push(format!("{} · {e}", dir.display())),
            }
        }
    }
}
pub(super) fn local(dir: &Path) -> CoreResult<EmulatorImageInfo> {
    let doc: serde_json::Value = serde_json::from_reader(
        fs::File::open(dir.join("manifest.json"))
            .map_err(failed)?
            .take(1 << 20),
    )
    .map_err(failed)?;
    let arch = doc["guest_arch"].as_str().unwrap_or_default();
    let kernel = match arch {
        "arm64" => "Image",
        "x86_64" => "bzImage",
        _ => return Err(invalid("Unsupported QEMU architecture")),
    };
    let kind = doc["device_type"].as_str().unwrap_or("phone");
    let tag = dir
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .filter(|s| s.starts_with('v'))
        .unwrap_or("local");
    let mut bytes = 0;
    for name in [
        kernel,
        "ramdisk.img",
        "updater.img",
        "system.img",
        "vendor.img",
        "sys_prod.img",
        "chip_prod.img",
        "userdata.img",
    ] {
        let file = dir.join("images").join(name);
        if !file.is_file() || file.is_symlink() {
            return Err(invalid(format!("Missing image component {name}")));
        }
        bytes += file.metadata().map_err(failed)?.len();
    }
    Ok(EmulatorImageInfo {
        id: format!(
            "{tag}/{}",
            dir.file_name().unwrap_or_default().to_string_lossy()
        ),
        version: tag.into(),
        api_version: doc["api_version"]
            .as_u64()
            .and_then(|api| u32::try_from(api).ok())
            .or_else(|| doc["api_version"].as_str()?.parse().ok()),
        arch: arch.into(),
        kind: kind.into(),
        bytes,
        url: String::new(),
        sha256: String::new(),
        installed: Some(dir.to_owned()),
        removable: dir.join(".open-deveco-image").is_file(),
    })
}

fn check(cancel: &AtomicBool) -> CoreResult<()> {
    if cancel.load(Ordering::Acquire) {
        Err(failed("Download cancelled"))
    } else {
        Ok(())
    }
}

fn unpack(file: &Path, directory: &Path, cancel: &AtomicBool) -> CoreResult<()> {
    let source = fs::File::open(file).map_err(failed)?;
    let mut archive = tar::Archive::new(GzDecoder::new(source));
    let mut budget = 24 * GIB;
    for entry in archive.entries().map_err(failed)? {
        check(cancel)?;
        let mut entry = entry.map_err(failed)?;
        if !entry.header().entry_type().is_file() && !entry.header().entry_type().is_gnu_sparse() {
            continue;
        }
        let path = entry.path().map_err(failed)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // Use only known fixed filenames. Never unpack links or execute the bundled launcher.
        let dest = match name.as_ref() {
            "manifest.json" | "qemu_run.sh" => directory.join(name.as_ref()),
            "Image" | "bzImage" | "ramdisk.img" | "updater.img" | "system.img" | "vendor.img"
            | "sys_prod.img" | "chip_prod.img" | "userdata.img"
                if path.parent().is_some_and(|p| p.ends_with("images")) =>
            {
                directory.join("images").join(name.as_ref())
            }
            _ => continue,
        };
        budget = budget
            .checked_sub(entry.size())
            .ok_or_else(|| invalid("Image exceeds extraction limit"))?;
        fs::create_dir_all(dest.parent().unwrap()).map_err(failed)?;
        let mut out = fs::File::create_new(dest).map_err(failed)?;
        let mut block = vec![0_u8; 128 * 1024];
        loop {
            check(cancel)?;
            let n = entry.read(&mut block).map_err(failed)?;
            if n == 0 {
                break;
            }
            out.write_all(&block[..n]).map_err(failed)?;
        }
    }
    Ok(())
}

pub(super) fn download(
    root: &Path,
    image: &EmulatorImageInfo,
    cancel: &AtomicBool,
    progress: impl Fn(u64),
) -> CoreResult<()> {
    let cache = root.join("downloads");
    fs::create_dir_all(&cache).map_err(failed)?;
    let compressed = cache.join(format!("{}.part", image.sha256));
    if compressed.is_symlink() {
        return Err(invalid("Invalid download path"));
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&compressed)
        .map_err(failed)?;
    let mut received = file.metadata().map_err(failed)?.len();
    if received > image.bytes {
        file.set_len(0).map_err(failed)?;
        received = 0;
    }
    progress(received);
    check(cancel)?;
    let mut buffer = vec![0; 256 * 1024];
    let mut hash = Sha256::new();
    let mut response = None;
    if received < image.bytes {
        let mut request = client(3600)
            .get(&image.url)
            .header("User-Agent", "Open-DevEco")
            .header("Accept-Encoding", "identity");
        if received > 0 {
            request = request.header("Range", format!("bytes={received}-"));
        }
        let result = request.call().map_err(failed)?;
        if result.status().as_u16() == 206 {
            let range = format!("bytes {received}-{}/{}", image.bytes - 1, image.bytes);
            if result
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                != Some(&range)
            {
                return Err(failed("Invalid Content-Range"));
            }
        } else if result.status().as_u16() == 200 {
            file.set_len(0).map_err(failed)?;
            received = 0;
        } else {
            return Err(failed(result.status()));
        }
        response = Some(result);
    }
    loop {
        check(cancel)?;
        let n = file.read(&mut buffer).map_err(failed)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    if let Some(mut response) = response {
        let mut body = response.body_mut().as_reader();
        loop {
            check(cancel)?;
            let n = body.read(&mut buffer).map_err(failed)?;
            if n == 0 {
                break;
            }
            received += n as u64;
            if received > image.bytes {
                return Err(failed("Unexpected download size"));
            }
            file.write_all(&buffer[..n]).map_err(failed)?;
            hash.update(&buffer[..n]);
            progress(received);
        }
    }
    drop(file);
    if received != image.bytes {
        return Err(failed("Incomplete image download"));
    }
    if format!("{:x}", hash.finalize()) != image.sha256 {
        fs::remove_file(&compressed).map_err(failed)?;
        return Err(failed("SHA-256 mismatch"));
    }
    let dest = root.join("images").join(&image.id);
    let parent = dest.parent().unwrap();
    fs::create_dir_all(parent).map_err(failed)?;
    let stage = tempfile::tempdir_in(parent).map_err(failed)?;
    unpack(&compressed, stage.path(), cancel)?;
    let info = local(stage.path())?;
    if info.arch != image.arch || info.kind != image.kind {
        return Err(invalid("Incorrect image manifest"));
    }
    check(cancel)?;
    fs::write(stage.path().join(".open-deveco-image"), &image.sha256).map_err(failed)?;
    fs::rename(stage.path(), &dest).map_err(failed)?;
    fs::remove_file(&compressed).map_err(failed)
}
