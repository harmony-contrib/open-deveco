//! Validate the selected product before running a build script. Check the actual
//! nested packages again before an APP can be signed or reported as successful.
use open_deveco_core::{
    BuildMode, BuildRequest, CoreError, CoreResult, PackageSignature, SigningConfig,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read, Seek},
    path::Path,
};
use zip::ZipArchive;

fn error(reason: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(format!("paccheck: {reason}"))
}
fn load(path: &Path) -> CoreResult<Value> {
    let text = fs::read_to_string(path).map_err(error)?;
    json5::from_str(&text).map_err(|_| error(format!("Invalid {}", path.display())))
}

const KEYS: [&str; 5] = [
    "bundleName",
    "versionCode",
    "versionName",
    "minAPIVersion",
    "targetAPIVersion",
];

#[derive(Default)]
struct Manifests {
    app: BTreeMap<&'static str, Value>,
    entries: BTreeSet<String>,
    modules: BTreeSet<String>,
    bundle_type: Option<String>,
    install_required: Option<String>,
    largest_module: u64,
    total_bytes: u64,
}

impl Manifests {
    fn application(&mut self, app: &Value, name: &str, packed: bool) -> CoreResult<()> {
        if app.get("debug").is_some_and(|v| v != false)
            || app.get("buildMode").is_some_and(|v| v != "release")
        {
            return Err(error(format!(
                "{name}: release requires debug=false and a release build"
            )));
        }
        if let Some(kind) = app["bundleType"].as_str() {
            if self.bundle_type.as_deref().is_some_and(|v| v != kind) {
                return Err(error(format!("{name}: conflicting bundleType")));
            }
            self.bundle_type = Some(kind.to_owned());
        }
        for key in KEYS {
            let Some(value) = app.get(key) else {
                if packed {
                    return Err(error(format!("{name}: missing {key}")));
                }
                continue;
            };
            let valid = match key {
                "bundleName" | "versionName" => {
                    value.as_str().is_some_and(|s| !s.trim().is_empty())
                }
                _ => value.as_u64().is_some(),
            };
            if !valid || self.app.get(key).is_some_and(|v| v != value) {
                return Err(error(format!("{name}: invalid or inconsistent {key}")));
            }
            self.app.insert(key, value.clone());
        }
        Ok(())
    }
    fn check_atomic_service(&self) -> CoreResult<()> {
        if self.bundle_type.as_deref() != Some("atomicService") {
            return Ok(());
        }
        if let Some(module) = &self.install_required {
            return Err(error(format!(
                "{module}: atomic service modules require installationFree=true"
            )));
        }
        if self.largest_module > 2 * 1024 * 1024 {
            return Err(error("Atomic service package exceeds 2 MiB"));
        }
        if self.total_bytes > 10 * 1024 * 1024 {
            return Err(error("Atomic service packages exceed 10 MiB in total"));
        }
        Ok(())
    }

