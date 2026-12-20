//! Drive the actual HTTP protocol with an isolated build output. A mock PTY
//! avoids starting an interactive user shell or requiring an attached device.
use open_deveco_companion::{Client, serve_with_pairing};
use open_deveco_core::{
    BuildArtifact, BuildService, BuildTarget, CompanionService, CoreError, CoreResult,
    TerminalService,
};
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Sandbox(Mutex<Vec<u8>>);

impl BuildService for Sandbox {
    fn name(&self) -> &'static str {
        "mirror-check"
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn build(&self, root: &Path, target: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
        assert!(!root.join(".env").exists());
        assert!(!root.join("old.ets").exists());
        let content = fs::read(root.join("entry/Page.ets")).unwrap();
        let output_path = root.join("entry/build/app.hap");
        fs::create_dir_all(output_path.parent().unwrap()).unwrap();
        fs::write(&output_path, content).unwrap();
        Ok(BuildArtifact {
            target,
            output_path,
            signed: false,
        })
    }
}

impl TerminalService for Sandbox {
    fn name(&self) -> &'static str {
        "echo"
    }
    fn open_session(&self, cwd: &Path, _: Option<&Path>, _: u16, _: u16) -> CoreResult<u64> {
        if !cwd.join("Page.ets").is_file() {
            return Err(CoreError::InvalidInput("missing source".into()));
        }
        Ok(5)
    }
    fn write_input(&self, id: u64, input: &[u8]) -> CoreResult<()> {
        assert_eq!(id, 5);
        self.0.lock().unwrap().extend_from_slice(input);
        Ok(())
    }
    fn resize_session(&self, _: u64, _: u16, _: u16) -> CoreResult<()> {
        Ok(())
    }
    fn drain_output(&self, _: u64) -> CoreResult<Option<Vec<u8>>> {
        Ok(Some(std::mem::take(&mut *self.0.lock().unwrap())))
    }
    fn close_session(&self, _: u64) -> CoreResult<()> {
        Ok(())
    }
}

#[test]
fn pairs_once_mirrors_changes_streams_terminal_and_downloads_a_chunked_build() {
    let (mut services, _) = super::assemble_services().unwrap();
    services.build = Arc::new(Sandbox::default());
    services.terminal = Arc::new(Sandbox::default());
    // Keep the integration test independent of installed language servers.
    services.lsp = Arc::new(open_deveco_lsp::LspManager::in_process());
    let client = Client::new(Arc::new(open_deveco_lsp::LspManager::in_process()), None);
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        serve_with_pairing(services, 0, move |addr, key| {
            tx.send((format!("http://{addr}"), key.to_owned())).unwrap();
        })
    });
    let (url, code) = rx.recv_timeout(Duration::from_secs(15)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let folder = root.join("entry");
    fs::create_dir(&folder).unwrap();
    fs::write(root.join(".env"), "private").unwrap();
    fs::write(root.join("old.ets"), "removed").unwrap();
    fs::write(folder.join("Page.ets"), "first").unwrap();
    assert!(client.connect(&root, &url, &"b".repeat(43)).is_err());
    client.connect(&root, &url, &code).unwrap();
    let other = Client::new(Arc::new(open_deveco_lsp::LspManager::in_process()), None);
    assert!(other.connect(&root, &url, &code).is_err());
    assert_eq!(client.connected_root(), Some(root.clone()));
    let id = client.open_session(&folder, None, 80, 24).unwrap();
    client.write_input(id, b"echo\xff").unwrap();
    let limit = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(data) = TerminalService::drain_output(&client, id).unwrap()
            && !data.is_empty()
        {
            assert_eq!(data, b"echo\xff");
            break;
        }
        assert!(Instant::now() < limit, "missing terminal output");
        std::thread::sleep(Duration::from_millis(20));
    }
    client.close_session(id).unwrap();
    fs::remove_file(root.join("old.ets")).unwrap();
    let edited = vec![b'a'; 512 * 1024 + 1];
    fs::write(folder.join("Page.ets"), &edited).unwrap();
    let artifact = client.build(&root, BuildTarget::Hap, false).unwrap();
    assert_eq!(artifact.output_path, folder.join("build/app.hap"));
    assert_eq!(fs::read(artifact.output_path).unwrap(), edited);
    client.disconnect();
    assert!(client.connected_root().is_none());
    assert!(client.build(&root, BuildTarget::Hap, false).is_err());
    worker.join().unwrap().unwrap();
}
