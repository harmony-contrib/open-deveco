//! Welcome project actions run independently of the IDE's workspace terminal.
use open_deveco_core::{CoreError, CoreResult};
use std::{path::Path, process::Command};

fn launcher(root: &Path, configured: &str) -> CoreResult<Command> {
    if !root.is_absolute() || !root.is_dir() {
        return Err(CoreError::InvalidInput(root.display().to_string()));
    }
    let configured = configured.trim();
    if !configured.is_empty() {
        let executable = Path::new(configured);
        if !executable.is_absolute()
            || (!executable.is_file()
                && !(cfg!(target_os = "macos")
                    && executable.is_dir()
                    && executable.extension().is_some_and(|ext| ext == "app")))
        {
            return Err(CoreError::InvalidInput(configured.into()));
        }
        #[cfg(target_os = "macos")]
        if executable.is_dir() {
            let mut command = Command::new("/usr/bin/open");
            command.arg("-a").arg(executable).arg("--").arg(root);
            return Ok(command);
        }
        let mut command = Command::new(executable);
        command.current_dir(root);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x10);
        }
        return Ok(command);
    }
    // Keep project paths out of shell expressions and do not look up a
    // launcher in the selected project directory.
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("/usr/bin/open");
        command.args(["-a", "Terminal", "--"]).arg(root);
        Ok(command)
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let system = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| CoreError::InvalidInput("SystemRoot".into()))?;
        let mut command = Command::new(system.join("System32").join("cmd.exe"));
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        command
            .arg("/d")
            .current_dir(root)
            .creation_flags(CREATE_NEW_CONSOLE);
        Ok(command)
    }
    #[cfg(target_os = "linux")]
    {
        let terminal = [
            "xdg-terminal-exec",
            "x-terminal-emulator",
            "gnome-terminal",
            "konsole",
            "xfce4-terminal",
            "xterm",
        ]
        .into_iter()
        .map(|name| Path::new("/usr/bin").join(name))
        .find(|file| file.is_file())
        .ok_or(CoreError::NotImplemented("system terminal"))?;
        let mut command = Command::new(terminal);
        command.current_dir(root);
        Ok(command)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    Err(CoreError::NotImplemented("system terminal"))
}

pub(crate) fn open(root: &Path, configured: &str) -> CoreResult<()> {
    let mut child = launcher(root, configured)?
        .spawn()
        .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
    if cfg!(target_os = "macos") && !Path::new(configured.trim()).is_file() {
        // Only the short-lived LaunchServices request is ours, not the user's terminal.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            if let Some(status) = child
                .try_wait()
                .map_err(|e| CoreError::ProcessFailed(e.to_string()))?
            {
                return if status.success() {
                    Ok(())
                } else {
                    Err(CoreError::ProcessFailed(format!("Terminal: {status}")))
                };
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CoreError::ProcessFailed("Terminal launch timed out".into()));
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }
    {
        // The interactive process is user-owned and can outlive this IDE.
        std::thread::spawn(move || match child.wait() {
            Ok(status) if !status.success() => log::warn!("Terminal exited: {status}"),
            Err(err) => log::warn!("Terminal: {err}"),
            _ => {}
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_route_project_paths_through_a_shell_script() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("example & foo $ (a)");
        assert!(launcher(&root, "").is_err());
        assert!(launcher(Path::new("."), "").is_err());
        std::fs::create_dir(&root).unwrap();
        assert!(launcher(&root, "relative-shell").is_err());
        let executable = std::env::current_exe().unwrap();
        let configured = launcher(&root, executable.to_str().unwrap()).unwrap();
        assert_eq!(configured.get_current_dir(), Some(root.as_path()));
        assert_eq!(configured.get_program(), executable.as_os_str());
        let command = match launcher(&root, "") {
            Ok(command) => command,
            Err(CoreError::NotImplemented(_)) => return,
            Err(e) => panic!("{e}"),
        };
        assert!(Path::new(command.get_program()).is_absolute());
        #[cfg(target_os = "macos")]
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                std::ffi::OsStr::new("-a"),
                std::ffi::OsStr::new("Terminal"),
                std::ffi::OsStr::new("--"),
                root.as_os_str()
            ]
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(command.get_current_dir(), Some(root.as_path()));
    }
}
