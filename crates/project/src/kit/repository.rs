//! Project-local OHPM repository enrollment. Preserve comments, unrelated
//! credentials, scope overrides, endpoint order and original file permissions.
use super::*;
use std::io::Write;

const DEFAULT: &str = "https://ohpm.openharmony.cn/ohpm/";
static PACKAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:@[A-Za-z0-9][\w.-]*/)?[A-Za-z0-9][\w.-]*$").unwrap());
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[~^]?[0-9]+(?:\.[0-9]+){2}(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$").unwrap()
});

pub(super) fn valid_dependency(name: &str, version: &str) -> bool {
    name.len() <= 214 && PACKAGE.is_match(name) && VERSION.is_match(version)
}

pub(super) fn check_url(value: &str) -> CoreResult<()> {
    let url = value
        .parse::<ureq::http::Uri>()
        .map_err(|_| invalid("Invalid OHPM repository"))?;
    if url.host().is_none()
        || value.len() > 2048
        || value.contains([',', '#', '?', '@', ';', '\\', '$'])
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
        || !(url.scheme_str() == Some("https")
            || url.scheme_str() == Some("http") && url.host() == Some("127.0.0.1"))
    {
        return Err(invalid("Expected an HTTPS registry without credentials"));
    }
    Ok(())
}

fn source(path: &Path) -> CoreResult<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => read(path).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(invalid(e)),
        _ => Err(invalid("Expected a regular project .ohpmrc")),
    }
}

pub(crate) fn repository(root: &Path, url: &str, confirm: bool) -> CoreResult<bool> {
    check_url(url)?;
    let url = url.trim_end_matches('/');
    let path = root.join(".ohpmrc");
    let original = source(&path)?;
    let text = original.as_deref().unwrap_or("");
    let mut next = String::new();
    let mut found = false;
    for line in text.split_inclusive('\n') {
        let config = line.split(['#', ';']).next().unwrap_or_default();
        if let Some((key, list)) = config.split_once('=')
            && key.trim() == "registry"
        {
            if found {
                return Err(invalid("Ambiguous .ohpmrc registry list"));
            }
            found = true;
            if list
                .split(',')
                .any(|item| item.trim().trim_end_matches('/') == url)
            {
                return Ok(true);
            }
            let end = config.trim_end().len();
            next.push_str(&line[..end]);
            if !list.trim().is_empty() {
                next.push(',');
            }
            next.push_str(url);
            next.push_str(&line[end..]);
        } else {
            next.push_str(line);
        }
    }
    if !found {
        if url == DEFAULT.trim_end_matches('/') {
            return Ok(true);
        }
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        if !next.is_empty() && !next.ends_with('\n') {
            next.push_str(newline);
        }
        next.push_str(&format!("registry={DEFAULT},{url}{newline}"));
    }
    if !confirm {
        return Ok(false);
    }
    let mut temp = tempfile::NamedTempFile::new_in(root).map_err(invalid)?;
    if original.is_some() {
        let permissions = fs::metadata(&path).map_err(invalid)?.permissions();
        temp.as_file()
            .set_permissions(permissions)
            .map_err(invalid)?;
    }
    temp.write_all(next.as_bytes()).map_err(invalid)?;
    temp.as_file().sync_all().map_err(invalid)?;
    if source(&path)? != original {
        return Err(invalid("Project .ohpmrc changed"));
    }
    if original.is_some() {
        temp.persist(&path).map_err(invalid)?;
    } else {
        temp.persist_noclobber(&path).map_err(invalid)?;
    }
    Ok(true)
}
