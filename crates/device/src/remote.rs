//! Optional host-provided target catalog and pairing UI. Pairing credentials,
//! user authorization and vendor protocols stay with the external provider.
use open_deveco_core::{
    CoreError, CoreResult, TaskContext,
    services::{RemoteDevice, RemoteRequest},
};
use std::{
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(super) fn configured() -> Option<PathBuf> {
    std::env::var_os("OPEN_DEVECO_DEVICE_PROVIDER")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}
fn failed(err: impl ToString) -> CoreError {
    CoreError::ProcessFailed(err.to_string())
}

fn parse(data: &[u8]) -> CoreResult<Vec<RemoteDevice>> {
    let rows: Vec<RemoteDevice> = serde_json::from_slice(data).map_err(failed)?;
    let mut endpoints = std::collections::HashSet::new();
    if rows.len() > 256
        || rows.iter().any(|d| {
            d.name.trim().is_empty()
                || d.name.len() > 256
                || d.name.chars().any(char::is_control)
                || d.endpoint.port() == 0
                || d.endpoint.ip().is_unspecified()
                || d.endpoint.ip().is_multicast()
                || !endpoints.insert(d.endpoint)
        })
    {
        return Err(failed("Invalid or duplicate HDC endpoint from provider"));
    }
    Ok(rows)
}

pub(super) fn request(action: RemoteRequest, task: &TaskContext) -> CoreResult<Vec<RemoteDevice>> {
    let tool = configured().ok_or(CoreError::NotImplemented("remote device provider"))?;
    invoke(&tool, action, task)
}

fn invoke(tool: &Path, action: RemoteRequest, task: &TaskContext) -> CoreResult<Vec<RemoteDevice>> {
    task.check()?;
    let mut file = tempfile::tempfile().map_err(failed)?;
    let verb = match action {
        RemoteRequest::Catalog => "list",
        RemoteRequest::Discover => "discover",
        RemoteRequest::PairPin => "pair-pin",
        RemoteRequest::PairQr => "pair-qr",
    };
    let mut child = Command::new(tool)
        .arg(verb)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(file.try_clone().map_err(failed)?)
        .spawn()
        .map_err(failed)?;
    let deadline = Instant::now()
        + Duration::from_secs(
            if matches!(action, RemoteRequest::PairPin | RemoteRequest::PairQr) {
                120
            } else {
                25
            },
        );
    const LIMIT: u64 = 256 * 1024;
    let mut wait = || loop {
        task.check()?;
        if file.metadata().map_err(failed)?.len() > LIMIT {
            return Err(failed("Device provider output limit exceeded"));
        }
        if let Some(status) = child.try_wait().map_err(failed)? {
            break Ok(status);
        }
        if Instant::now() >= deadline {
            return Err(failed("Device provider timed out"));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    match wait() {
        Ok(status) if status.success() => {}
        Ok(status) => return Err(failed(format!("Device provider exited with {status}"))),
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    }
    task.check()?;
    file.rewind().map_err(failed)?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() > LIMIT as usize {
        return Err(failed("Device provider output limit exceeded"));
    }
    parse(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_endpoints_can_be_selected() {
        for address in [
            "host:5",
            "0.0.0.0:1",
            "127.0.0.1:0",
            "224.1.2.3:5555",
            "127.0.0.1:2222 -remove",
        ] {
            let data = serde_json::json!([{"name":"Remote","endpoint":address}]);
            assert!(parse(data.to_string().as_bytes()).is_err());
        }
        let row = serde_json::json!({"name":"Cloud","endpoint":"127.0.0.1:8765"});
        assert!(parse(serde_json::json!([row, row]).to_string().as_bytes()).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn pairing_stays_with_the_provider_and_cancellation_returns_no_targets() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("provider");
        std::fs::write(
            &tool,
            r#"#!/bin/sh
test "$#" -eq 1 || exit 2
printf '[{"name":"%s","endpoint":"127.0.0.1:8765"}]' "$1"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
        let task = TaskContext::default();
        for (action, verb) in [
            (RemoteRequest::Catalog, "list"),
            (RemoteRequest::Discover, "discover"),
            (RemoteRequest::PairQr, "pair-qr"),
            (RemoteRequest::PairPin, "pair-pin"),
        ] {
            assert_eq!(invoke(&tool, action, &task).unwrap()[0].name, verb);
        }
        task.cancel();
        assert!(invoke(&tool, RemoteRequest::Discover, &task).is_err());
    }
}
