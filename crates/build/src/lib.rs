//! `open-deveco-build` 独立构建与签名流水线模块。
//!
//! 内嵌 ohpm-core，统一封装 `arkdown`、`restool` 外部进程调度与基于 `hapsigner` 的纯 Rust 签名流水线，
//! 支持流式输出采集、结构化诊断解析、取消与超时控制。

mod adapter;
mod analyzer;
mod arkdown;
mod arkui_x;
mod build_runner;
mod cloud;
mod hot_reload;
mod hvigor;
mod ohpm_rs;
mod paccheck;
pub mod parser;
mod release;
mod reload;
mod runner;
mod service;
pub mod signing;
mod sync;
mod whitescan;

pub use build_runner::BuildRunner;

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use open_deveco_core::{
        BuildRequest, BuildService, BuildTarget, CoreError, DiagnosticSeverity, ToolchainSettings,
    };

    use super::*;

    pub(super) fn temp_workspace(tag: &str) -> PathBuf {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_build_{tag}_{uniq}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_arkdown_arkts_and_tsc_diagnostics() {
        let root = Path::new("/workspace/MyApp");
        let lines = vec![
            "ERROR: ArkTS:ERROR File: entry/src/main/ets/pages/Index.ets:12:5".to_owned(),
            " Property 'unknownProp' does not exist on type 'Index'.".to_owned(),
            "/workspace/MyApp/entry/src/main/ets/entryability/EntryAbility.ets(8,3): error TS2304: Cannot find name 'badVar'".to_owned(),
            "WARN: ArkTS:WARN File: entry/src/main/ets/pages/Index.ets:4:1: Unused import".to_owned(),
        ];
        let diags = parser::parse_diagnostics(root, &lines);
        assert_eq!(diags.len(), 3);
        assert_eq!(
            diags[0].file,
            PathBuf::from("/workspace/MyApp/entry/src/main/ets/pages/Index.ets")
        );
        assert_eq!(diags[0].line, 12);
        assert_eq!(diags[0].column, 5);
        assert_eq!(diags[0].severity, DiagnosticSeverity::Error);
        assert!(diags[0].message.contains("unknownProp"));

        assert_eq!(diags[1].line, 8);
        assert_eq!(diags[1].column, 3);
        assert_eq!(diags[1].code.as_deref(), Some("TS2304"));

        assert_eq!(diags[2].severity, DiagnosticSeverity::Warning);
        assert_eq!(diags[2].line, 4);
    }

    #[test]
    fn reads_arkdown_native_checker_messages() {
        let diagnostics = parser::parse_diagnostics(Path::new("/workspace"), &[
            "entry/src/Index.ets:7:12 TS28007 11706010#Unsupported".into(),
            "[arkdown:warn] ArkTS native checker warning module=entry diagnostic=entry/src/Main.ets:1:5 TS28040 Function may throw".into(),
        ]);
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics[0].code.as_deref(), Some("TS28007"));
        assert_eq!(diagnostics[1].severity, DiagnosticSeverity::Warning);
        assert_eq!(
            diagnostics[1].file,
            Path::new("/workspace/entry/src/Main.ets")
        );
    }

    #[test]
    fn parses_signing_configs_and_discovers_artifacts() {
        let root = temp_workspace("sign_art");
        fs::write(
            root.join("build-profile.json5"),
            r#"{
              "app": {
                "signingConfigs": [
                  {
                    "name": "default",
                    "type": "HarmonyOS",
                    "material": {
                      "storeFile": "sign/app.p12",
                      "keyAlias": "debugKey",
                      "signAlg": "SHA256withECDSA",
                      "profile": "sign/app.p7b",
                      "certpath": "sign/app.cer"
                    }
                  }
                ]
              }
            }"#,
        )
        .unwrap();
        let cfgs = signing::parse_signing_configs(&root).unwrap();
        assert_eq!(cfgs.len(), 1);
        assert_eq!(cfgs[0].name, "default");
        assert_eq!(cfgs[0].key_alias.as_deref(), Some("debugKey"));
        assert_eq!(
            cfgs[0].store_file.as_ref().unwrap(),
            &root.join("sign/app.p12")
        );

        let out_dir = root.join("entry/build/default/outputs/default");
        fs::create_dir_all(&out_dir).unwrap();
        let req = BuildRequest {
            workspace_root: root.clone(),
            module_name: "entry".into(),
            product_name: "default".into(),
            target_name: "default".into(),
            sign: true,
            ..Default::default()
        };
        let unsigned = out_dir.join("entry-default-unsigned.hap");
        let signed = out_dir.join("entry-default-signed.hap");
        fs::write(&unsigned, b"unsigned").unwrap();
        assert_eq!(
            parser::discover_artifact(&req, &[], UNIX_EPOCH),
            Some(unsigned.clone())
        );
        fs::write(&signed, b"signed").unwrap();
        assert_eq!(
            parser::discover_artifact(&req, &[], UNIX_EPOCH),
            Some(signed)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_arkdown_returns_clear_process_error() {
        let root = temp_workspace("missing");
        let runner = BuildRunner::new();
        let err = runner
            .run_build(&BuildRequest {
                workspace_root: root.clone(),
                module_name: "entry".to_owned(),
                product_name: "default".to_owned(),
                target: Some(BuildTarget::Hap),
                sign: false,
                toolchain: ToolchainSettings {
                    arkdown_path: Some(root.join("missing-executable").display().to_string()),
                    ..Default::default()
                },
                ..Default::default()
            })
            .expect_err("missing arkdown should return descriptive error");
        assert!(matches!(err, CoreError::ProcessFailed(_)));
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(all(unix, test))]
mod process_tests {
    use super::BuildRunner;
    use open_deveco_core::{
        BuildMode, BuildRequest, BuildService, BuildTarget, BuildTask, ToolchainSettings,
    };
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};

    #[test]
    fn configured_shim_preserves_the_arkdown_invocation_name() {
        let root = super::tests::temp_workspace("shim");
        let shim = script(&root, "package-shim", "exit 0");
        let alias = root.join("arkdown");
        std::os::unix::fs::symlink(shim, &alias).unwrap();
        let tools = ToolchainSettings {
            arkdown_path: Some(alias.display().to_string()),
            ..Default::default()
        };
        assert_eq!(BuildRunner::resolve_arkdown(&tools, &[]).unwrap(), alias);
        fs::remove_dir_all(root).unwrap();
    }

    fn script(root: &Path, name: &str, body: &str) -> String {
        let p = root.join(name);
        fs::write(&p, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p.display().to_string()
    }

    #[test]
    fn runs_clean_build_sync_and_resource_tool_without_a_wrapper() {
        let root = super::tests::temp_workspace("arkdown pipeline");
        let runner = BuildRunner::new();
        let arkdown = script(
            &root,
            "arkdown",
            r#"
echo "$*" >> calls
case "$1" in
 clean) test ! -f fail-clean ;;
 build)
    test "$RAYON_NUM_THREADS" = 3
    test "$CMAKE_BUILD_PARALLEL_LEVEL" = 3
    dir='libs/my lib/build/pro/outputs/lite'
    mkdir -p "$dir"
    echo LIB > "$dir/lib.har"
    echo 'Build outputs (1):'
    echo "  $dir/lib.har"
    ;;
 check) echo checked ;;
 *) exit 12 ;;
