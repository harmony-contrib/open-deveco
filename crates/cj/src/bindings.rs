//! Publish a validated set of cjpm shared libraries and declarations.
use super::*;
use tools::ohos::{Bindings, Producer};

pub(super) fn generate(
    manager: &CangjieManager,
    job: &mut LanguageBuildRequest<'_>,
) -> CoreResult<LanguageBuildReport> {
    ohos::check_paths(job.root, job.toolchain, &["cjpm.toml"])?;
    let profile = Profile::load(job.root, job.toolchain)?;
    let data = manifest(job.root)?;
    let name = data
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| CoreError::InvalidInput("select a named cjpm package".into()))?;
    if manager.detect_bindings(job.root)?.is_empty() {
        return Err(CoreError::InvalidInput("no @Interop[ArkTS] sources".into()));
    }
    let bindings = Bindings::prepare(job.root, &profile, name, Producer::Cangjie)?
        .ok_or_else(|| CoreError::InvalidInput("missing host module".into()))?;
    let mut report = manager.run_build(job)?;
    if report.success {
        bindings.publish(job, &mut report)?;
    }
    Ok(report)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn cjpm_publishes_typed_dependency_per_abi_without_replacing_user_files() {
        let temp = tempfile::tempdir().unwrap();
        let host = temp.path();
        let root = host.join("src/main/cangjie");
        let bin = host.join("cangjie/bin/cjpm");
        for dir in [bin.parent().unwrap(), &root] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(root.join("cjpm.toml"), "[package]\nname='geo'").unwrap();
        fs::write(
            root.join("geo.cj"),
            "@Interop[ArkTS] public func north(): Int32 { 1 }",
        )
        .unwrap();
        fs::write(
            host.join("build-profile.json5"),
            "{buildOption:{externalNativeOptions:{abiFilters:['arm64-v8a','x86_64']}}}",
        )
        .unwrap();
        let cfg = host.join("oh-package.json5");
        fs::write(&cfg, "{ // keep\nname:'host', dependencies:{foo:'1'}}").unwrap();
        fs::write(&bin,"#!/bin/sh\nset -e\ntest \"$1\" = build\ntest \"$2\" = --target\necho \"$3\" >> triples\nmkdir -p target\nprintf 'export function north(): number;' >target/geo.d.ts\n").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        let settings = ToolchainSettings {
            sdk_path: Some(host.display().to_string()),
            ..Default::default()
        };
        let mut req = LanguageBuildRequest {
            root: &root,
            toolchain: &settings,
            cancel: &false.into(),
            output: &mut |_| {},
        };
        assert!(CangjieManager.generate_bindings(&mut req).is_err());
        assert!(!host.join("types").exists());
        let mut header = [0; 20];
        header[..6].copy_from_slice(b"\x7fELF\x02\x01");
        header[16] = 3;
        for arch in [183, 62] {
            let out = root.join(format!("target/{arch}"));
            fs::create_dir_all(&out).unwrap();
            header[18] = arch;
            fs::write(out.join("libgeo.so"), header).unwrap();
        }
        for _ in 0..2 {
            assert!(CangjieManager.generate_bindings(&mut req).unwrap().success);
        }
        assert_eq!(
            fs::read_to_string(root.join("triples")).unwrap(),
            "aarch64-linux-ohos\nx86_64-linux-ohos\n".repeat(3)
        );
        for arch in ["arm64-v8a", "x86_64"] {
            assert!(host.join("libs").join(arch).join("libgeo.so").exists());
        }
        let text = fs::read_to_string(&cfg).unwrap();
        let value: Value = json5::from_str(&text).unwrap();
        assert_eq!(value["dependencies"]["libgeo.so"], "file:./types/libgeo");
        assert!(text.contains("// keep"));
        assert!(
            fs::read_to_string(host.join("types/libgeo/index.d.ts"))
                .unwrap()
                .contains("north")
        );
        // Even if the previous build left both files, a failure on the second
        // target must not publish stale output from the first successful run.
        fs::write(&bin, "#!/bin/sh\ntest \"$3\" != x86_64-linux-ohos\n").unwrap();
        fs::write(root.join("target/geo.d.ts"), "must not be installed").unwrap();
        assert!(!CangjieManager.generate_bindings(&mut req).unwrap().success);
        assert!(
            fs::read_to_string(host.join("types/libgeo/index.d.ts"))
                .unwrap()
                .contains("north")
        );
        fs::write(&cfg, "{dependencies:{'libgeo.so':'^2'}}").unwrap();
        assert!(CangjieManager.generate_bindings(&mut req).is_err());
    }
}
