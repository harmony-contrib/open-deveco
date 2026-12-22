//! Each handle is bound to one debuggable bundle and one selected HDC target.
//! HDC's -b changes the working directory. Keep paths inside it independently.
use super::*;
use crate::inspection::{Access, DIRECT_PATH};
use open_deveco_core::{DEBUG_FILES_ROOT as ROOT, DebugFiles, TaskContext};
use sha2::{Digest, Sha256};
use std::{fs, sync::Arc};

#[cfg(test)]
mod tests;

pub(crate) fn connect(
    tc: Settings,
    id: &str,
    bundle: &str,
    task: &TaskContext,
) -> CoreResult<Arc<dyn DebugFiles>> {
    task.check()?;
    let browser = Browser {
        access: Access::checked(tc, id, bundle)?,
        task: task.clone(),
    };
    browser.command(&format!(
        "{} && [ -d {} ]",
        direct(&quote(&ROOT[1..])),
        quote(&ROOT[1..])
    ))?;
    Ok(Arc::new(browser))
}

struct Browser {
    access: Access,
    task: TaskContext,
}

fn relative(path: &str, root_ok: bool) -> CoreResult<&str> {
    validate(path, false)?;
    if path.len() > 1024
        || path.contains('\\')
        || !(root_ok && path == ROOT || path.strip_prefix(ROOT).is_some_and(|p| p.starts_with('/')))
    {
        return Err(invalid("Path is outside the application file browser"));
    }
    Ok(&path[1..])
}

// Arguments here are shell-quoted, relative paths. Verify the complete
// physical path to catch links in intermediate directories too.
fn direct(p: &str) -> String {
    format!("ode_direct {p}")
}

fn parent_of(path: &str) -> CoreResult<String> {
    let path = relative(path, false)?;
    Ok(quote(
        path.rsplit_once('/')
            .ok_or_else(|| invalid("Missing parent"))?
            .0,
    ))
}

fn unused(p: &str) -> String {
    format!("[ ! -e {p} ] && [ ! -L {p} ]")
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn hash_guard(path: &str, hash: &str) -> CoreResult<String> {
    if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(invalid("Invalid file version"));
    }
    Ok(format!(
        r#"[ "$(sha256sum {path} | cut -d' ' -f1)" = "{hash}" ]"#
    ))
}

fn local_hash(path: &Path) -> CoreResult<String> {
    let mut input = fs::File::open(path).map_err(failed)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut input, &mut hash).map_err(failed)?;
    Ok(format!("{:x}", hash.finalize()))
}

// Some production -b mounts allow writes but deny rename. On those
// mounts pin the checked file descriptor, verify a private backup and
// restore on failure. A failed restore leaves the backup for recovery.
// Other mounts retain atomic replacement via the same-directory copy.
const REPLACE: &str = r#"ode_hash() { [ "$(sha256sum "$1" | cut -d' ' -f1)" = "$2" ]; }
ode_replace() (
    if [ -r data/storage/el2 ]; then
        cat "$3" > "$2" && ode_hash "$2" "$5" &&
        ode_direct "$1" && ode_hash "$1" "$4" && mv -f "$2" "$1"
    else
        (
            fd=/proc/self/fd/7
            ode_direct "$1" && [ "$(stat -Lc %h "$fd")" = 1 ] &&
            [ "$(stat -Lc %d:%i "$fd")" = "$(stat -c %d:%i "$1")" ] &&
            ode_hash "$fd" "$4" && ode_hash "$2" "$4" &&
            (set -C && : > "$2.keep") || exit 1
            if dd if="$3" of="$fd" conv=fsync status=none && ode_hash "$fd" "$5"; then
                rm "$2.keep"
            else
                if dd if="$2" of="$fd" conv=fsync status=none && ode_hash "$fd" "$4"; then
                    rm "$2.keep"
                else
                    echo "Restore failed. Original saved at $2"
                fi
                exit 1
            fi
        ) 7<"$1"
    fi
);"#;

impl Browser {
    fn command(&self, command: &str) -> CoreResult<String> {
        self.task.check()?;
        self.execute(command)
    }

    fn execute(&self, command: &str) -> CoreResult<String> {
        // Some transports don't forward the remote exit status.
        let raw = self.access.file_command(&format!(
            "{DIRECT_PATH} ( {command} ) && echo __ode_success"
        ))?;
        raw.trim_end().strip_suffix("__ode_success")
            .map(str::to_owned)
            .ok_or_else(|| failed(if raw.trim().is_empty() {
                "Sandbox operation failed. Check the debug application, path and device permissions."
            } else {
                raw.trim()
            }))
    }

