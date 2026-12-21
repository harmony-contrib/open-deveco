//! ohpm-rs produces dist/index.d.ts plus one dist/<ABI>/lib<name>.so per target.
use super::*;
use tools::ohos::{Bindings, Producer};

fn library(root: &Path) -> CoreResult<String> {
    let raw = fs::read_to_string(root.join("Cargo.toml")).map_err(tools::failure)?;
    let manifest = toml::from_str::<toml::Table>(&raw).map_err(tools::failure)?;
    let name = |table: &str| {
        manifest
            .get(table)
            .and_then(|node| node.get("name"))
            .and_then(|name| name.as_str())
    };
    name("lib")
        .or_else(|| name("package"))
        .map(|s| s.replace('-', "_"))
        .ok_or_else(|| {
            CoreError::InvalidInput("select a named Cargo package to generate bindings".into())
        })
}

pub(super) fn generate(
    manager: &RustOhosManager,
    job: &mut LanguageBuildRequest<'_>,
) -> CoreResult<LanguageBuildReport> {
    ohos::check_paths(job.root, job.toolchain, &["Cargo.toml"])?;
    let profile = Profile::load(job.root, job.toolchain)?;
    let bindings = Bindings::prepare(job.root, &profile, &library(job.root)?, Producer::Rust)?;
    let mut report = manager.run_build(job)?;
    if report.success
        && let Some(bindings) = bindings
    {
        bindings.publish(job, &mut report)?;
    }
    Ok(report)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn explicit_generation_runs_one_repeatable_arch_build_and_publishes_only_its_library() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let host = ws.join("entry");
        let root = ws.join("native");
        fs::create_dir_all(&host).unwrap();
        fs::create_dir_all(&root).unwrap();
        fs::write(
            ws.join("build-profile.json5"),
            "{modules:[{srcPath:'./entry'}]}",
        )
        .unwrap();
        fs::write(
            host.join("oh-package.json5"),
            "{// keep\ndependencies:{other:'1'}}",
        )
        .unwrap();
        fs::write(
            host.join("build-profile.json5"),
            "{buildOption:{externalNativeOptions:{abiFilters:['x86_64','arm64-v8a','x86_64']}}}",
        )
        .unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname='api-test'\n[lib]\nname='demo'",
        )
        .unwrap();
        let bin = ws.join("ohpm-rs");
        fs::write(
            &bin,
            r#"#!/bin/sh
set -e
test "$1" = build
test "$2" = --arch && test "$3" = x86_64
test "$4" = --arch && test "$5" = arm64
printf 'build\n' >> runs
mkdir -p dist/x86_64 dist/arm64-v8a
cp x64 dist/x86_64/libdemo.so
cp arm64 dist/arm64-v8a/libdemo.so
cp arm64 dist/arm64-v8a/libunrelated.so
echo "export function add(): number" > dist/index.d.ts
"#,
        )
        .unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        for (file, machine) in [("x64", 62), ("arm64", 183)] {
            let mut elf = [0; 20];
            elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
            elf[16] = 3;
            elf[18] = machine;
            fs::write(root.join(file), elf).unwrap();
        }
        let settings = ToolchainSettings {
            native_workspace: Some(ws.into()),
            ohpm_path: Some(bin.display().to_string()),
            ..Default::default()
        };
        let args = RustOhosManager
            .build_command_preview(&root, &settings)
            .unwrap();
        assert_eq!(args[1..6], ["build", "--arch", "x86_64", "--arch", "arm64"]);
        let mut job = LanguageBuildRequest {
            root: &root,
            toolchain: &settings,
            cancel: &Default::default(),
            output: &mut |_| {},
        };
        assert!(RustOhosManager.run_build(&mut job).unwrap().success);
        assert!(!host.join("libs").exists());
        for _ in 0..2 {
            let report = RustOhosManager.generate_bindings(&mut job).unwrap();
            assert!(report.success);
            for target in ["arm64-v8a", "x86_64"] {
                let lib = host.join("libs").join(target).join("libdemo.so");
                assert!(lib.is_file() && report.artifacts.contains(&lib));
                assert!(!lib.with_file_name("libunrelated.so").exists());
            }
        }
        assert!(host.join("types/libdemo/index.d.ts").is_file());
        let manifest = fs::read_to_string(host.join("oh-package.json5")).unwrap();
        assert!(
            manifest.contains("// keep")
                && manifest.contains("libdemo.so")
                && manifest.contains("file:./types/libdemo")
        );
        fs::write(
            host.join("oh-package.json5"),
            "{dependencies:{'libdemo.so':'^1'}}",
        )
        .unwrap();
        assert!(RustOhosManager.generate_bindings(&mut job).is_err());
        assert_eq!(
            fs::read_to_string(root.join("runs")).unwrap(),
            "build\n".repeat(3)
        );
    }
}
