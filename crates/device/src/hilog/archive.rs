//! Read explicitly selected, already existing compressed device logs. No
//! persistent logging commands and no remote deletion are issued here.
use super::*;
use crate::{files, hdc};
use flate2::read::MultiGzDecoder;
use open_deveco_core::{
    DeviceFileEntry as Archive,
    hilog::{MAX_CAPACITY, MIN_CAPACITY},
};
use std::{
    fs,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const ROOT: &str = "/data/log/hilog";
const MAX_ARCHIVE: u64 = 64 * 1024 * 1024;
const MAX_EXPANDED: usize = 128 * 1024 * 1024;

fn valid(file: &Archive) -> bool {
    !file.is_dir
        && file.permissions.starts_with('-')
        && file.name.ends_with(".gz")
        && !file.name.starts_with('.')
        && file
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && file.path == format!("{ROOT}/{}", file.name)
}
pub(crate) fn archives(tc: &ToolchainSettings, device: &str) -> CoreResult<Vec<Archive>> {
    let mut files = files::list(tc, device, ROOT)?;
    files.retain(valid);
    files.sort_by(|a, b| b.modified.cmp(&a.modified).then(b.name.cmp(&a.name)));
    Ok(files)
}

fn check(cancel: &AtomicBool) -> CoreResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(CoreError::ProcessFailed("HiLog transfer cancelled".into()));
    }
    Ok(())
}

fn failed(e: std::io::Error) -> CoreError {
    CoreError::ProcessFailed(format!("HiLog archive: {e}"))
}

pub(crate) fn read_archive(
    tc: &ToolchainSettings,
    device: &str,
    file: &Archive,
    capacity: usize,
    cancel: &AtomicBool,
) -> CoreResult<Vec<HiLogRecord>> {
    check(cancel)?;
    if !(MIN_CAPACITY..=MAX_CAPACITY).contains(&capacity)
        || !valid(file)
        || file.size == 0
        || file.size > MAX_ARCHIVE
    {
        return Err(CoreError::InvalidInput(
            "Expected a HiLog .gz file up to 64 MiB and a valid capacity".into(),
        ));
    }
    if !archives(tc, device)?.contains(file) {
        return Err(CoreError::InvalidInput(
            "HiLog archive changed. Refresh the list.".into(),
        ));
    }
    check(cancel)?;
    let tmp = tempfile::tempdir().map_err(failed)?;
    let path = tmp.path().join("device.gz");
    let local = path
        .to_str()
        .ok_or_else(|| CoreError::InvalidInput("Invalid temporary path".into()))?;
    hdc::run_cancellable(
        tc,
        device,
        &["file", "recv", &file.path, local],
        cancel,
        Duration::from_secs(90),
    )?;
    let meta = fs::symlink_metadata(&path).map_err(failed)?;
    if !meta.is_file() || meta.len() != file.size {
        return Err(CoreError::ProcessFailed("Incomplete HiLog archive".into()));
    }
    decode(fs::File::open(path).map_err(failed)?, capacity, cancel)
}

fn decode(reader: impl Read, capacity: usize, cancel: &AtomicBool) -> CoreResult<Vec<HiLogRecord>> {
    let mut input = BufReader::new(MultiGzDecoder::new(reader));
    let mut rows = Queue::default();
    let mut total = 0usize;
    let mut buf = Vec::new();
    loop {
        check(cancel)?;
        let n = next_line(&mut input, &mut buf).map_err(failed)?;
        if n == 0 {
            break;
        }
        total += n;
        if total > MAX_EXPANDED {
            return Err(CoreError::InvalidInput(
                "HiLog archive exceeds 128 MiB after decompression".into(),
            ));
        }
        if let Some(record) = records::parse(&String::from_utf8_lossy(&buf)) {
            rows.push(record, capacity);
        }
    }
    Ok(rows.entries.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn compressed(data: &[u8]) -> Vec<u8> {
        let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        out.write_all(data).unwrap();
        out.finish().unwrap()
    }
    #[test]
    fn only_regular_archive_children_are_accepted() {
        let mut file = Archive {
            name: "hilog.7.gz".into(),
            path: format!("{ROOT}/hilog.7.gz"),
            is_dir: false,
            permissions: "-rw-r-----".into(),
            size: 40,
            modified: "".into(),
        };
        assert!(valid(&file));
        file.permissions = "lrwxrwxrwx".into();
        assert!(!valid(&file));
        file.permissions = "-rw-------".into();
        file.name = "../a.gz".into();
        file.path = format!("{ROOT}/../a.gz");
        assert!(!valid(&file));
    }
    #[test]
    fn gzip_members_keep_tail_and_reject_corruption_long_lines_and_cancellation() {
        let data = [
            compressed(b"historical\n"),
            compressed(b"01-01 12:34:56.999 4 5 E A00000/com.test/TEST: boom\n"),
        ]
        .concat();
        let cancel = AtomicBool::new(false);
        let rows = decode(&data[..], 1, &cancel).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].entry.message, "boom");
        assert_eq!(rows[0].bundle.as_deref(), Some("com.test"));
        assert!(decode(&data[..data.len() - 3], 1, &cancel).is_err());
        assert!(
            decode(
                &compressed(&vec![b'a'; MAX_LINE as usize + 1])[..],
                1,
                &cancel
            )
            .is_err()
        );
        cancel.store(true, Ordering::Release);
        assert!(decode(&data[..], 1, &cancel).is_err());
    }
}
