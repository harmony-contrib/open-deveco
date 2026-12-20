use super::*;
use open_deveco_core::{BuildService, SigningProvider, cloud::CloudRuntime};
use std::fs;

fn fixture(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    fs::write(&path, b"not a real program").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    path
}

#[test]
fn selection_requires_a_host_executable_and_keeps_the_previous_adapter_on_error() {
    let tmp = tempfile::tempdir().unwrap();
    let workspace = tmp.path().join("app");
    fs::create_dir(&workspace).unwrap();
    let local = fixture(&workspace, "project.exe");
    let host = fixture(tmp.path(), "host adapter.exe");
    let runner = BuildRunner::new();
    let adapter = runner.agc_adapter().unwrap();
    let cloud = runner.cloud_runtime().unwrap();
    let signing = runner.signing_provider().unwrap();
    assert!(cloud.provider().is_none() && signing.remote().is_none());
    adapter
        .validate(host.to_str().unwrap(), &workspace)
        .unwrap();
    assert!(adapter.active_path().is_none());
    adapter
        .configure(host.to_str().unwrap(), &workspace)
        .unwrap();
    for invalid in [
        Path::new("project.exe"),
        &local,
        tmp.path(),
        &tmp.path().join("missing.exe"),
    ] {
        let path = invalid.to_str().unwrap();
        assert!(adapter.validate(path, &workspace).is_err());
        assert!(adapter.configure(path, &workspace).is_err());
        assert_eq!(adapter.active_path().unwrap(), host.canonicalize().unwrap());
        assert!(cloud.provider().is_some() && signing.remote().is_some());
    }
    fs::write(workspace.join("build-profile.json5"), "{}").unwrap();
    // A checkout is not a trusted fallback even before a project is open.
    let startup = BuildRunner::new().with_agc_settings("", Some(local));
    assert!(startup.provider().is_none() && startup.remote().is_none());
    adapter.configure("", &workspace).unwrap();
    assert!(cloud.provider().is_none() && signing.remote().is_none());
    assert!(runner.cloud_runtime().is_some() && runner.signing_provider().is_some());
}

#[cfg(unix)]
#[test]
fn linked_or_nonexecutable_workspace_candidates_never_run() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    fs::create_dir(&root).unwrap();
    let runner = BuildRunner::new();
    let linked = tmp.path().join("linked");
    let tool = tmp.path().join("host");
    let local = fixture(&root, "tool");
    symlink(&local, &linked).unwrap();
    assert!(runner.validate(linked.to_str().unwrap(), &root).is_err());
    fs::write(&tool, "#!/bin/sh\nexit 0\n").unwrap();
    assert!(runner.validate(tool.to_str().unwrap(), &root).is_err());
    let tool = fixture(tmp.path(), "host");
    runner.configure(tool.to_str().unwrap(), &root).unwrap();
    fs::remove_file(&tool).unwrap();
    symlink(&local, &tool).unwrap();
    assert!(check_selected(&runner.active_path().unwrap()).is_err());
}

#[cfg(unix)]
fn mock(dir: &Path, name: &str, signature: u8) -> PathBuf {
    let path = fixture(dir, name);
    let script = r#"#!/bin/sh
set -eu
cat >/dev/null
echo "$1" >> calls
case "$1" in
    cloud-account) echo '{"ok":true,"result":{"label":"LABEL"}}';;
    sign) echo '{"signature":[NUMBER]}';;
    *) exit 1;;
esac
"#;
    fs::write(
        &path,
        script
            .replace("LABEL", name)
            .replace("NUMBER", &signature.to_string()),
    )
    .unwrap();
    path
}

#[cfg(unix)]
#[test]
fn hot_swap_restores_the_launch_environment_and_unloads_a_missing_fallback() {
    let tmp = tempfile::tempdir().unwrap();
    let root = Path::new("");
    let fallback = mock(tmp.path(), "launch", 1);
    let configured = mock(tmp.path(), "settings override", 2);
    let calls = tmp.path().join("calls");
    let runner =
        BuildRunner::new().with_agc_settings(configured.to_str().unwrap(), Some(fallback.clone()));
    let remote = runner.remote().unwrap();
    let provider = runner.provider().unwrap();
    // No adapter probes or invented release requests.
    assert!(matches!(
        remote.provision("t", "a.b", "p"),
        Err(CoreError::NotImplemented(_))
    ));
    assert!(!calls.exists());
    let cancel = AtomicBool::new(false);
    assert_eq!(
        provider.account(&cancel).unwrap().as_deref(),
        Some("settings override")
    );
    assert_eq!(remote.sign("key", &[0], "alg").unwrap(), [2]);

    let in_flight = runner.adapters.snapshot().signer.unwrap();
    runner.configure("", root).unwrap();
    assert_eq!(
        provider.account(&cancel).unwrap().as_deref(),
        Some("launch")
    );
    assert_eq!(remote.sign("key", &[0], "alg").unwrap(), [1]);
    assert_eq!(in_flight.sign("key", &[0], "alg").unwrap(), [2]);
    fs::remove_file(&fallback).unwrap();
    runner.configure("", root).unwrap();
    assert!(runner.provider().is_none() && runner.remote().is_none());
    assert!(provider.account(&cancel).is_err());
    assert!(remote.sign("key", &[0], "alg").is_err());
    assert_eq!(
        fs::read_to_string(calls).unwrap(),
        "cloud-account\nsign\ncloud-account\nsign\nsign\n"
    );
}

#[test]
fn explicit_invalid_startup_preference_never_silently_switches_accounts() {
    let temp = tempfile::tempdir().unwrap();
    let fallback = fixture(temp.path(), "external.exe");
    let runner = BuildRunner::new().with_agc_settings("relative.exe", Some(fallback.clone()));
    assert!(runner.active_path().is_none());
    runner.configure("", Path::new("")).unwrap();
    assert_eq!(runner.active_path(), Some(fallback.canonicalize().unwrap()));
}

#[test]
fn independent_runners_do_not_install_prepared_providers_early() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    fs::create_dir(&root).unwrap();
    let selected = fixture(temp.path(), "configured.exe");
    let local = fixture(&root, "local.exe");
    let first = BuildRunner::new();
    let second = BuildRunner::new();
    let prepare =
        |runner: &BuildRunner, root: &Path| runner.validate(local.to_str().unwrap(), root);
    assert!(prepare(&first, Path::new("")).is_ok());
    assert!(prepare(&second, &root).is_err());
    let value = selected.to_str().unwrap();
    let a = first.prepare(value, Path::new("")).unwrap();
    let b = second.prepare(value, &root).unwrap();
    assert_eq!(a.path, b.path);
    assert!(first.provider().is_none() && second.remote().is_none());
    (a.apply)();
    (b.apply)();
    for runner in [&first, &second] {
        assert_eq!(runner.active_path(), Some(selected.canonicalize().unwrap()));
        assert!(runner.provider().is_some() && runner.remote().is_some());
        drop(runner.prepare("", &root).unwrap());
        assert!(runner.provider().is_some() && runner.remote().is_some());
    }
}