    fn stamp(&self, remote: &str) -> CoreResult<(u64, String)> {
        let p = quote(remote);
        let value = self.command(&format!(
            "{} && [ -f {p} ] && stat -c '%s:%i:%y' {p}",
            direct(&p)
        ))?;
        let size = value
            .split_once(':')
            .and_then(|(len, _)| len.parse().ok())
            .ok_or_else(|| invalid("Missing regular sandbox file"))?;
        Ok((size, value))
    }

    fn read(&self, path: &str, local: &Path, limit: u64) -> CoreResult<()> {
        let remote = relative(path, false)?;
        let before = self.stamp(remote)?;
        if before.0 > limit {
            return Err(invalid("Preview limited to 8 MiB"));
        }
        self.task.check()?;
        self.access.transfer(remote, local, false)?;
        let meta = local.symlink_metadata().map_err(failed)?;
        if !meta.is_file() || meta.len() != before.0 || self.stamp(remote)? != before {
            return Err(invalid(
                "Incomplete or changed application file. Refresh before downloading.",
            ));
        }
        Ok(())
    }

    fn pull(&self, path: &str, local: &Path) -> CoreResult<()> {
        let parent = local
            .parent()
            .ok_or_else(|| invalid("Missing download directory"))?;
        let dir = tempfile::tempdir_in(parent).map_err(failed)?;
        let tmp = dir.path().join("download");
        self.read(path, &tmp, u64::MAX)?;
        fs::rename(tmp, local).map_err(failed)
    }

    fn put(&self, local: &Path, path: &str, expected: Option<&str>) -> CoreResult<()> {
        let p = quote(relative(path, false)?);
        let parent = parent_of(path)?;
        let guard = match expected {
            Some(old) => format!("{} && [ -f {p} ] && {}", direct(&p), hash_guard(&p, old)?),
            None => unused(&p),
        };
        // Fail before sending any bytes if this is not the confirmed version.
        let check = format!("{} && [ -d {parent} ] && {guard}", direct(&parent));
        self.command(&check)
            .map_err(|e| failed(format!("Refresh the destination before saving. {e}")))?;
        let after = local_hash(local)?;
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let incoming = format!("{}/.ode-{nonce}", &ROOT[1..]);
        let temp = format!("{parent}/.ode-{nonce}.tmp");
        let staging = quote(&incoming);
        self.command(&format!("{} && {}", unused(&staging), unused(&temp)))?;
        let replace = if let Some(old) = expected {
            let commit = format!(
                "{check} && {} && cp -p {p} {temp} && {} && {} && {guard} && \
                 ode_replace {p} {temp} {staging} {old} {after}",
                unused(&temp),
                direct(&temp),
                hash_guard(&temp, old)?
            );
            if path.contains("/preferences/") {
                let lock = format!("{p}.lock");
                format!(
                    "if [ -e {lock} ]; then {} && [ -f {lock} ] && ( flock -n 8 && {commit} ) 8<{lock}; else {commit}; fi",
                    direct(&lock)
                )
            } else {
                commit
            }
        } else {
            format!(
                "{check} && if [ -r data/storage/el2 ]; then mv -n {staging} {p} && {}; \
                 else (set -C && cat {staging} > {p}); fi",
                unused(&staging)
            )
        };
        self.task.check()?;
        let result = self.access.transfer(&incoming, local, true).and_then(|_| {
            self.command(&format!(
                "{REPLACE} {} && [ -f {staging} ] && {} && ( {replace} ) && {} && {}",
                direct(&staging),
                hash_guard(&staging, &after)?,
                direct(&p),
                hash_guard(&p, &after)?
            ))
        });
        // The unique staging names must still be cleaned up after cancellation.
        let cleanup = self.execute(&format!(
            "{} && rm -f {staging} && {} && if [ ! -e {temp}.keep ]; then rm -f {temp}; fi",
            direct(&quote(&ROOT[1..])),
            direct(&parent)
        ));
        match (result, cleanup) {
            (Ok(_), Ok(_)) => Ok(()),
            (Err(e), Ok(_)) => Err(e),
            (Ok(_), Err(e)) => Err(failed(format!("File saved but cleanup failed: {e}"))),
            (Err(e), Err(c)) => Err(failed(format!("{e}. Cleanup failed: {c}"))),
        }
    }

    fn delete_tree(&self, path: &str) -> CoreResult<()> {
        // Validate the entire selection before the first mutation. A directory
        // gaining a new child during deletion fails at rmdir instead of losing it.
        let mut nodes = vec![(path.to_owned(), true)];
        let mut pos = 0;
        while pos < nodes.len() {
            if nodes[pos].1 {
                for entry in self.list(&nodes[pos].0)? {
                    if !entry.is_dir && !entry.permissions.starts_with('-') {
                        return Err(invalid(
                            "A link or special file prevents recursive deletion",
                        ));
                    }
                    relative(&entry.path, false)?;
                    if nodes.len() >= 4096 {
                        return Err(invalid("Select fewer than 4096 entries at a time"));
                    }
                    nodes.push((entry.path, entry.is_dir));
                }
            }
            pos += 1;
        }
        for (path, is_dir) in nodes.into_iter().rev() {
            let p = quote(relative(&path, false)?);
            let action = if is_dir { "rmdir" } else { "rm" };
            self.command(&format!("{} && {action} {p}", direct(&p)))?;
        }
        Ok(())
    }
}

