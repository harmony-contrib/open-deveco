//! Exercise the real CloudDev and Settings windows. Only the adapter and
//! account behind BuildService are simulated, without launching a process.
use super::*;

#[derive(Default)]
pub(super) struct Adapter(Mutex<Option<PathBuf>>);

fn path(name: &str) -> PathBuf {
    std::env::temp_dir().join(name)
}

impl AgcAdapter for Adapter {
    fn validate(&self, value: &str, root: &Path) -> CoreResult<()> {
        if !root.as_os_str().is_empty() && Path::new(value).starts_with(root) {
            return Err(CoreError::InvalidInput("inside workspace".into()));
        }
        if value.is_empty()
            || ["alpha", "beta", "removed"]
                .iter()
                .any(|name| path(name) == Path::new(value))
        {
            Ok(())
        } else {
            Err(CoreError::InvalidInput("untrusted adapter".into()))
        }
    }

    fn prepare(&self, value: &str, root: &Path) -> CoreResult<AgcUpdate<'_>> {
        self.validate(value, root)?;
        if Path::new(value) == path("removed") {
            return Err(CoreError::ProcessFailed("adapter disappeared".into()));
        }
        let selected = (!value.is_empty()).then(|| PathBuf::from(value));
        Ok(AgcUpdate {
            path: selected.clone(),
            apply: Box::new(move || *self.0.lock().unwrap() = selected),
        })
    }

    fn active_path(&self) -> Option<PathBuf> {
        self.0.lock().unwrap().clone()
    }
}

fn browse(ui: &mut Headless, name: &str) -> Result<(), String> {
    ui.on_pick_paths(vec![path(name)])?;
    ui.press("id:agc.browse")?;
    ui.wait_for("Executable found. Apply to use this adapter.")
}

fn apply(ui: &mut Headless, name: &str) -> Result<(), String> {
    ui.press("Apply")?;
    ui.wait_for(&format!("Active adapter {}", path(name).display()))?;
    // Cancel closes the sheet without applying again. The changed provider
    // must already be live on the underlying tool window.
    ui.press("Cancel")
}

fn connect() -> Result<(Restore, Arc<Mock>, Headless), String> {
    let (restore, backend, mut ui) = start_with(Mock {
        adapter: Some(Adapter::default()),
        ..Default::default()
    });
    ui.wait_for("id:agc.configure")?;
    assert_eq!(ui.screen().count("id:cloud.connect")?, 0);
    ui.press("id:agc.configure")?;
    ui.wait_for("id:agc.path")?;
    browse(&mut ui, "alpha")?;
    assert!(backend.provider().is_none());
    apply(&mut ui, "alpha")?;
    ui.wait_for("id:cloud.connect")?;
    assert_eq!(ui.screen().count("id:agc.guidance")?, 0);
    ui.press("id:cloud.connect")?;
    ui.wait_for("alpha")?;
    Ok((restore, backend, ui))
}

fn settings(ui: &mut Headless, expected: &str) -> Result<(), String> {
    ui.press_key("mod+,")?;
    ui.wait_for("id:prefs.build")?;
    ui.press("id:prefs.build")?;
    ui.wait_for("id:agc.path")?;
    assert_eq!(
        ui.screen().input_text("id:agc.path")?,
        path(expected).to_str()
    );
    Ok(())
}

#[test]
fn configure_from_cloud_apply_switch_and_clear_preserve_local_requests() -> Result<(), String> {
    let (_restore, backend, mut ui) = connect()?;
    let request = r#"{"draft":true}"#;
    ui.clear("id:cloud.body")?;
    ui.type_text("id:cloud.body", request)?;
    ui.press("id:cloud.deploy")?;
    ui.wait_for("id:cloud.confirm")?;

    settings(&mut ui, "alpha")?;
    browse(&mut ui, "beta")?;
    apply(&mut ui, "beta")?;
    ui.wait_for("id:cloud.connect")?;
    assert_eq!(ui.screen().count("alpha")?, 0);
    assert_eq!(ui.screen().count("id:cloud.confirm")?, 0);
    assert!(!backend.deployed.load(Ordering::Acquire));
    ui.wait_for("Select Application")?;
    ui.press("id:cloud.connect")?;
    ui.wait_for("beta")?;

    settings(&mut ui, "beta")?;
    ui.clear("id:agc.path")?;
    ui.press("Apply")?;
    ui.wait_for("Select a trusted executable outside your project.")?;
    assert!(backend.provider().is_none());
    ui.press("Cancel")?;
    ui.wait_for("id:agc.configure")?;
    assert_eq!(ui.screen().count("id:cloud.apps")?, 0);
    assert_eq!(ui.screen().count("id:cloud.connect")?, 0);
    assert_eq!(ui.screen().input_text("id:cloud.body")?, Some(request));
    ui.press("id:cloud.run")?;
    ui.wait_for(&format!("hello replied {request}"))
}

