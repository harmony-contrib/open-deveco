//! Only the application can configure an origin. Network activity never uses
//! credentials from an index or follows a redirect to another host.
use super::*;
use ring::signature::{ED25519, UnparsedPublicKey};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};
use std::time::{Duration, Instant};
use ureq::{Agent, http::Uri};

pub(super) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

const MAX_URL_LEN: usize = 2048;

fn uri(url: &str) -> Result<Uri, String> {
    if url.len() > MAX_URL_LEN || url.contains(['#', '\\', '?', '@']) {
        return Err("Invalid marketplace URL".into());
    }
    let uri = url.parse::<Uri>().map_err(|_| "Invalid marketplace URL")?;
    let authority = uri.authority().ok_or("Invalid marketplace URL")?;
    if authority.host().is_empty()
        || (authority.as_str() != authority.host() && authority.port_u16().is_none_or(|p| p == 0))
    {
        return Err("Invalid marketplace URL".into());
    }
    if !(uri.scheme_str() == Some("https")
        || (uri.scheme_str() == Some("http") && uri.host() == Some("127.0.0.1")))
    {
        return Err("Use HTTPS or a loopback test server".into());
    }
    Ok(uri)
}

pub(super) fn validate(source: &MarketplaceSource) -> Result<Uri, MarketplaceSourceError> {
    if !valid_id(&source.id) {
        return Err(MarketplaceSourceError::InvalidId);
    }
    let index = uri(&source.index_url).map_err(|_| MarketplaceSourceError::InvalidUrl)?;
    // The detached signature must fit at the same origin with ".sig" appended.
    if index.path().is_empty()
        || index.path().ends_with('/')
        || source.index_url.len() > MAX_URL_LEN - ".sig".len()
    {
        return Err(MarketplaceSourceError::InvalidUrl);
    }
    hex::<32>(&source.public_key).map_err(|_| MarketplaceSourceError::InvalidKey)?;
    Ok(index)
}

pub(super) struct Client {
    agent: Agent,
    origin: Uri,
    deadline: Instant,
}

impl Client {
    pub(super) fn new(
        source: &MarketplaceSource,
        proxy: Option<&str>,
        deadline: Instant,
    ) -> Result<Self, String> {
        let origin = validate(source).map_err(|err| err.to_string())?;
        let mut config = Agent::config_builder()
            .max_redirects(0)
            .max_response_header_size(32 << 10)
            .timeout_connect(Some(Duration::from_secs(6)));
        if origin.host() == Some("127.0.0.1") {
            config = config.proxy(None);
        } else if let Some(proxy) = proxy.filter(|s| !s.trim().is_empty()) {
            config = config.proxy(Some(
                ureq::Proxy::new(proxy).map_err(|_| "Invalid HTTP proxy")?,
            ));
        }
        Ok(Self {
            agent: config.build().into(),
            origin,
            deadline,
        })
    }

    fn endpoint(&self, url: &str) -> Result<Uri, String> {
        let next = uri(url)?;
        if next.scheme() != self.origin.scheme() || next.authority() != self.origin.authority() {
            return Err("Marketplace download origin differs from the index".into());
        }
        Ok(next)
    }

    fn read(&self, url: &str, limit: u64) -> Result<Vec<u8>, String> {
        let budget = self
            .deadline
            .checked_duration_since(Instant::now())
            .ok_or("Marketplace timeout")?;
        let mut response = self
            .agent
            .get(self.endpoint(url)?)
            .header("Accept-Encoding", "identity")
            .config()
            .timeout_global(Some(budget.min(Duration::from_secs(20))))
            .build()
            .call()
            .map_err(|_| "Cannot reach the marketplace")?;
        if response.status().as_u16() != 200 || response.headers().contains_key("Content-Encoding")
        {
            return Err("Expected an uncompressed marketplace response".into());
        }
        let mut bytes = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Incomplete marketplace response")?;
        if bytes.len() as u64 > limit {
            return Err("Marketplace download exceeds its size limit".into());
        }
        Ok(bytes)
    }