impl DebugFiles for Browser {
    fn list(&self, dir: &str) -> CoreResult<Vec<Entry>> {
        let p = quote(relative(dir, true)?);
        parse_listing(
            dir,
            &self.command(&format!("{} && [ -d {p} ] && ls -lA {p}", direct(&p)))?,
        )
    }
    fn mkdir(&self, path: &str) -> CoreResult<()> {
        let p = quote(relative(path, false)?);
        self.command(&format!("{} && mkdir {p}", direct(&parent_of(path)?)))
            .map(drop)
    }
    fn preview(&self, path: &str) -> CoreResult<Preview> {
        let tmp = tempfile::tempdir().map_err(failed)?;
        let target = tmp.path().join("preview");
        self.read(path, &target, MAX_PREVIEW)?;
        decode_preview(fs::read(target).map_err(failed)?)
    }
    fn download(&self, path: &str, local: &Path, directory: bool) -> CoreResult<()> {
        self.task.check()?;
        relative(path, false)?;
        if directory {
            pull_dir_with(path, local, &mut |p| self.list(p), &mut |r, l| {
                self.pull(r, l)
            })
        } else {
            self.pull(path, local)
        }
    }
    fn version(&self, path: &str) -> CoreResult<Option<String>> {
        let p = quote(relative(path, false)?);
        let line = self.command(&format!(
            "{} && if {}; then echo absent; else {} && [ -f {p} ] && sha256sum {p}; fi",
            direct(&parent_of(path)?),
            unused(&p),
            direct(&p)
        ))?;
        if line.trim() == "absent" {
            return Ok(None);
        }
        let hash = line
            .split_whitespace()
            .next()
            .ok_or_else(|| invalid("Missing file version"))?;
        hash_guard(&p, hash)?;
        Ok(Some(hash.to_owned()))
    }
    fn upload(&self, local: &Path, path: &str, replace: Option<&str>) -> CoreResult<()> {
        relative(path, false)?;
        let meta = local.symlink_metadata().map_err(failed)?;
        if meta.is_dir() && replace.is_none() {
            push_dir_with(local, path, &mut |p| self.mkdir(p), &mut |l, r| {
                self.put(l, r, None)
            })
        } else if meta.is_file() && local.is_absolute() {
            self.put(local, path, replace)
        } else {
            Err(invalid("Choose a regular file or a new directory"))
        }
    }
    fn save(&self, path: &str, original: &str, text: &str) -> CoreResult<()> {
        relative(path, false)?;
        if text.contains('\0')
            || text.len() as u64 > MAX_PREVIEW
            || original.len() as u64 > MAX_PREVIEW
        {
            return Err(invalid("Choose a UTF-8 file up to 8 MiB"));
        }
        let dir = tempfile::tempdir().map_err(failed)?;
        let input = dir.path().join("edit");
        fs::write(&input, text).map_err(failed)?;
        self.put(&input, path, Some(&digest(original)))
    }
    fn rename(&self, path: &str, name: &str) -> CoreResult<()> {
        let src = quote(relative(path, false)?);
        if !safe_entry_name(name) || name.trim() != name {
            return Err(invalid("Expected a single file name"));
        }
        let dest = quote(relative(
            &format!("{}/{name}", path.rsplit_once('/').unwrap().0),
            false,
        )?);
        self.command(&format!(
            "{} && ( [ -d {src} ] || [ -f {src} ] ) && {} && mv -n {src} {dest} && {} && {}",
            direct(&src),
            unused(&dest),
            unused(&src),
            direct(&dest)
        ))
        .map(drop)
    }
    fn chmod(&self, path: &str, mode: u16) -> CoreResult<()> {
        let p = quote(relative(path, false)?);
        if mode > 0o777 {
            return Err(invalid("Use three octal permission digits"));
        }
        self.command(&format!(
            r#"{} && ( [ -d {p} ] || ( [ -f {p} ] && [ "$(stat -c %h {p})" = 1 ] ) ) && chmod {mode:03o} {p}"#,
            direct(&p))).map(drop)
    }
    fn delete(&self, path: &str, recursive: bool) -> CoreResult<()> {
        let p = quote(relative(path, false)?);
        if recursive {
            self.delete_tree(path)
        } else {
            self.command(&format!(
                "{} && if [ -d {p} ]; then rmdir {p}; else [ -f {p} ] && rm {p}; fi",
                direct(&p)
            ))
            .map(drop)
        }
    }
}
