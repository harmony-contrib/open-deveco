//! The configured adapter owns AGC credentials. No cloud request is made
//! while discovering projects, scanning files or starting the workbench.
use crate::{
    BuildRunner,
    runner::{self, cloud::Process},
};
use open_deveco_core::{CoreError, CoreResult, cloud::*};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

fn invalid(msg: &str) -> CoreError {
    CoreError::InvalidInput(msg.into())
}

const HANDLER: &str = r#"
const fs = require('node:fs');
const reply = result => process.stdout.write(JSON.stringify(result) + '\n');
console.log = console.info = console.debug = console.error;
(async () => {
  const event = JSON.parse(fs.readFileSync(0, 'utf8'));
  const mod = require(process.cwd() + '/index.js');
  const handler = mod.handler || mod.main || mod.default || mod;
  if (typeof handler !== 'function') throw new Error('Export handler or main');
  const result = await handler(event, { functionName: require('node:path').basename(process.cwd()) });
  reply({ ok: true, result: result === undefined ? null : result });
})().catch(error => reply({ ok: false, message: String(error.message).slice(0, 2048) }));
"#;

fn function_path(root: &Path, name: &str) -> CoreResult<PathBuf> {
    if name.is_empty()
        || name.len() > 128
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return Err(invalid("Invalid function name"));
    }
    let dir = root.join("CloudProgram/cloudfunctions").join(name);
    let index = dir.join("index.js");
    if index.canonicalize().as_deref().ok() != Some(&index) || !index.is_file() {
        return Err(invalid("Expected a local cloud function entry point"));
    }
    Ok(dir)
}

impl CloudRuntime for BuildRunner {
    fn provider(&self) -> Option<&dyn Agc> {
        self.cloud_cli.as_ref().map(|_| self as &dyn Agc)
    }
    fn invoke(
        &self,
        request: &Invocation,
        cancel: Arc<AtomicBool>,
        on_inspector: &mut dyn FnMut(Inspector) -> CoreResult<()>,
    ) -> CoreResult<String> {
        if request.body.len() > 256 * 1024 {
            return Err(invalid("Request exceeds 256 KiB"));
        }
        let input: Value =
            serde_json::from_str(&request.body).map_err(|_| invalid("Enter valid request JSON"))?;
        let root = request
            .root
            .canonicalize()
            .map_err(|_| invalid("Missing workspace"))?;
        let cwd = function_path(&root, &request.function)?;
        let node = runner::resolve_executable(
            request.toolchain.node_path.as_deref(),
            if cfg!(windows) {
                &["node.exe"]
            } else {
                &["node"]
            },
            &[],
        )
        .and_then(|path| path.canonicalize().ok())
        .filter(|p| !p.starts_with(&root))
        .ok_or_else(|| invalid("Configure a Node.js executable outside the workspace"))?;
        let mut args = Vec::new();
        if request.debug {
            args.push("--inspect-brk=127.0.0.1:0");
        }
        args.extend(["-e", HANDLER]);
        let output = Process {
            program: &node,
            cwd: &cwd,
            args: &args,
            timeout: Duration::from_secs(if request.debug { 600 } else { 30 }),
        }
        .run(input, &cancel, request.debug.then_some(on_inspector))?;
        if output["ok"] != true {
            return Err(CoreError::ProcessFailed(
                output["message"]
                    .as_str()
                    .unwrap_or("Cloud function failed")
                    .into(),
            ));
        }
        serde_json::to_string_pretty(&output["result"])
            .map_err(|_| invalid("Invalid function response"))
    }
}
impl BuildRunner {
    /// Host-only choice. Never resolve an adapter using project files or PATH.
    pub fn with_cloud_cli(mut self, cli: PathBuf) -> Self {
        if cli.is_absolute() && cli.is_file() {
            self.cloud_cli = cli.canonicalize().ok();
        }
        self
    }
    fn cloud_call(
        &self,
        operation: &'static str,
        data: Value,
        cancel: &AtomicBool,
    ) -> CoreResult<Value> {
        let cli = self
            .cloud_cli
            .as_ref()
            .ok_or_else(|| invalid("Configure OPEN_DEVECO_AGC_CLI"))?;
        let parent = cli
            .parent()
            .ok_or_else(|| invalid("Invalid cloud adapter"))?;
        let mut response = Process {
            program: cli,
            cwd: parent,
            args: &[operation],
            timeout: Duration::from_secs(120),
        }
        .run(data, cancel, None)?;
        if response["ok"] != true {
            return Err(CoreError::ProcessFailed(format!(
                "AGC adapter rejected {operation}"
            )));
        }
        Ok(response["result"].take())
    }
}
fn label(v: &Value) -> CoreResult<String> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or_else(|| invalid("Invalid AGC label"))
}
impl CredentialStore for BuildRunner {
    fn account(&self, cancel: &AtomicBool) -> CoreResult<Option<String>> {
        let v = self.cloud_call("cloud-account", json!({}), cancel)?;
        if v.is_null() {
            Ok(None)
        } else {
            label(&v["label"]).map(Some)
        }
    }
    fn sign_in(&self, cancel: &AtomicBool) -> CoreResult<String> {
        label(&self.cloud_call("cloud-sign-in", json!({}), cancel)?["label"])
    }
    fn sign_out(&self, cancel: &AtomicBool) -> CoreResult<()> {
        self.cloud_call("cloud-sign-out", json!({}), cancel)
            .map(drop)
    }
}
// The IDE supplies a workspace root while inventory paths are native.
// Accept the Windows verbatim alias only when it names this exact root.
fn native_workspace(root: &Path) -> CoreResult<PathBuf> {
    let native = root
        .canonicalize()
        .map_err(|_| invalid("Missing workspace"))?;
    if native != root
        && open_deveco_core::path::to_posix_rel_path(&native, root).as_deref() != Some("")
    {
        return Err(invalid("Linked cloud workspace"));
    }
    Ok(native)
}

