//! A named savevm checkpoint requires every writable block device to support
//! internal snapshots. Keep the raw SDK disks and users' pre-existing data as
//! read-only bases. Once overlays exist never fall back to the stale bases.
use super::*;
use open_deveco_core::EmulatorSnapshot;
use sha2::{Digest, Sha256};
use std::process::Command;

pub(super) const DISKS: [&str; 6] = [
    "updater",
    "system",
    "vendor",
    "sys_prod",
    "chip_prod",
    "userdata",
];

pub(super) fn base(spec: &EmulatorSpec, data: &Path, index: usize) -> PathBuf {
    let name = format!("{}.img", DISKS[index]);
    if index < 3 {
        spec.image.join("images").join(name)
    } else {
        data.join(name)
    }
}
pub(super) fn overlay(data: &Path, disk: &str) -> PathBuf {
    data.join("snapshots").join(format!("{disk}.qcow2"))
}

#[derive(Debug)]
pub(super) struct Store {
    dir: PathBuf,
    signature: String,
}

fn signature(spec: &EmulatorSpec, accelerator: &str, qemu: &Path) -> CoreResult<String> {
    let mut hash = Sha256::new();
    hash.update(format!(
        "{}:{}:{}:{}:{}:{}:{}:{}:{}",
        spec.version,
        spec.arch,
        spec.kind,
        spec.cpu,
        spec.memory_mb,
        spec.storage_gb,
        spec.width,
        spec.height,
        accelerator
    ));
    if spec.host_audio {
        hash.update(b":host-audio");
    }
    // Avoid hashing several GiB on each launch. Releases have immutable tags.
    // Include local file identity as well to catch in-place image replacement.
    for path in [qemu.to_owned(), spec.image.join("manifest.json")]
        .into_iter()
        .chain(
            [
                "ramdisk.img",
                "system.img",
                "vendor.img",
                "sys_prod.img",
                "chip_prod.img",
                "updater.img",
                if spec.arch == "arm64" {
                    "Image"
                } else {
                    "bzImage"
                },
            ]
            .map(|n| spec.image.join("images").join(n)),
        )
    {
        if !path.exists() && path.ends_with("manifest.json") {
            continue;
        }
        let meta = fs::metadata(&path).map_err(failed)?;
        hash.update(format!(
            "{path:?}:{}:{:?}",
            meta.len(),
            meta.modified().map_err(failed)?
        ));
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// Hex keeps the tag safe for HMP and distinct on case-insensitive volumes.
pub(super) fn tag(name: &str) -> CoreResult<String> {
    if !open_deveco_core::valid_checkpoint_name(name) {
        return Err(invalid("Invalid checkpoint name"));
    }
    Ok(format!(
        "ode_{}",
        name.as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    ))
}

impl Store {
    pub(super) fn prepare(
        spec: &EmulatorSpec,
        data: &Path,
        accel: &str,
        qemu: &Path,
    ) -> CoreResult<Option<Self>> {
        let dir = data.join("snapshots");
        if dir.is_symlink() {
            return Err(invalid("Invalid snapshot directory"));
        }
        let Some(tool) = providers::executable("qemu-img", &[]) else {
            if dir.exists() {
                return Err(failed(
                    "qemu-img is required to open existing virtual disks",
                ));
            }
            return Ok(None);
        };
        fs::create_dir_all(&dir).map_err(failed)?;
        for (i, disk) in DISKS.iter().enumerate() {
            let backing = base(spec, data, i).canonicalize().map_err(failed)?;
            let path = overlay(data, disk);
            if path.is_symlink() {
                return Err(invalid("Invalid snapshot disk"));
            }
            if !path.exists() {
                let temp = tempfile::tempdir_in(&dir).map_err(failed)?;
                let output = temp.path().join("disk.qcow2");
                runtime::output(
                    Command::new(&tool)
                        .args(["create", "-q", "-f", "qcow2", "-F", "raw", "-b"])
                        .arg(&backing)
                        .arg(&output),
                )?;
                fs::rename(output, &path).map_err(failed)?;
            } else {
                let raw = runtime::output(
                    Command::new(&tool)
                        .args(["info", "--output=json", "-f", "qcow2"])
                        .arg(&path),
                )?;
                let info: serde_json::Value = serde_json::from_str(&raw).map_err(failed)?;
                if info["backing-filename"].as_str().map(Path::new) != Some(&backing)
                    || info["backing-filename-format"] != "raw"
                {
                    return Err(invalid("Virtual disk base has changed"));
                }
                if *disk == "userdata" {
                    let size = (spec.storage_gb as u64) << 30;
                    if info["virtual-size"].as_u64().is_some_and(|old| old < size) {
                        runtime::output(
                            Command::new(&tool)
                                .args(["resize", "-f", "qcow2"])
                                .arg(&path)
                                .arg(size.to_string()),
                        )?;
                    }
                }
            }
        }
        Ok(Some(Self {
            dir,
            signature: signature(spec, accel, qemu)?,
        }))
    }

    pub(super) fn checkpoints(&self) -> CoreResult<Vec<(String, bool)>> {
        let mut out = Vec::new();
        for file in fs::read_dir(&self.dir).map_err(failed)? {
            let file = file.map_err(failed)?;
            if !file.file_name().to_string_lossy().starts_with("ode_") {
                continue;
            }
            if !file.file_type().map_err(failed)?.is_file() {
                return Err(invalid("Invalid checkpoint metadata"));
            }
            let mut value = String::new();
            fs::File::open(file.path())
                .map_err(failed)?
                .take(256)
                .read_to_string(&mut value)
                .map_err(failed)?;
            let (name, signature) = value
                .split_once('\n')
                .ok_or_else(|| invalid("Invalid checkpoint metadata"))?;
            if file.file_name() != std::ffi::OsStr::new(&tag(name)?) {
                return Err(invalid("Inconsistent checkpoint tag"));
            }
            out.push((name.to_owned(), signature == self.signature));
        }
        out.sort();
        Ok(out)
    }

    pub(super) fn create(
        &self,
        name: &str,
        save: impl FnOnce(&str) -> CoreResult<()>,
    ) -> CoreResult<()> {
        let key = tag(name)?;
        let dest = self.dir.join(&key);
        if dest.is_symlink() || dest.try_exists().map_err(failed)? {
            return Err(invalid("Checkpoint already exists"));
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir).map_err(failed)?;
        write!(tmp, "{name}\n{}", self.signature).map_err(failed)?;
        save(&key)?;
        tmp.persist_noclobber(dest).map_err(failed)?;
        Ok(())
    }

    pub(super) fn forget(&self, name: &str) -> CoreResult<()> {
        fs::remove_file(self.dir.join(tag(name)?)).map_err(failed)
    }
    pub(super) fn state(&self) -> CoreResult<EmulatorSnapshot> {
        let path = self.dir.join("checkpoint");
        if path.is_symlink() {
            return Err(invalid("Invalid snapshot metadata"));
        }
        if !path.try_exists().map_err(failed)? {
            return Ok(EmulatorSnapshot::Empty);
        }
        let mut state = String::new();
        fs::File::open(path)
            .map_err(failed)?
            .take(256)
            .read_to_string(&mut state)
            .map_err(failed)?;
        Ok(match state.split_once('\n') {
            Some((fingerprint, "quick")) if fingerprint == self.signature => {
                EmulatorSnapshot::QuickBoot
            }
            Some((fingerprint, "manual")) if fingerprint == self.signature => {
                EmulatorSnapshot::Saved
            }
            _ => EmulatorSnapshot::Incompatible,
        })
    }
    pub(super) fn record(&self, quick: bool) -> CoreResult<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir).map_err(failed)?;
        write!(
            tmp,
            "{}\n{}",
            self.signature,
            if quick { "quick" } else { "manual" }
        )
        .map_err(failed)?;
        tmp.persist(self.dir.join("checkpoint")).map_err(failed)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_slots_survive_quick_boot_and_reject_bad_or_duplicate_names() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store {
            dir: tmp.path().into(),
            signature: "image A".into(),
        };
        for name in ["", "../x", "ode; quit", "a b", "a\nloadvm"] {
            assert!(store.create(name, |_| panic!()).is_err());
        }
        store
            .create("first", |key| {
                assert_eq!(key, "ode_6669727374");
                Ok(())
            })
            .unwrap();
        assert!(store.create("first", |_| panic!()).is_err());
        assert!(
            store
                .create("failed", |_| Err(failed("HMP failure")))
                .is_err()
        );
        store.create("首页", |_| Ok(())).unwrap();
        store.record(true).unwrap();
        assert_eq!(
            store.checkpoints().unwrap(),
            vec![("first".into(), true), ("首页".into(), true)]
        );
        store.forget("first").unwrap();
        assert_eq!(store.state().unwrap(), EmulatorSnapshot::QuickBoot);
        store.signature = "image B".into();
        assert_eq!(store.checkpoints().unwrap(), vec![("首页".into(), false)]);
    }
    #[test]
    fn incompatible_hardware_or_image_never_restores_previous_generation() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store {
            dir: tmp.path().into(),
            signature: "image A".into(),
        };
        assert_eq!(store.state().unwrap(), EmulatorSnapshot::Empty);
        store.record(false).unwrap();
        assert_eq!(store.state().unwrap(), EmulatorSnapshot::Saved);
        store.record(true).unwrap();
        assert_eq!(store.state().unwrap(), EmulatorSnapshot::QuickBoot);
        store.signature = "image B".into();
        assert_eq!(store.state().unwrap(), EmulatorSnapshot::Incompatible);
    }
}