#[test]
fn invalid_or_disappearing_adapter_keeps_saved_path_and_connected_account() -> Result<(), String> {
    let (_restore, backend, mut ui) = connect()?;
    settings(&mut ui, "alpha")?;
    ui.clear("id:agc.path")?;
    ui.type_text("id:agc.path", "./local")?;
    ui.wait_for("Enter an absolute path to a trusted executable outside the project.")?;
    ui.press("Apply")?;
    ui.wait_for("invalid input: untrusted adapter")?;
    browse(&mut ui, "removed")?;
    ui.press("Apply")?;
    ui.wait_for("process failed: adapter disappeared")?;
    assert_eq!(
        backend.agc_adapter().unwrap().active_path(),
        Some(path("alpha"))
    );
    ui.press("Cancel")?;
    ui.wait_for("alpha")?;
    settings(&mut ui, "alpha")?;
    ui.press("Cancel")
}

#[test]
fn browsing_a_restored_adapter_at_its_saved_path_requires_apply() -> Result<(), String> {
    let (_restore, backend, mut ui) = connect()?;
    // Simulate startup with a saved path whose adapter could not be loaded.
    *backend.adapter.as_ref().unwrap().0.lock().unwrap() = None;
    settings(&mut ui, "alpha")?;
    ui.wait_for("Enter an absolute path to a trusted executable outside the project.")?;
    browse(&mut ui, "alpha")?;
    assert!(backend.provider().is_none());
    ui.press("Cancel")?;
    ui.wait_for("id:agc.configure")?;

    // Saving an unrelated option after cancelling must not retry the adapter.
    settings(&mut ui, "alpha")?;
    ui.wait_for("Enter an absolute path to a trusted executable outside the project.")?;
    ui.press("Use Arkdown incremental cache")?;
    ui.press("id:settings-ok")?;
    ui.wait_for("id:agc.configure")?;
    assert!(backend.provider().is_none());

    settings(&mut ui, "alpha")?;
    browse(&mut ui, "alpha")?;
    apply(&mut ui, "alpha")?;
    ui.wait_for("id:cloud.connect")?;
    assert_eq!(
        backend.agc_adapter().unwrap().active_path(),
        Some(path("alpha"))
    );
    Ok(())
}

#[test]
fn two_windows_prepare_before_saving_and_publish_only_on_success() {
    let make = || -> Arc<dyn BuildService> {
        Arc::new(Mock {
            adapter: Some(Adapter::default()),
            ..Default::default()
        })
    };
    let mut hosts = [(make(), path("first")), (make(), path("second"))];
    let active = |host: &Arc<dyn BuildService>| host.agc_adapter().unwrap().active_path();
    let alpha = path("alpha");
    let beta = path("beta");
    let next = beta.to_str().unwrap();
    apply_adapters(alpha.to_str().unwrap(), &hosts, || Ok(())).unwrap();
    for (backend, _) in &hosts {
        assert_eq!(active(backend), Some(alpha.clone()));
    }

    // Only the other project owns the proposed executable. Reject before
    // persisting or replacing the first window's working adapter.
    hosts[1].1 = std::env::temp_dir();
    assert!(apply_adapters(next, &hosts, || panic!("saved invalid adapter")).is_err());
    hosts[1].1 = path("second");
    for (backend, _) in &hosts {
        assert_eq!(active(backend), Some(alpha.clone()));
    }
    assert!(
        apply_adapters(next, &hosts, || {
            Err(CoreError::Internal("preferences write failed".into()))
        })
        .is_err()
    );
    apply_adapters(next, &hosts, || {
        for (backend, _) in &hosts {
            assert_eq!(active(backend), Some(alpha.clone()));
        }
        Ok(())
    })
    .unwrap();
    for (backend, _) in &hosts {
        assert_eq!(active(backend), Some(beta.clone()));
    }
    apply_adapters("", &hosts, || Ok(())).unwrap();
    assert!(hosts.iter().all(|(backend, _)| active(backend).is_none()));
}

#[test]
fn switching_adapters_only_invalidates_account_bound_work() {
    for (kind, local) in [
        (Job::Debug, true),
        (Job::Local, true),
        (Job::Account, false),
        (Job::Report, false),
        (Job::AutomaticMapping, false),
    ] {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut state = State {
            account: Some("old".into()),
            app: Some(app()),
            pending: Some(Action::Sync),
            auto_upload: true,
            operation: Some(Operation {
                kind,
                receiver: Arc::new(Mutex::new(mpsc::channel().1)),
                cancel: cancel.clone(),
                report: None,
            }),
            ..Default::default()
        };
        state.adapter_changed();
        assert!(state.account.is_none() && state.app.is_none() && state.pending.is_none());
        assert!(!state.auto_upload);
        assert_eq!(state.operation.is_some(), local);
        assert_eq!(cancel.load(Ordering::Acquire), !local);
    }
}