fn checked(path: &Path) -> CoreResult<&Path> {
    if path.canonicalize().as_deref().ok() != Some(path) {
        return Err(invalid("Missing or linked cloud resource"));
    }
    Ok(path)
}
fn payload_file(file: &Path) -> CoreResult<&Path> {
    let meta = checked(file)?
        .symlink_metadata()
        .map_err(|_| invalid("Missing cloud file"))?;
    if !meta.is_file() {
        return Err(invalid("Expected a regular cloud file"));
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return Err(invalid("Linked cloud files cannot be uploaded"));
    }
    Ok(file)
}
// Fail before invoking the external adapter if a resource tree could lead
// outside its declared scope. The adapter must enforce this again at read time.
fn check_tree(path: &Path, cancel: &AtomicBool) -> CoreResult<()> {
    let mut paths = vec![path.to_path_buf()];
    let mut count = 0;
    while let Some(path) = paths.pop() {
        if cancel.load(Ordering::Acquire) {
            return Err(invalid("Cloud upload cancelled"));
        }
        let meta = checked(&path)?
            .symlink_metadata()
            .map_err(|_| invalid("Unreadable cloud resource"))?;
        if meta.is_dir() {
            for item in fs::read_dir(&path).map_err(|_| invalid("Unreadable cloud directory"))? {
                count += 1;
                if count > 32768 {
                    return Err(invalid("Too many files in cloud resource"));
                }
                let file = item.map_err(|_| invalid("Unreadable cloud file"))?;
                paths.push(file.path());
            }
        } else {
            payload_file(&path)?;
        }
    }
    Ok(())
}
impl CloudProvider for BuildRunner {
    fn projects(&self, cancel: &AtomicBool) -> CoreResult<Vec<App>> {
        let apps: Vec<App> =
            serde_json::from_value(self.cloud_call("cloud-projects", json!({}), cancel)?)
                .map_err(|_| invalid("Invalid AGC application list"))?;
        let mut ids = std::collections::HashSet::new();
        for app in &apps {
            if !ids.insert(&app.id)
                || [&app.id, &app.name, &app.bundle].iter().any(|s| {
                    s.trim().is_empty() || s.len() > 256 || s.chars().any(char::is_control)
                })
            {
                return Err(invalid("Invalid AGC application"));
            }
        }
        Ok(apps)
    }
    fn deploy(
        &self,
        app: &App,
        root: &Path,
        resource: &Resource,
        cancel: &AtomicBool,
    ) -> CoreResult<()> {
        let root = native_workspace(root)?;
        let cloud = root.join("CloudProgram");
        let expected = match resource.kind {
            Kind::Program => cloud,
            Kind::Function => function_path(&root, &resource.name)?,
            Kind::ObjectType => cloud.join("clouddb/objecttypes"),
            Kind::DataEntry => cloud.join("clouddb/data"),
            Kind::ArkDataUtd => cloud.join("arkdata/utd"),
            Kind::InvokeInterface => return Err(invalid("Cannot deploy a client interface")),
        };
        let path = checked(&resource.path)?;
        let allowed = match resource.kind {
            Kind::Function | Kind::Program => path == expected && path.is_dir(),
            _ => {
                path.is_file()
                    && path.parent() == Some(&expected)
                    && path
                        .file_stem()
                        .is_some_and(|n| n == resource.name.as_str())
                    && path.extension().is_some_and(|e| e == "json")
            }
        };
        if !allowed {
            return Err(invalid("Unexpected cloud resource"));
        }
        check_tree(path, cancel)?;
        self.cloud_call(
            "cloud-deploy",
            json!({"app":app.id,"kind":resource.kind,"path":path}),
            cancel,
        )
        .map(drop)
    }
    fn sync_schema(&self, app: &App, root: &Path, cancel: &AtomicBool) -> CoreResult<()> {
        let path = native_workspace(root)?.join("CloudProgram/clouddb/objecttypes");
        let path = checked(&path)?;
        check_tree(path, cancel)?;
        self.cloud_call(
            "cloud-sync-schema",
            json!({"app":app.id,"path":path}),
            cancel,
        )
        .map(drop)
    }
}
impl ApmProvider for BuildRunner {
    fn faults(&self, app: &App, days: u16, cancel: &AtomicBool) -> CoreResult<Vec<Fault>> {
        serde_json::from_value(self.cloud_call(
            "apm-faults",
            json!({"app":app.id,"days":days}),
            cancel,
        )?)
        .map_err(|_| invalid("Invalid AGC fault list"))
    }
    fn metrics(&self, app: &App, days: u16, cancel: &AtomicBool) -> CoreResult<Vec<Metric>> {
        serde_json::from_value(self.cloud_call(
            "apm-metrics",
            json!({"app":app.id,"days":days}),
            cancel,
        )?)
        .map_err(|_| invalid("Invalid AGC metric list"))
    }
    fn upload_mapping(&self, app: &App, archive: &Path, cancel: &AtomicBool) -> CoreResult<()> {
        let archive = checked(archive)?;
        let map = archive.join("sourceMaps.map");
        let cache = archive.join("nameCache.json");
        let cache = if cache.exists() {
            Some(payload_file(&cache)?)
        } else {
            None
        };
        self.cloud_call(
            "apm-upload-mapping",
            json!({"app":app.id,"sourceMap":payload_file(&map)?,"nameCache":cache}),
            cancel,
        )
        .map(drop)
    }
}
impl AppDistributionProvider for BuildRunner {
    fn upload(
        &self,
        team: &str,
        package: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u8),
    ) -> CoreResult<()> {
        if team.trim().is_empty()
            || team.len() > 256
            || team.chars().any(char::is_control)
            || package.extension().is_none_or(|s| s != "app")
            || !checked(package)?.is_file()
            || cancel.load(Ordering::Acquire)
        {
            return Err(invalid("Select an APP package"));
        }
        let release = self
            .remote
            .as_ref()
            .ok_or_else(|| invalid("No APP preflight and distribution provider"))?;
        progress(0);
        crate::paccheck::archive(package, None)?;
        progress(25);
        if cancel.load(Ordering::Acquire) {
            return Err(invalid("Upload cancelled"));
        }
        if let Some(cli) = &self.cloud_cli {
            crate::signing::distribute(cli, team, package, cancel)?;
        } else {
            release.distribute(team, package)?;
        }
        progress(100);
        Ok(())
    }
    fn review_status(&self, app: &App, cancel: &AtomicBool) -> CoreResult<String> {
        label(&self.cloud_call("cloud-review-status", json!({"app":app.id}), cancel)?["status"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn fixture() -> (tempfile::TempDir, Invocation) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let dir = root.join("CloudProgram/cloudfunctions/hello");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("index.js"),
            "exports.handler = async event => event;\n",
        )
        .unwrap();
        (
            temp,
            Invocation {
                root,
                function: "hello".into(),
                body: r#"{"value":"A B && $()"}"#.into(),
                toolchain: Default::default(),
                debug: false,
            },
        )
    }

    #[test]
    fn cloud_workspace_accepts_native_and_editor_paths_but_rejects_links() {
        let (_temp, request) = fixture();
        let editor = open_deveco_core::path::canonicalize_clean(&request.root).unwrap();
        assert_eq!(native_workspace(&editor).unwrap(), request.root);
        assert_eq!(native_workspace(&request.root).unwrap(), request.root);
        #[cfg(unix)]
        {
            let alias = tempfile::tempdir().unwrap();
            let link = alias.path().join("alias");
            std::os::unix::fs::symlink(&editor, &link).unwrap();
            assert!(native_workspace(&link).is_err());
        }
    }

    #[test]
    fn validates_requests_before_launching_node() {
        let (_temp, mut request) = fixture();
        let runner = BuildRunner::new();
        assert!(runner.provider().is_none());
        let invoke = |request: &Invocation| {
            runner.invoke(request, Default::default(), &mut |_| unreachable!())
        };
        request.function = "../hello".into();
        assert!(invoke(&request).is_err());
        request.function = "hello".into();
        request.body = "{bad}".into();
        assert!(invoke(&request).is_err());
        request.body = "x".repeat(256 * 1024 + 1);
        assert!(invoke(&request).is_err());
    }
    #[test]
    fn parses_only_node_loopback_inspector_announcements() {
        let line =
            "Debugger listening on ws://127.0.0.1:49153/b3fd815a-375f-4de9-94a2-bc81639366bf";
        let parsed = runner::cloud::inspector(line).unwrap();
        assert_eq!(parsed.port, 49153);
        for bad in [
            line.replace("127.0.0.1", "localhost"),
            line.replace("49153", "0"),
            format!("{line}/extra"),
        ] {
            assert!(runner::cloud::inspector(&bad).is_none())
        }
    }
    #[test]
    fn invoke_json_through_stdin_if_node_is_available() {
        let Some(node) = runner::resolve_executable(None, &["node", "node.exe"], &[]) else {
            return;
        };
        let (_temp, mut request) = fixture();
        request.toolchain.node_path = Some(node.to_string_lossy().into_owned());
        let runner = BuildRunner::new();
        let response = runner
            .invoke(&request, Default::default(), &mut |_| unreachable!())
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&response).unwrap(),
            json!({"value":"A B && $()"})
        );
        assert!(
            runner
                .invoke(
                    &request,
                    Arc::new(AtomicBool::new(true)),
                    &mut |_| unreachable!()
                )
                .is_err()
        );
        request.debug = true;
        let mut attached = false;
        let result = runner.invoke(&request, Default::default(), &mut |info| {
            assert_ne!(info.port, 0);
            attached = true;
            Err(invalid("Test disconnect"))
        });
        assert!(attached && result.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn local_adapter_uses_only_named_operations_and_never_prints_raw_failures() {
        use std::os::unix::fs::PermissionsExt;
        let (_temp, request) = fixture();
        let adapter = tempfile::tempdir().unwrap();
        let path = adapter.path().join("mock-agc");
        fs::write(&path,r#"#!/bin/sh
body=$(cat)
case "$1" in
 cloud-account) echo '{"ok":true,"result":{"label":"review"}}';;
 cloud-projects) echo '{"ok":true,"result":[{"id":"one","name":"Notes","bundle":"dev.example.notes"}]}';;
 cloud-deploy) case "$body" in *cloudfunctions/hello*) echo '{"ok":true}' ;; *) exit 3 ;; esac;;
 apm-faults) echo '{"ok":true,"result":[{"kind":"ANR","fingerprint":"abcd","appVersion":"1"}]}';;
 apm-metrics) echo '{"ok":true,"result":[{"name":"CPU","value":25,"unit":"%","timestamp":"12:00"}]}';;
 apm-upload-mapping) echo '{"ok":true}';;
 cloud-review-status) echo '{"ok":true,"result":{"status":"Approved"}}';;
 *) echo '{"ok":false,"message":"private detail"}';;
