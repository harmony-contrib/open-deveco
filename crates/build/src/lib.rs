//! `open-deveco-build` 独立构建与签名流水线模块。
//!
//! 统一封装 `ohpm`、`hvigorw`、`restool` 外部进程调度与基于 `hapsigner` 的纯 Rust 签名流水线，
//! 支持流式输出采集、结构化诊断解析、取消与超时控制。

mod build_runner;
pub mod parser;
mod runner;
mod service;
pub mod signing;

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

    fn temp_workspace(tag: &str) -> PathBuf {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_build_{tag}_{uniq}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_hvigor_arkts_and_tsc_diagnostics() {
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
        let unsigned = out_dir.join("entry-default-unsigned.hap");
        let signed = out_dir.join("entry-default-signed.hap");
        fs::write(&unsigned, b"unsigned").unwrap();
        assert_eq!(
            parser::discover_artifact(&root, "entry", "default", BuildTarget::Hap),
            Some(unsigned.clone())
        );
        fs::write(&signed, b"signed").unwrap();
        assert_eq!(
            parser::discover_artifact(&root, "entry", "default", BuildTarget::Hap),
            Some(signed)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_hvigorw_returns_clear_process_error() {
        let root = temp_workspace("missing");
        let runner = BuildRunner::new();
        let err = runner
            .run_build(&BuildRequest {
                workspace_root: root.clone(),
                module_name: "entry".to_owned(),
                product_name: "default".to_owned(),
                target: Some(BuildTarget::Hap),
                sign: false,
                toolchain: ToolchainSettings::default(),
            })
            .expect_err("missing hvigorw should return descriptive error");
        assert!(matches!(err, CoreError::ProcessFailed(_)));
        let _ = fs::remove_dir_all(&root);
    }
}
