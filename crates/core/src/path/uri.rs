use super::{drive, windows_path};
use std::{
    fmt::Write,
    path::{Path, PathBuf},
};

/// Encode a local path without dereferencing symlinks or changing document IDs.
pub fn path_to_file_uri(path: &Path) -> String {
    let windows = path.to_str().and_then(windows_path);
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let bytes = if let Some(path) = &windows {
        path.as_bytes()
    } else {
        absolute.as_os_str().as_encoded_bytes()
    };
    let mut out = if windows.is_some() && bytes.starts_with(b"//") {
        String::from("file:")
    } else if bytes.starts_with(b"/") {
        String::from("file://")
    } else {
        String::from("file:///")
    };
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/' | b':') {
            out.push(byte as char);
        } else {
            write!(out, "%{byte:02X}").expect("write to string");
        }
    }
    out
}

/// Parse local, localhost, drive and UNC file references. Reject malformed
/// escapes and encoded separators rather than introducing new components.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let (scheme, rest) = uri.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let rest = rest.split(['?', '#']).next()?;
    let (server, path) = match rest.strip_prefix("//") {
        Some(raw) => raw.split_at(raw.find('/')?),
        None if rest.starts_with('/') => ("", rest),
        None => return None,
    };
    let remote = !server.is_empty() && !server.eq_ignore_ascii_case("localhost");
    if remote && (server.contains(['\\', '@', ':', '%', '\0']) || matches!(server, "." | "..")) {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut iter = path.bytes();
    while let Some(b) = iter.next() {
        let c = if b == b'%' {
            let hi = (iter.next()? as char).to_digit(16)?;
            let lo = (iter.next()? as char).to_digit(16)?;
            let decoded = (hi * 16 + lo) as u8;
            if decoded == b'/' || (cfg!(windows) && decoded == b'\\') {
                return None;
            }
            decoded
        } else {
            b
        };
        if c == 0 {
            return None;
        }
        bytes.push(c);
    }
    if remote {
        return Some(
            format!(
                r"\\{server}{}",
                std::str::from_utf8(&bytes).ok()?.replace('/', "\\")
            )
            .into(),
        );
    }
    if let Ok(decoded) = std::str::from_utf8(&bytes)
        && let Some(s) = decoded.strip_prefix('/')
        && drive(s)
        && s[2..].starts_with('/')
    {
        return Some(windows_path(s)?.replace('/', "\\").into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(std::ffi::OsString::from_vec(bytes).into())
    }
    #[cfg(not(unix))]
    String::from_utf8(bytes).ok().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drive_unc_and_unicode_round_trip() {
        for (input, uri, decoded) in [
            (
                r"\\?\d:\项目\Hello #%.ets",
                "file:///D:/%E9%A1%B9%E7%9B%AE/Hello%20%23%25.ets",
                r"D:\项目\Hello #%.ets",
            ),
            (
                r"\\?\UNC\server\demo\test file",
                "file://server/demo/test%20file",
                r"\\server\demo\test file",
            ),
        ] {
            assert_eq!(path_to_file_uri(Path::new(input)), uri);
            assert_eq!(file_uri_to_path(uri).as_deref(), Some(Path::new(decoded)));
        }
        assert_eq!(
            file_uri_to_path("file://localhost/src/%2520?x#y"),
            Some("/src/%20".into())
        );
        for uri in [
            "untitled:temp",
            "file:///bad%2fpart",
            "file:///bad%",
            "file:///a%00",
            "file://user@remote/a",
        ] {
            assert!(file_uri_to_path(uri).is_none());
        }
    }
}