    fn module(&mut self, doc: &Value, path: &str, packed: bool) -> CoreResult<()> {
        let m = &doc["module"];
        let name = m["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| error(format!("{path}: missing module name")))?;
        if !self.modules.insert(name.into()) {
            return Err(error(format!("{name}: duplicate module")));
        }
        self.application(&doc["app"], name, packed)?;
        if m["installationFree"] != true && self.install_required.is_none() {
            self.install_required = Some(name.to_owned());
        }
        match m["type"].as_str() {
            Some("entry") if !packed || path.ends_with(".hap") => {
                let devices = m["deviceTypes"]
                    .as_array()
                    .filter(|d| !d.is_empty())
                    .ok_or_else(|| error(format!("{name}: missing deviceTypes")))?;
                for device in devices {
                    let device = device
                        .as_str()
                        .filter(|d| !d.is_empty())
                        .ok_or_else(|| error("Invalid deviceTypes"))?;
                    if !self.entries.insert(device.into()) {
                        return Err(error(format!("{name}: duplicate entry for {device}")));
                    }
                }
            }
            Some("feature" | "shared") => (),
            _ => return Err(error(format!("{name}: invalid module type"))),
        }
        Ok(())
    }
}

pub(super) fn project(req: &BuildRequest) -> CoreResult<()> {
    if req.build_mode == BuildMode::Debug {
        return Err(error("APP requires release, debug=true is not allowed"));
    }
    let root = req.workspace_root.canonicalize().map_err(error)?;
    let profile = load(&root.join("build-profile.json5"))?;
    let product = profile["app"]["products"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["name"] == req.product_name)
        .ok_or_else(|| error("Unknown product"))?;
    let mut check = Manifests::default();
    let app = root.join("AppScope/app.json5");
    if app.exists() {
        let mut manifest = load(&app)?;
        for key in KEYS {
            if let Some(value) = product.get(key) {
                manifest["app"][key] = value.clone()
            }
        }
        check.application(&manifest["app"], "AppScope", false)?;
    }
    for module in profile["modules"].as_array().into_iter().flatten() {
        if module["targets"].as_array().is_some_and(|targets| {
            !targets.is_empty()
                && targets.iter().all(|t| {
                    t["applyToProducts"].as_array().is_some_and(|list| {
                        !list.is_empty() && !list.iter().any(|p| p == &req.product_name)
                    })
                })
        }) {
            continue;
        }
        let dir = module["srcPath"]
            .as_str()
            .or_else(|| module["name"].as_str())
            .ok_or_else(|| error("Missing srcPath"))?;
        let path = root.join(dir).join("src/main/module.json5");
        // Some Hvigor plugins generate the manifest in a build hook.
        if !path.exists() {
            continue;
        }
        if !path.canonicalize().map_err(error)?.starts_with(&root) {
            return Err(error("Module outside workspace"));
        }
        let doc = load(&path)?;
        if doc["module"]["type"] != "har" {
            check.module(&doc, dir, false)?
        }
    }
    check.check_atomic_service()
}

fn json<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> CoreResult<Value> {
    let file = zip
        .by_name(name)
        .map_err(|_| error(format!("Missing {name}")))?;
    serde_json::from_slice(&crate::analyzer::read(file, 2 * 1024 * 1024).map_err(error)?)
        .map_err(error)
}

pub(super) fn archive(path: &Path, config: Option<&SigningConfig>) -> CoreResult<()> {
    let mut zip = ZipArchive::new(fs::File::open(path).map_err(error)?).map_err(error)?;
    let pack = json(&mut zip, "pack.info")?;
    let app = &pack["summary"]["app"];
    let mut check = Manifests {
        bundle_type: app["bundleType"].as_str().map(str::to_owned),
        ..Default::default()
    };
    check.application(&serde_json::json!({"bundleName":app["bundleName"],"versionCode":app["version"]["code"],"versionName":app["version"]["name"]}),"pack.info",false)?;
    let mut packages = BTreeSet::new();
    for item in pack["packages"]
        .as_array()
        .ok_or_else(|| error("Missing package list"))?
    {
        let name = item["name"]
            .as_str()
            .ok_or_else(|| error("Missing package name"))?;
        if !packages.insert(name) {
            return Err(error(format!("Duplicate package {name}")));
        }
    }
    let expected = config
        .and_then(|c| c.certpath.as_ref())
        .map(|path| crate::signing::certificate(&fs::read(path).map_err(error)?).map(|v| v.sha256))
        .transpose()?;
    let mut signer = None;
    let mut remaining = 512 * 1024 * 1024_u64;
    for i in 0..zip.len() {
        let file = zip.by_index(i).map_err(error)?;
        let name = file.name().map_err(error)?.into_owned();
        let Some((package, "hap" | "hsp")) = name.rsplit_once('.') else {
            continue;
        };
        if !packages.remove(package) {
            return Err(error(format!(
                "{name}: missing or duplicate pack.info entry"
            )));
        }
        remaining = remaining
            .checked_sub(file.size())
            .ok_or_else(|| error("Oversized nested packages"))?;
        let size = file.size();
        check.largest_module = check.largest_module.max(size);
        check.total_bytes += size;
        let data = crate::analyzer::read(file, size).map_err(error)?;
        let mut inner = ZipArchive::new(Cursor::new(&data)).map_err(error)?;
        let manifest = json(&mut inner, "module.json")?;
        check.module(&manifest, &name, true)?;
        let actual = match crate::analyzer::signature(&data).0 {
            PackageSignature::Unsigned => None,
            PackageSignature::Invalid(_) => {
                return Err(error(format!("{name}: invalid signature")));
            }
            PackageSignature::Verified { certificates, .. } => Some(
                certificates
                    .first()
                    .filter(|cert| cert.valid_now)
                    .ok_or_else(|| error("Invalid certificate"))?
                    .sha256
                    .clone(),
            ),
        };
        if signer.as_ref().is_some_and(|prior| prior != &actual)
            || (actual.is_some() && expected.is_some() && actual != expected)
        {
            return Err(error(format!("{name}: inconsistent signing certificate")));
        }
        signer = Some(actual);
    }
    if check.entries.is_empty() || !packages.is_empty() {
        return Err(error("Missing entry HAP or incomplete package list"));
    }
    check.check_atomic_service()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    fn package(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in files {
            writer
                .start_file(
                    *name,
                    zip::write::SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Stored),
                )
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }
    fn manifest() -> Value {
        json!({"app":{"bundleName":"org.example.app","versionCode":1,"versionName":"1.0","debug":false,"minAPIVersion":12,"targetAPIVersion":15},
        "module":{"name":"entry","type":"entry","deviceTypes":["phone"]}})
    }
    #[test]
    fn atomic_service_checks_flags_and_packed_size_limits() {
        const MIB: u64 = 1024 * 1024;
        let mut entry = manifest();
        entry["app"]["bundleType"] = json!("atomicService");
        let mut missing = Manifests::default();
        missing.module(&entry, "entry.hap", true).unwrap();
        assert!(
            missing
                .check_atomic_service()
                .unwrap_err()
                .to_string()
                .contains("installationFree")
        );
        entry["module"]["installationFree"] = json!(true);
        let mut check = Manifests {
            largest_module: 2 * MIB,
            total_bytes: 10 * MIB,
            ..Default::default()
        };
        check.module(&entry, "entry.hap", true).unwrap();
        check.check_atomic_service().unwrap();
        check.largest_module += 1;
        assert!(check.check_atomic_service().is_err());
        check.largest_module -= 1;
        check.total_bytes += 1;
        assert!(check.check_atomic_service().is_err());

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("demo.app");
        let pack = json!({"summary":{"app":{"bundleName":"org.example.app","version":{"code":1,"name":"1.0"}}},"packages":[{"name":"entry"}]});
        let hap = package(&[
            ("module.json", entry.to_string().into_bytes()),
            ("payload", vec![0; 2 * MIB as usize]),
        ]);
        fs::write(
            &path,
            package(&[
                ("pack.info", pack.to_string().into_bytes()),
                ("entry.hap", hap),
            ]),
        )
        .unwrap();
        assert!(
            archive(&path, None)
                .unwrap_err()
                .to_string()
                .contains("2 MiB")
        );
    }

    #[cfg(unix)]
    #[test]
    fn hvigor_assembles_app_in_isolation_and_publishes_verified_output() {
        use open_deveco_core::{
            BuildBackend, BuildService, BuildTarget, BuildTask, SigningProvider,
        };
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let runner = crate::BuildRunner {
            signing_dir: Some(root.join("private")),
            ..Default::default()
        };
        let profile = root.join("build-profile.json5");
        fs::write(&profile,r#"{app:{products:[{name:"demo",signingConfig:"test"}]},modules:[{name:"entry",srcPath:"entry"}]}"#).unwrap();
        let mut settings = runner.settings(&root).unwrap();
        let key = runner.generate_debug("test", "org.example.app").unwrap();
        let expected = runner
            .certificate(key.certpath.as_deref().unwrap())
            .unwrap();
        settings.configs.push(key);
        runner.save(&root, &settings).unwrap();
        let saved = fs::read(&profile).unwrap();
        let pack = json!({"summary":{"app":{"bundleName":"org.example.app","version":{"code":1,"name":"1.0"}}},"packages":[{"name":"entry"}]});
        let hap = package(&[("module.json", manifest().to_string().into_bytes())]);
        fs::write(
            root.join("input.app"),
            package(&[
                ("pack.info", pack.to_string().into_bytes()),
                ("entry.hap", hap),
            ]),
        )
        .unwrap();
        let wrapper = root.join("hvigorw");
        fs::write(
            &wrapper,
            r#"#!/bin/sh
set -eu
case "$*" in *assembleApp) ;; *) exit 13 ;; esac
if grep -q signingConfig build-profile.json5;then exit 14;fi
mkdir -p build/outputs/demo
cp input.app build/outputs/demo/demo-unsigned.app
"#,
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
        let mut req = BuildRequest {
            workspace_root: root.clone(),
            product_name: "demo".into(),
            target: Some(BuildTarget::App),
            task: BuildTask::Build,
            build_mode: BuildMode::Release,
            sign: true,
            ..Default::default()
        };
        req.toolchain.build_backend = BuildBackend::Hvigor;
        let report = runner.run_build(&req).unwrap();
        assert!(report.success, "{:?}", report.logs);
        let result = report.artifact.unwrap();
        assert!(result.signed);
        assert_eq!(
            result.output_path,
            root.join("build/outputs/demo/demo-signed.app")
        );
        assert_eq!(
            runner
                .verify(&result.output_path)
                .unwrap()
                .certificate
                .sha256,
            expected.sha256
        );
        let good = fs::read(&result.output_path).unwrap();
        fs::write(root.join("input.app"), b"broken").unwrap();
        assert!(runner.run_build(&req).is_err());
        assert_eq!(fs::read(result.output_path).unwrap(), good);
        assert_eq!(fs::read(profile).unwrap(), saved);
    }

    #[cfg(unix)]
    #[test]
    fn cloud_distribution_rejects_bad_manifests_before_contacting_the_adapter() {
        use open_deveco_core::cloud::AppDistributionProvider;
        use std::{os::unix::fs::PermissionsExt, sync::atomic::AtomicBool};
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let cli = dir.join("local-adapter");
        fs::write(
            &cli,
            r#"#!/bin/sh
[ "$1" = distribute ] || exit 1
cat >/dev/null
echo "sent" >> calls
echo '{"accepted":true}'
"#,
        )
        .unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
        let runner = crate::BuildRunner {
            signing_dir: Some(dir.join("private")),
            ..Default::default()
        }
        .with_agc_cli(cli.clone())
        .with_cloud_cli(cli);
        let file = dir.join("demo.app");
        let fixture = |entry: Value| {
            let pack = json!({"summary":{"app":{"bundleName":"org.example.app","version":{"code":1,"name":"1.0"}}},"packages":[{"name":"entry"}]});
            let hap = package(&[("module.json", entry.to_string().into_bytes())]);
            fs::write(
                &file,
                package(&[
                    ("pack.info", pack.to_string().into_bytes()),
                    ("entry.hap", hap),
                ]),
            )
            .unwrap();
        };
        let cancel = AtomicBool::new(false);
        let mut wrong = manifest();
        wrong["app"]["debug"] = json!(true);
        fixture(wrong);
        assert!(runner.upload("team", &file, &cancel, &mut |_| {}).is_err());
        assert!(!dir.join("calls").exists());
        fixture(manifest());
        let stopped = AtomicBool::new(false);
        assert!(
            runner
                .upload("team", &file, &stopped, &mut |n| if n == 25 {
                    stopped.store(true, std::sync::atomic::Ordering::Release)
                })
                .is_err()
        );
        assert!(!dir.join("calls").exists());
        let mut progress = vec![];
        runner
            .upload("team", &file, &cancel, &mut |n| progress.push(n))
            .unwrap();
        assert_eq!(progress, [0, 25, 100]);
        assert_eq!(
            fs::read_to_string(dir.join("calls"))
                .unwrap()
                .lines()
                .count(),
            1
        );
    }
    #[test]
    fn nested_delivery_packages_require_consistent_release_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("demo.app");
        let entry = manifest();
        let pack = json!({"summary":{"app":{"bundleName":"org.example.app","version":{"code":1,"name":"1.0"}}},"packages":[{"name":"entry"},{"name":"feature"}]});
        let inspect = |other: &Value| {
            let inner = |doc: &Value| package(&[("module.json", doc.to_string().into_bytes())]);
            fs::write(
                &file,
                package(&[
                    ("pack.info", pack.to_string().into_bytes()),
                    ("entry.hap", inner(&entry)),
                    ("feature.hsp", inner(other)),
                ]),
            )
            .unwrap();
            archive(&file, None)
        };
        let mut feature = entry.clone();
        feature["module"]["name"] = json!("feature");
        feature["module"]["type"] = json!("shared");
        inspect(&feature).unwrap();
        for (key, value) in [
            ("versionCode", json!(2)),
            ("versionName", json!("2.0")),
            ("debug", json!(true)),
            ("bundleName", json!("org.other")),
            ("minAPIVersion", json!(13)),
            ("targetAPIVersion", json!(18)),
        ] {
            let mut bad = feature.clone();
            bad["app"][key] = value;
            let message = inspect(&bad).unwrap_err().to_string();
            assert!(
                message.contains("paccheck") && message.contains(key),
                "{message}"
            );
        }
    }
    #[test]
    fn detect_entry_conflicts_only_for_overlapping_devices() {
        let mut first = Manifests::default();
        let mut doc = manifest();
        first.module(&doc, "entry.hap", true).unwrap();
        doc["module"]["name"] = json!("second");
        doc["module"]["deviceTypes"] = json!(["tablet"]);
        first.module(&doc, "tablet.hap", true).unwrap();
        doc["module"]["name"] = json!("third");
        assert!(
            first
                .module(&doc, "three.hap", true)
                .unwrap_err()
                .to_string()
                .contains("tablet")
        );
    }
    #[test]
    fn preflight_respects_product_selection_before_any_build() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("modules/nested/src/main");
        fs::create_dir_all(&dir).unwrap();
        fs::write(temp.path().join("build-profile.json5"),"{app:{products:[{name:'phone'},{name:'tablet'}]},modules:[{name:'entry',srcPath:'./modules/nested',targets:[{applyToProducts:['tablet']}]}]}").unwrap();
        let mut bad = manifest();
        bad["app"]["debug"] = json!(true);
        fs::write(dir.join("module.json5"), bad.to_string()).unwrap();
        let mut req = BuildRequest {
            workspace_root: temp.path().into(),
            build_mode: BuildMode::Release,
            product_name: "phone".into(),
            ..Default::default()
        };
        project(&req).unwrap();
        req.product_name = "tablet".into();
        assert!(project(&req).unwrap_err().to_string().contains("debug"));
    }
}