    pub(super) fn index(&self, source: &MarketplaceSource) -> Result<Verified, String> {
        let bytes = self.read(&source.index_url, 2 << 20)?;
        let sig = self.read(&format!("{}.sig", source.index_url), 256)?;
        let sig = hex::<64>(
            std::str::from_utf8(&sig)
                .map_err(|_| "Invalid marketplace signature")?
                .trim(),
        )?;
        let key = hex::<32>(&source.public_key)?;
        UnparsedPublicKey::new(&ED25519, key)
            .verify(&bytes, &sig)
            .map_err(|_| "Invalid marketplace index signature")?;
        let index: Document = serde_json::from_slice(&bytes)
            .map_err(|e| format!("Invalid marketplace index: {e}"))?;
        let fingerprint = hash(&key);
        if index.schema_version != 1 || index.revision == 0 || index.releases.len() > 4096 {
            return Err("Unsupported marketplace schema, revision or index size".into());
        }
        let mut seen = BTreeSet::new();
        let mut packages = BTreeMap::<String, Vec<_>>::new();
        for release in index.releases {
            if !valid_id(&release.id)
                || release.name.trim().is_empty()
                || release.publisher.trim().is_empty()
                || release.category.trim().is_empty()
                || release.license.trim().is_empty()
                || release.key_sha256 != fingerprint
                || release.screenshots.len() > 8
                || release.permissions.len() > 256
                || release.name.len() > 128
                || release.description.len() > 16384
                || release.notes.len() > 16384
                || release.publisher.len() > 128
                || release.category.len() > 128
                || release.license.len() > 256
            {
                return Err(
                    "Invalid marketplace identity, release metadata or key fingerprint".into(),
                );
            }
            let version = Version::parse(&release.version).map_err(|e| e.to_string())?;
            if !seen.insert((release.id.clone(), version)) {
                return Err("Duplicate marketplace version".into());
            }
            VersionReq::parse(&release.api_version).map_err(|e| e.to_string())?;
            if let Some(v) = &release.ide_version {
                VersionReq::parse(v).map_err(|e| e.to_string())?;
            }
            self.endpoint(&release.url)?;
            hex::<32>(&release.sha256)?;
            for img in &release.screenshots {
                self.endpoint(&img.url)?;
                hex::<32>(&img.sha256)?;
            }
            packages
                .entry(release.id.clone())
                .or_default()
                .push(release);
        }
        for rows in packages.values_mut() {
            rows.sort_by_cached_key(|r| {
                std::cmp::Reverse(Version::parse(&r.version).expect("validated"))
            });
        }
        Ok(Verified {
            source: source.clone(),
            checkpoint: Checkpoint {
                revision: index.revision,
                digest: hash(&bytes),
            },
            packages,
        })
    }

    pub(super) fn image(&self, img: &MarketplaceImage) -> Result<Vec<u8>, String> {
        let data = self.read(&img.url, 2 << 20)?;
        if hash(&data) != img.sha256
            || !data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
            || data.len() < 24
        {
            return Err("Invalid marketplace image or SHA-256".into());
        }
        for dim in data[16..24].as_chunks::<4>().0 {
            let n = u32::from_be_bytes(*dim);
            if !(1..=4096).contains(&n) {
                return Err("Invalid marketplace image size".into());
            }
        }
        Ok(data)
    }

    pub(super) fn package(
        &self,
        source: &MarketplaceSource,
        row: &MarketplaceRelease,
    ) -> Result<Import, String> {
        let bytes = self.read(&row.url, 34 << 20)?;
        if hash(&bytes) != row.sha256 {
            return Err("Marketplace archive SHA-256 mismatch".into());
        }
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        unpack(bytes, temp.path())?;
        let dir = temp.path().canonicalize().map_err(|e| e.to_string())?;
        let package = Package::read(&dir)?;
        let m = &package.manifest;
        if m.id != row.id
            || m.name != row.name
            || m.version != row.version
            || m.api_version != row.api_version
            || m.permissions != row.permissions
            || m.host != row.host
        {
            return Err("Package identity or capabilities differ from the reviewed release".into());
        }
        let pin = Pin::read(hex::<32>(&source.public_key)?, &dir, &package)?;
        Ok(Import {
            source: source.index_url.clone().into(),
            package,
            pin: Some(pin),
        })
    }
}

fn unpack(bytes: Vec<u8>, root: &Path) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    if zip.len() > 512 {
        return Err("Too many marketplace package members".into());
    }
    let mut remaining = (32u64 << 20) + 256;
    for i in 0..zip.len() {
        let mut item = zip.by_index(i).map_err(|e| e.to_string())?;
        let path = item.enclosed_name().ok_or("Invalid ZIP member")?;
        let name = item.name().map_err(|e| e.to_string())?;
        if item.is_symlink()
            || item.encrypted()
            || name.contains([':', '\\'])
            || name
                .split('/')
                .any(|s| matches!(s, "." | "..") || s.ends_with([' ', '.']))
        {
            return Err("Invalid marketplace ZIP path or file type".into());
        }
        if item.is_dir() {
            continue;
        }
        if !item.is_file() || item.size() > remaining {
            return Err("Marketplace package size or type rejected".into());
        }
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("Invalid ZIP target")?)
            .map_err(|e| e.to_string())?;
        let mut out = std::fs::File::create_new(&path).map_err(|e| e.to_string())?;
        let n = std::io::copy(&mut item.by_ref().take(remaining + 1), &mut out)
            .map_err(|e| e.to_string())?;
        remaining = remaining
            .checked_sub(n)
            .ok_or("Unpacked marketplace package exceeds its size limit")?;
    }
    Ok(())
}
