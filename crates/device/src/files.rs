//! Device File Browser. Remote shell paths and HDC transfer arguments are
//! different protocols. Never interpolate a path as a command or a glob.
use crate::{debug::device, hdc};
use open_deveco_core::{
    CoreError, CoreResult, DeviceFileEntry as Entry, DeviceFilePreview as Preview,
    ToolchainSettings as Settings,
};
use std::{io::Cursor, path::Path};

const MAX_PREVIEW: u64 = 8 * 1024 * 1024;

fn invalid(message: &str) -> CoreError {
    CoreError::InvalidInput(message.into())
}
fn failed(e: impl ToString) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}

fn validate(path: &str, root: bool) -> CoreResult<()> {
    if root && path == "/" {
        return Ok(());
    }
    if !path.starts_with('/')
        || path.contains(char::is_control)
        || path[1..].split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return Err(invalid(
            "Expected an absolute device path without traversal",
        ));
    }
    Ok(())
}

fn quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

fn shell(tc: &Settings, id: &str, command: String) -> CoreResult<String> {
    device(id)?;
    // HDC versions that only expose the transport status can report a
    // successful shell invocation even when the remote command failed.
    let script = format!("{command} && echo __ode_success");
    let output = hdc::exec_hdc_shell(&hdc::resolve_hdc(tc)?, id, &[&script], false)?;
    output
        .trim_end()
        .strip_suffix("__ode_success")
        .map(str::to_owned)
        .ok_or_else(|| failed(output.trim()))
}

pub(super) fn list(tc: &Settings, id: &str, path: &str) -> CoreResult<Vec<Entry>> {
    validate(path, true)?;
    parse_listing(path, &shell(tc, id, format!("ls -la {}", quote(path)))?)
}

fn parse_listing(parent: &str, out: &str) -> CoreResult<Vec<Entry>> {
    let mut result = Vec::new();
    for raw in out.lines() {
        let mut line = raw.trim_start();
        if line.is_empty() || line.starts_with("total ") {
            continue;
        }
        let mut field = || {
            let (token, tail) = line.trim_start().split_once(char::is_whitespace)?;
            // Only consume the separator after the last column. Any
            // remaining spaces belong to the filename.
            line = tail;
            Some(token)
        };
        // Toybox uses YYYY-MM-DD HH:MM. BusyBox also supports Mon DD HH:MM|YYYY.
        let bad = || failed(format!("Unrecognized ls output: {raw}"));
        let permissions = field().ok_or_else(bad)?;
        if permissions.len() < 10 {
            return Err(bad());
        }
        let _links = field().ok_or_else(bad)?;
        let _user = field().ok_or_else(bad)?;
        let _group = field().ok_or_else(bad)?;
        let length = field().ok_or_else(bad)?;
        let size = if length.ends_with(',') {
            field().ok_or_else(bad)?;
            0
        } else {
            length.parse().map_err(|_| bad())?
        };
        let date = field().ok_or_else(bad)?;
        let time = field().ok_or_else(bad)?;
        let modified = if date.contains('-') {
            format!("{date} {time}")
        } else {
            format!("{date} {time} {}", field().ok_or_else(bad)?)
        };
        let name = if permissions.starts_with('l') {
            line.split_once(" -> ").map_or(line, |x| x.0)
        } else {
            line
        };
        if matches!(name, "." | "..") {
            continue;
        }
        if name.is_empty() || name.contains('/') || name.contains(char::is_control) {
            return Err(bad());
        }
        result.push(Entry {
            name: name.into(),
            path: format!("{}/{name}", parent.trim_end_matches('/')),
            is_dir: permissions.starts_with('d'),
            size,
            modified,
            permissions: permissions.into(),
        });
    }
    result.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
    Ok(result)
}

pub(super) fn mkdir(tc: &Settings, id: &str, path: &str) -> CoreResult<()> {
    validate(path, false)?;
    shell(tc, id, format!("mkdir {}", quote(path))).map(drop)
}

pub(super) fn delete(tc: &Settings, id: &str, path: &str) -> CoreResult<()> {
    validate(path, false)?;
    let p = quote(path);
    // Only remove single files or empty directories, never follow links recursively.
    shell(
        tc,
        id,
        format!("if [ -d {p} ] && [ ! -L {p} ]; then rmdir {p}; else rm {p}; fi"),
    )
    .map(drop)
}

