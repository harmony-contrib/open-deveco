//! Read raw blobs only in the host. Text conflict contents stay size-limited.
//! Large binary versions are selected by stage without loading them into RAM.
use super::*;
use open_deveco_core::plugin::vcs::{BinaryConflict, BinaryVersion, MergeImage};
use std::io::Cursor;

const PREVIEW_LIMIT: u64 = 16 * 1024 * 1024;
type Stages = [Option<(String, String)>; 3];

#[derive(Default)]
pub(super) struct Inputs {
    pub blobs: [Option<String>; 3],
    pub working: Option<String>,
    pub binary: Option<BinaryConflict>,
}

fn thumbnail(data: &[u8]) -> Option<MergeImage> {
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let format = reader.format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let (width, height) = (img.width(), img.height());
    let bits = img.color().bits_per_pixel();
    let preview = if width > 640 || height > 480 {
        img.thumbnail(640, 480)
    } else {
        img
    }
    .into_rgba8();
    Some(MergeImage {
        width,
        height,
        bits,
        format: format!("{format:?}").to_ascii_uppercase(),
        preview_width: preview.width(),
        preview_height: preview.height(),
        rgba: preview.into_raw(),
    })
}

fn text(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_BYTES && !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok()
}

impl Repository<'_> {
    pub(in super::super) fn conflict_stages(&self, path: &str) -> CoreResult<Stages> {
        let rows = self.git(&["ls-files", "--unmerged", "-z", "--", path])?;
        if rows.is_empty() {
            return Err(invalid("File is not conflicted"));
        }
        let mut stages = Stages::default();
        for row in rows.split_terminator('\0') {
            let (meta, name) = row
                .split_once('\t')
                .ok_or_else(|| invalid("Malformed conflict"))?;
            let mut fields = meta.split_whitespace();
            let mode = fields
                .next()
                .filter(|m| matches!(*m, "100644" | "100755"))
                .ok_or_else(|| invalid("Only regular files can be resolved here"))?;
            let oid = fields
                .next()
                .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| invalid("Invalid Git object ID"))?;
            let index = match fields.next() {
                Some("1") => 0,
                Some("2") => 1,
                Some("3") => 2,
                _ => return Err(invalid("Invalid Git stage")),
            };
            if name != path || fields.next().is_some() || stages[index].is_some() {
                return Err(invalid("Ambiguous conflict path"));
            }
            stages[index] = Some((mode.to_owned(), oid.to_owned()));
        }
        Ok(stages)
    }

    fn read_blob(&self, oid: &str) -> CoreResult<Vec<u8>> {
        let (exit, bytes, err) = crate::git::run_git_bytes(
            Some(self.0),
            ["cat-file", "blob", oid],
            GIT_CMD_TIMEOUT,
            Some(PREVIEW_LIMIT as usize),
            None,
            None,
            None,
        )?;
        if exit != Some(0) {
            return Err(CoreError::ProcessFailed(
                String::from_utf8_lossy(&err).into_owned(),
            ));
        }
        Ok(bytes)
    }

    pub(super) fn merge_inputs(&self, path: &str, incoming: Option<&str>) -> CoreResult<Inputs> {
        let stages = self.conflict_stages(path)?;
        let mut blobs: [Option<Vec<u8>>; 3] = Default::default();
        let mut sizes = [0; 3];
        let mut binary = self
            .git(&["check-attr", "-z", "diff", "--", path])?
            .ends_with("\0unset\0");
        for (i, stage) in stages.iter().enumerate() {
            let Some((_, oid)) = stage else {
                continue;
            };
            let size = self
                .git(&["cat-file", "-s", oid])?
                .trim()
                .parse::<u64>()
                .map_err(|_| invalid("Invalid Git blob size"))?;
            sizes[i] = size;
            if size <= PREVIEW_LIMIT {
                let data = self.read_blob(oid)?;
                binary |= !text(&data);
                blobs[i] = Some(data);
            } else {
                binary = true;
            }
        }
        let full = self.0.join(path);
        let work = match std::fs::File::open(&full) {
            Ok(f) => {
                if !f
                    .metadata()
                    .map_err(|err| invalid(&err.to_string()))?
                    .is_file()
                {
                    return Err(invalid("Expected a regular working file"));
                }
                let mut bytes = Vec::new();
                f.take(MAX_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| invalid(&e.to_string()))?;
                binary |= !text(&bytes);
                Some(bytes)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(invalid(&e.to_string())),
        };
        if !binary {
            let utf8 = |b: Vec<u8>| String::from_utf8(b).expect("checked UTF-8");
            return Ok(Inputs {
                blobs: blobs.map(|blob| blob.map(utf8)),
                working: work.map(utf8),
                binary: None,
            });
        }
        let working_id = if work.is_some() {
            Some(
                self.git(&["hash-object", "--no-filters", "--", path])?
                    .trim()
                    .to_string(),
            )
        } else {
            None
        };
        let version = |i: usize, rev: Option<&str>| -> CoreResult<Option<BinaryVersion>> {
            let Some((mode, oid)) = &stages[i] else {
                return Ok(None);
            };
            let timestamp = if let Some(rev) = rev {
                self.git(&["log", "-1", "--format=%ct", rev, "--", path])?
                    .trim()
                    .parse()
                    .ok()
            } else {
                None
            };
            Ok(Some(BinaryVersion {
                oid: oid.clone(),
                mode: mode.clone(),
                bytes: sizes[i],
                timestamp,
                image: blobs[i].as_deref().and_then(thumbnail),
            }))
        };
        Ok(Inputs {
            binary: Some(BinaryConflict {
                base: version(0, None)?,
                ours: version(1, Some("HEAD"))?,
                theirs: version(2, incoming)?,
                working_id,
            }),
            ..Default::default()
        })
    }
}
