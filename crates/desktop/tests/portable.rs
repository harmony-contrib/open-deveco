//! Exercise environment overrides in a child so other tests never share a profile.
use std::process::Command;

#[test]
fn headless_profile_is_independent_of_the_launch_directory() {
    let sandbox = tempfile::tempdir().unwrap();
    let profile = sandbox.path().join("配置 profile");
    let cwd = sandbox.path().join("unrelated");
    std::fs::create_dir(&cwd).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_open-deveco"))
        .arg("--headless")
        .current_dir(&cwd)
        .env("OPEN_DEVECO_HOME", &profile)
        .env("XDG_DATA_HOME", sandbox.path().join("xdg-data"))
        .env("XDG_CONFIG_HOME", sandbox.path().join("xdg-config"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(profile.join("data/open-deveco.db").is_file());
    assert!(profile.join("logs").is_dir());
    assert!(!sandbox.path().join("xdg-data/open-deveco").exists());
    assert!(!sandbox.path().join("xdg-config/open-deveco").exists());
    assert!(cwd.read_dir().unwrap().next().is_none());
}