esac
"#).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let runner = BuildRunner::new().with_cloud_cli(path);
        let agc = runner.provider().unwrap();
        let c = AtomicBool::new(false);
        assert_eq!(agc.account(&c).unwrap().as_deref(), Some("review"));
        let app = agc.projects(&c).unwrap().remove(0);
        let resource = Resource {
            kind: Kind::Function,
            name: request.function,
            path: request.root.join("CloudProgram/cloudfunctions/hello"),
        };
        agc.deploy(&app, &request.root, &resource, &c).unwrap();
        let linked = resource.path.join("linked");
        std::os::unix::fs::symlink(adapter.path(), &linked).unwrap();
        assert!(agc.deploy(&app, &request.root, &resource, &c).is_err());
        fs::remove_file(linked).unwrap();
        fs::hard_link(
            resource.path.join("index.js"),
            resource.path.join("duplicate.js"),
        )
        .unwrap();
        assert!(agc.deploy(&app, &request.root, &resource, &c).is_err());
        assert_eq!(agc.faults(&app, 7, &c).unwrap()[0].app_version, "1");
        assert_eq!(agc.metrics(&app, 7, &c).unwrap()[0].value, 25.);
        assert_eq!(agc.review_status(&app, &c).unwrap(), "Approved");
        let dir = request.root.join("build/releases/1/default/entry");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("sourceMaps.map"), "{}").unwrap();
        agc.upload_mapping(&app, &dir, &c).unwrap();
        assert!(
            !agc.sign_out(&c)
                .unwrap_err()
                .to_string()
                .contains("private detail")
        );
        let package = request.root.join("unsafe.app");
        fs::write(&package, "").unwrap();
        assert!(
            agc.upload("team", &package, &c, &mut |_| unreachable!())
                .is_err()
        );
    }
}
