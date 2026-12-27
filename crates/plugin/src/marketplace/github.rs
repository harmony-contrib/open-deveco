//! Unverified GitHub repository, tag/branch, and release archive installation.
use std::time::{Duration, Instant};

use open_deveco_core::plugin::marketplace::{
    GITHUB_SOURCE_ID, MarketplaceSource, MarketplaceSourceKind, MarketplaceTrustTier,
};

use super::Tracked;
use super::fetch::{
    MAX_ARCHIVE_BYTES, RedirectPolicy, fetch_bytes, is_allowed_github_host, is_loopback_host,
    parse_safe_uri,
};
use crate::PluginHost;
use crate::package::{Package, resolve_unpacked_root, unpack_archive};
use crate::source::Import;

/// Normalize a GitHub repo, `/tree/<ref>`, or release `.tar.gz`/`.zip` URL to an archive URL.
/// Returns `(normalized_url, is_loopback)`.
pub(super) fn normalize_github_url(raw: &str) -> Result<(String, bool), String> {
    let uri = parse_safe_uri(raw)?;
    let host = uri
        .host()
        .ok_or_else(|| "GitHub URL is missing a host".to_owned())?
        .to_ascii_lowercase();
    let loopback = uri.scheme_str() == Some("http") && is_loopback_host(&host);
    if !loopback && uri.scheme_str() != Some("https") {
        return Err("GitHub archive URL must use HTTPS".into());
    }
    if !loopback && is_loopback_host(&host) {
        return Err("GitHub URL cannot use loopback host over HTTPS".into());
    }
    if !loopback && !is_allowed_github_host(&host) {
        return Err("URL must point to github.com or GitHub release storage".into());
    }
    let path = uri.path();
    if path.contains("..") || path.contains('\\') {
        return Err("Invalid path segment in GitHub URL".into());
    }
    let trimmed_path = path.trim_matches('/');
    let segments: Vec<&str> = trimmed_path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();

    if trimmed_path.ends_with(".tar.gz")
        || trimmed_path.ends_with(".tgz")
        || trimmed_path.ends_with(".zip")
    {
        return Ok((uri.to_string(), loopback));
    }

    if host == "github.com" || host == "www.github.com" || loopback {
        let canonical_host = if host == "www.github.com" {
            "github.com".to_owned()
        } else {
            uri.authority()
                .map(|a| a.as_str().to_owned())
                .unwrap_or(host)
        };
        let scheme = uri.scheme_str().unwrap_or("https");
        if segments.len() == 2 {
            let owner = segments[0];
            let repo = segments[1].trim_end_matches(".git");
            if owner.is_empty() || repo.is_empty() {
                return Err("Expected https://github.com/<owner>/<repo>".into());
            }
            return Ok((
                format!("{scheme}://{canonical_host}/{owner}/{repo}/archive/HEAD.tar.gz"),
                loopback,
            ));
        }
        if segments.len() >= 4 && segments[2] == "tree" {
            let owner = segments[0];
            let repo = segments[1].trim_end_matches(".git");
            let git_ref = segments[3..].join("/");
            return Ok((
                format!("{scheme}://{canonical_host}/{owner}/{repo}/archive/{git_ref}.tar.gz"),
                loopback,
            ));
        }
    }

    Err("Enter a GitHub repository URL or a direct .tar.gz / .zip archive URL".into())
}

pub(super) fn install_from_github(
    host: &PluginHost,
    raw_url: &str,
    proxy: Option<&str>,
) -> Result<(), String> {
    if host.market_settings().offline {
        return Err("Marketplace is offline".into());
    }
    let (url, allow_loopback) = normalize_github_url(raw_url)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let archive_bytes = fetch_bytes(
        &url,
        proxy,
        deadline,
        MAX_ARCHIVE_BYTES,
        &RedirectPolicy::GitHubArchive { allow_loopback },
        "application/gzip, application/x-gzip, application/zip, application/octet-stream",
    )?;
    let unpack_dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    unpack_archive(archive_bytes, unpack_dir.path(), 0)?;
    let root = resolve_unpacked_root(unpack_dir.path())?;
    let package = Package::read(&root)?;
    let id = package.manifest.id.clone();
    let version = package.manifest.version.clone();
    if host.sources.reserved(&id) {
        return Err("Extension ID is reserved by a local trusted source".into());
    }

    let import = Import {
        source: url.clone().into(),
        package,
        pin: None,
    };

    host.update(|state| {
        if state.builtins.contains_key(&id) {
            return Err("Cannot replace a built-in extension".into());
        }
        if let Some(old) = state.index.records.get(&id) {
            let tracked = old
                .market
                .as_ref()
                .ok_or("Cannot replace a local dev extension")?;
            if tracked.kind != MarketplaceSourceKind::GitHubArchive {
                return Err(
                    "Plugin ID is already installed from another marketplace source".into(),
                );
            }
        }
        let replace = state.entries.contains_key(&id).then_some(id.as_str());
        host.import(state, import, replace)?;
        state.index.records.get_mut(&id).unwrap().market = Some(Tracked {
            source: MarketplaceSource {
                id: GITHUB_SOURCE_ID.into(),
                index_url: url,
                public_key: String::new(),
            },
            kind: MarketplaceSourceKind::GitHubArchive,
            trust_tier: MarketplaceTrustTier::GitHubArchive,
            version: Some(version),
            yanked: false,
            previous: None,
        });
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_github_repos_branches_and_archives() {
        assert_eq!(
            normalize_github_url("https://github.com/zed-extensions/toml").unwrap(),
            (
                "https://github.com/zed-extensions/toml/archive/HEAD.tar.gz".into(),
                false
            )
        );
        assert_eq!(
            normalize_github_url("https://github.com/zed-extensions/toml.git").unwrap(),
            (
                "https://github.com/zed-extensions/toml/archive/HEAD.tar.gz".into(),
                false
            )
        );
        assert_eq!(
            normalize_github_url("https://github.com/zed-extensions/toml/tree/release/v1").unwrap(),
            (
                "https://github.com/zed-extensions/toml/archive/release/v1.tar.gz".into(),
                false
            )
        );
        assert_eq!(
            normalize_github_url(
                "https://github.com/owner/repo/releases/download/v1.0.0/ext.tar.gz"
            )
            .unwrap(),
            (
                "https://github.com/owner/repo/releases/download/v1.0.0/ext.tar.gz".into(),
                false
            )
        );
        assert!(normalize_github_url("https://evil.example.com/owner/repo").is_err());
        assert!(normalize_github_url("https://evil-bucket.s3.amazonaws.com/ext.tar.gz").is_err());
        assert!(normalize_github_url("https://storage.googleapis.com/bucket/ext.tar.gz").is_err());
        assert!(normalize_github_url("http://github.com/owner/repo").is_err());
    }
}
