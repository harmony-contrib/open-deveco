//! The profile lock also separates portable IDE installations. Publish a
//! complete path request atomically before the second process exits.
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

type Paths = Vec<(PathBuf, u32)>;
const MAX_REQUEST: u64 = 1024 * 1024;

pub(super) fn parse(args: impl IntoIterator<Item = OsString>) -> io::Result<Paths> {
    let mut positional = false;
    let mut paths = Vec::new();
    for arg in args {
        if !positional && arg == "--" {
            positional = true;
            continue;
        }
        if !positional && arg.to_string_lossy().starts_with("-psn_") && cfg!(target_os = "macos") {
            continue;
        }
        if !positional && arg.to_string_lossy().starts_with('-') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Unknown option {}. Use --help.", arg.to_string_lossy()),
            ));
        }
        let mut path = PathBuf::from(&arg);
        let mut line = 1;
        if !path.try_exists()?
            && let Some((file, suffix)) = arg.to_str().and_then(|s| s.rsplit_once(':'))
            && let Ok(number) = suffix.parse::<u32>()
            && number > 0
            && Path::new(file).is_file()
        {
            line = number;
            path = PathBuf::from(file);
        }
        let path = path
            .canonicalize()
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
        if !path.is_file() && !path.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                path.display().to_string(),
            ));
        }
        paths.push((path, line));
    }
    Ok(paths)
}

pub(super) struct Instance {
    _lock: File,
    dir: PathBuf,
}

impl Instance {
    pub(super) fn claim(dir: &Path, paths: &Paths) -> io::Result<Option<Self>> {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("desktop.lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self {
                _lock: lock,
                dir: dir.into(),
            })),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
            Err(std::fs::TryLockError::WouldBlock) => {
                let data = serde_json::to_vec(paths)?;
                if data.len() as u64 > MAX_REQUEST {
                    return Err(io::Error::other("Too many files to open"));
                }
                let id = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(io::Error::other)?
                    .as_nanos();
                let path = dir.join(format!("{id}-{}.tmp", std::process::id()));
                let mut file = File::create_new(&path)?;
                file.write_all(&data)?;
                drop(file);
                fs::rename(&path, path.with_extension("open"))?;
                Ok(None)
            }
        }
    }

    fn take(&self) -> io::Result<Option<Paths>> {
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "open") || !entry.file_type()?.is_file() {
                continue;
            }
            let file = File::open(&path)?;
            let data = serde_json::from_reader::<_, Paths>(file.take(MAX_REQUEST));
            fs::remove_file(&path)?;
            let mut paths = data?;
            paths.retain(|(file, line)| {
                file.is_absolute() && (file.is_file() || file.is_dir()) && *line > 0
            });
            return Ok(Some(paths));
        }
        Ok(None)
    }

    pub(super) fn install(self, initial: Paths) {
        open_deveco_ui::set_desktop_requests(initial, move || match self.take() {
            Ok(paths) => paths,
            Err(error) => {
                log::warn!("Desktop open request: {error}");
                None
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forwarded_file_is_absolute_and_keeps_line() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("source file.ets");
        fs::write(&path, "let a=1;").unwrap();
        let args = parse([
            format!("{}:42", path.display()).into(),
            root.as_os_str().to_owned(),
        ])
        .unwrap();
        assert_eq!(
            args,
            [
                (path.canonicalize().unwrap(), 42),
                (root.canonicalize().unwrap(), 1)
            ]
        );
        let dir = root.join("profile");
        let owner = Instance::claim(&dir, &args).unwrap().unwrap();
        assert!(Instance::claim(&dir, &args).unwrap().is_none());
        assert_eq!(owner.take().unwrap(), Some(args));
        assert!(owner.take().unwrap().is_none());
        assert!(parse(["--unknown".into()]).is_err());
        drop(owner);
        assert!(Instance::claim(&dir, &vec![]).unwrap().is_some());
    }
}