fn transfer(tc: &Settings, id: &str, local: &Path, remote: &str, upload: bool) -> CoreResult<()> {
    device(id)?;
    validate(remote, false)?;
    let path = local
        .to_str()
        .filter(|s| local.is_absolute() && !s.contains(char::is_control))
        .ok_or_else(|| invalid("Invalid local path"))?;
    let args = if upload {
        ["file", "send", path, remote]
    } else {
        ["file", "recv", remote, path]
    };
    hdc::exec_hdc_raw(&hdc::resolve_hdc(tc)?, id, &args).map(drop)
}

pub(super) fn push(tc: &Settings, id: &str, local: &Path, remote: &str) -> CoreResult<()> {
    if !local.is_file() {
        return Err(invalid("Expected a local file"));
    }
    validate(remote, false)?;
    let p = quote(remote);
    // Never silently replace an existing file, directory or symbolic link.
    shell(
        tc,
        id,
        format!("[ ! -e {p} ] && [ ! -L {p} ] || {{ echo 'Destination already exists'; exit 1; }}"),
    )?;
    transfer(tc, id, local, remote, true)
}

pub(super) fn pull(tc: &Settings, id: &str, remote: &str, local: &Path) -> CoreResult<()> {
    let parent = local
        .parent()
        .ok_or_else(|| invalid("Invalid destination"))?;
    let tmp = tempfile::tempdir_in(parent).map_err(failed)?;
    let path = tmp.path().join("download");
    transfer(tc, id, &path, remote, false)?;
    if !path.symlink_metadata().map_err(failed)?.is_file() {
        return Err(invalid("Expected a device file"));
    }
    std::fs::rename(path, local).map_err(failed)
}

pub(super) fn preview(tc: &Settings, id: &str, remote: &str) -> CoreResult<Preview> {
    validate(remote, false)?;
    let p = quote(remote);
    let count = shell(
        tc,
        id,
        format!("[ -f {p} ] && [ ! -L {p} ] && stat -c %s {p}"),
    )?;
    if count.trim().parse::<u64>().map_err(failed)? > MAX_PREVIEW {
        return Err(invalid("Preview limited to 8 MiB"));
    }
    let dir = tempfile::tempdir().map_err(failed)?;
    let local = dir.path().join("preview");
    transfer(tc, id, &local, remote, false)?;
    let metadata = local.symlink_metadata().map_err(failed)?;
    if !metadata.is_file() {
        return Err(invalid("Expected a device file"));
    }
    if metadata.len() > MAX_PREVIEW {
        return Err(invalid("Preview limited to 8 MiB"));
    }
    let bytes = std::fs::read(local).map_err(failed)?;
    if let Ok(format) = image::guess_format(&bytes) {
        let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        let image = reader.decode().map_err(failed)?.thumbnail(1200, 1000);
        let mut png = Cursor::new(Vec::new());
        image
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(failed)?;
        Ok(Preview::Png(png.into_inner()))
    } else {
        String::from_utf8(bytes)
            .ok()
            .filter(|s| !s.contains('\0'))
            .map(Preview::Text)
            .ok_or_else(|| invalid("Unsupported file preview"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_toybox_and_busybox_without_splitting_names() {
        let rows=parse_listing("/", "total 24\r\ndrwxr-xr-x 2 root root 4096 2025-10-01 13:42 .\n-rw-r--r-- 1 shell shell 42 2025-10-02 11:02 My File.txt\nlrwxrwxrwx 1 root root 5 Apr  2 2025 link -> /sdcard\ndrwxr-xr-x 2 root shell 42 Apr  2 18:31 data").unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows[0].is_dir);
        assert_eq!(rows[0].modified, "Apr 2 18:31");
        assert_eq!(rows[1].path, "/My File.txt");
        assert_eq!(rows[1].size, 42);
        assert_eq!(rows[2].name, "link");
        assert!(parse_listing("/data", "ls: Permission denied").is_err());
        let names = parse_listing("/data", "-rw-r--r--  1  u g 1 2026-01-23 01:02   file").unwrap();
        assert_eq!(names[0].path, "/data/  file");
    }
    #[test]
    fn rejects_root_mutations_and_quotes_shell_metacharacters() {
        for s in [
            "",
            "/",
            "relative",
            "/../app",
            "/data//tmp",
            "/foo/.",
            "/a\nb",
        ] {
            assert!(validate(s, false).is_err());
        }
        assert_eq!(quote("/a'b; $(echo 1)"), "'/a'\\''b; $(echo 1)'");
    }
}