esac"#,
        );
        script(&root, "restool", "echo \"restool $*\" >> calls");
        script(&root, "hvigorw", "exit 1");
        let mut req = BuildRequest {
            workspace_root: root.clone(),
            module_name: "lib".into(),
            module_root: Some(root.join("libs/my lib")),
            product_name: "pro".into(),
            target_name: "lite".into(),
            task: BuildTask::Rebuild,
            build_mode: BuildMode::Release,
            target: Some(BuildTarget::Har),
            extra_args: vec!["--coverage".into()],
            toolchain: ToolchainSettings {
                arkdown_path: Some(arkdown),
                disable_build_cache: true,
                build_jobs: std::num::NonZeroU16::new(3),
                ..Default::default()
            },
            ..Default::default()
        };
        let report = runner.run_build(&req).unwrap();
        assert!(report.success);
        assert_eq!(
            report.artifact.unwrap().output_path,
            root.join("libs/my lib/build/pro/outputs/lite/lib.har")
        );
        req.task = BuildTask::Clean;
        let clean = runner.run_build(&req).unwrap();
        assert!(clean.success && clean.artifact.is_none());
        fs::write(
            root.join("oh-package.json5"),
            "{name:'root',version:'1.0.0'}",
        )
        .unwrap();
        assert!(runner.run_sync_for(&req).unwrap().success);
        assert!(
            runner
                .run_restool(&root, &["-v".into()], &req.toolchain)
                .unwrap()
                .success
        );
        fs::write(root.join("fail-clean"), "").unwrap();
        req.task = BuildTask::Rebuild;
        assert!(!runner.run_build(&req).unwrap().success);
        let calls = fs::read_to_string(root.join("calls")).unwrap();
        let lines = calls.lines().collect::<Vec<_>>();
        assert_eq!(lines[0], "clean --project .");
        assert!(lines[1].contains("--mode release"));
        assert!(lines[1].ends_with("--module lib --no-cache --coverage"));
        assert_eq!(
            lines[2..],
            [
                "clean --project .",
                "check --project . --module lib --target har",
                "restool -v",
                "clean --project ."
            ]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ignores_stale_signed_outputs_and_never_falls_back_when_signing_fails() {
        let root = super::tests::temp_workspace("stale");
        let runner = BuildRunner::new();
        let dir = root.join("entry/build/default/outputs/default");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("entry-signed.hap"), "old").unwrap();
        fs::write(
            root.join("build-profile.json5"),
            "{app:{products:[{name:'default'}]}}",
        )
        .unwrap();
        let tool = script(
            &root,
            "arkdown",
            r#"
out=entry/build/default/outputs/default/entry-unsigned.hap
echo now > "$out"
echo "Build outputs (1):"
echo "  $out"
echo "Build outputs (0):" >&2"#,
        );
        let mut req = BuildRequest {
            workspace_root: root.clone(),
            toolchain: ToolchainSettings {
                arkdown_path: Some(tool),
                ..Default::default()
            },
            ..Default::default()
        };
        let report = runner.run_build(&req).unwrap();
        assert!(!report.artifact.unwrap().signed);
        assert!(report.logs.iter().any(|line| line == "Build outputs (0):"));
        req.sign = true;
        assert!(
            runner
                .run_build(&req)
                .unwrap_err()
                .to_string()
                .contains("Assign a signing config")
        );
        req.sign = false;
        script(&root, "arkdown", "echo 'Build outputs (0):'");
        assert!(runner.run_build(&req).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn build_before_hook_vetoes_build_and_sync_before_invoking_tools() {
        use open_deveco_core::plugin::{
            Catalog, Extension, POINT_IDE_EVENTS, PluginInfo, PluginService, Request, Response,
        };
        struct VetoPlugins(Catalog);
        impl PluginService for VetoPlugins {
            fn catalog(&self) -> std::sync::Arc<Catalog> {
                std::sync::Arc::new(self.0.clone())
            }
            fn invoke(&self, _request: Request) -> Result<Response, String> {
                Ok(Response {
                    data: serde_json::json!({
                        "allow": false,
                        "reason": "Pre-build policy check failed"
                    }),
                    ..Default::default()
                })
            }
        }
        let catalog = Catalog {
            generation: 1,
            plugins: vec![PluginInfo {
                id: "guard".into(),
                enabled: true,
                permissions: vec!["extension.ide.events".into()],
                ..Default::default()
            }],
            extensions: vec![Extension {
                id: "guard.build".into(),
                plugin_id: "guard".into(),
                point: POINT_IDE_EVENTS.into(),
                version: 1,
                executable: true,
                config: serde_json::json!({"events": ["build.before"]}),
            }],
            ..Default::default()
        };
        let runner = BuildRunner::new().with_plugins(std::sync::Arc::new(VetoPlugins(catalog)));
        let root = super::tests::temp_workspace("veto");
        let req = BuildRequest {
            workspace_root: root.clone(),
            module_name: "entry".into(),
            toolchain: ToolchainSettings {
                arkdown_path: Some(root.join("missing-arkdown").display().to_string()),
                ..Default::default()
            },
            ..Default::default()
        };
        let build_err = runner.run_build(&req).unwrap_err();
        assert!(
            build_err
                .to_string()
                .contains("Pre-build policy check failed")
        );
        let sync_err = runner.run_sync_for(&req).unwrap_err();
        assert!(
            sync_err
                .to_string()
                .contains("Pre-build policy check failed")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn allows_dynamic_hvigorfile_signing_and_redacts_password_env() {
        let root = super::tests::temp_workspace("dynamic-hvigor-sign");
        let runner = BuildRunner::new();
        let dir = root.join("entry/build/default/outputs/default");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            root.join("build-profile.json5"),
            "{app:{signingConfigs:[],products:[{name:'default',signingConfig:'default'}]}}",
        )
        .unwrap();
        // Static boilerplate hvigorfile.ts must still be rejected before invoking arkdown.
        fs::write(
            root.join("hvigorfile.ts"),
            "import { appTasks } from '@ohos/hvigor-ohos-plugin';\nexport default { system: appTasks, plugins: [] };\n",
        )
        .unwrap();
        let tool = script(
            &root,
            "arkdown",
            r#"
echo "store=$OHOS_STORE_PASSWORD key=$OHOS_KEY_PASSWORD"
out=entry/build/default/outputs/default/entry-unsigned.hap
echo now > "$out"
echo "Build outputs (1):"
echo "  $out""#,
        );
        let req = BuildRequest {
            workspace_root: root.clone(),
            sign: true,
            environment: vec![
                ("OHOS_STORE_PASSWORD".into(), "super-secret-store".into()),
                ("OHOS_KEY_PASSWORD".into(), "super-secret-key".into()),
            ],
            toolchain: ToolchainSettings {
                arkdown_path: Some(tool),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(!crate::signing::has_dynamic_signing_script(&root));
        assert!(
            runner
                .run_build(&req)
                .unwrap_err()
                .to_string()
                .contains(crate::signing::MISSING_SIGNING_CONFIG)
        );

        // Dynamic hvigorfile.ts injecting signingConfigs is delegated to arkdown/hvigor
        // with `--sign` even when the Build request does not set `req.sign`.
        fs::write(
            root.join("hvigorfile.ts"),
            r#"
import { getNode } from '@ohos/hvigor';
import { appTasks, OhosAppContext, OhosPluginId } from '@ohos/hvigor-ohos-plugin';
export default { system: appTasks, plugins: [] };
const rootNode = getNode(__filename);
rootNode.afterNodeEvaluate(node => {
  const ctx = node.getContext(OhosPluginId.OHOS_APP_PLUGIN) as OhosAppContext;
  const opt = ctx.getBuildProfileOpt();
  opt['app']['signingConfigs'] = [{ name: 'default', type: 'HarmonyOS', material: {} }];
  ctx.setBuildProfileOpt(opt);
});
"#,
        )
        .unwrap();
        let arg_tool = script(
            &root,
            "arkdown",
            r#"
echo "args=$*"
echo "store=$OHOS_STORE_PASSWORD key=$OHOS_KEY_PASSWORD"
out=entry/build/default/outputs/default/entry-unsigned.hap
echo now > "$out"
echo "Build outputs (1):"
echo "  $out""#,
        );
        let unsigned_req = BuildRequest {
            sign: false,
            toolchain: ToolchainSettings {
                arkdown_path: Some(arg_tool),
                ..Default::default()
            },
            ..req.clone()
        };
        assert!(crate::signing::has_dynamic_signing_script(&root));
        // An unsigned package produced under dynamic signing must fail instead of silently succeeding.
        let err = runner.run_build(&unsigned_req).unwrap_err();
        assert!(
            err.to_string().contains("0.1.10+"),
            "unexpected error: {err}"
        );
        let output = runner.drain_output().join("\n");
        assert!(
            output.contains("--sign"),
            "expected --sign to be passed for dynamic signing build: {output}"
        );
        assert!(
            !output.contains("super-secret-store") && !output.contains("super-secret-key"),
            "password leaked in build logs: {output}"
        );
        let _ = fs::remove_dir_all(root);
    }
}
