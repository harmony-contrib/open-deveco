//! End-to-end Zed `.wasm` + LSP stdio child-process lifecycle integration test.
//! Spawns `current_exe() --mock-language-server` via resolved plugin commands.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{stdin, stdout},
    path::Path,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, Instant},
};

use open_deveco_core::{
    LanguageId, LspService, PluginLspInstallationStatus, PluginLspProvider, TextPosition,
    TextRange, ToolchainSettings,
    plugin::{PluginService, host::PluginUiEvent},
};
use open_deveco_lsp::{
    LspManager,
    jsonrpc::{read_lsp_frame, write_lsp_frame},
};
use open_deveco_plugin::{
    PluginHost,
    zed_runtime::{
        ZedHostCallbacks, ZedHttpHandler, ZedHttpRequest, ZedHttpResponseData,
        ZedHttpResponseStreamData, workdir_path,
    },
};
use serde_json::{Value, json};

fn api_version_custom(major: u16, minor: u16, patch: u16) -> String {
    let bytes = [
        major.to_be_bytes()[0],
        major.to_be_bytes()[1],
        minor.to_be_bytes()[0],
        minor.to_be_bytes()[1],
        patch.to_be_bytes()[0],
        patch.to_be_bytes()[1],
    ];
    let mut out = String::new();
    for b in bytes {
        out.push_str(&format!("\\{b:02x}"));
    }
    out
}

const SHIM_MEM_WAT: &str = r#"
    (core module $mem_mod
        (memory (export "memory") 2)
        (global $hp (mut i32) (i32.const 16384))
        (func (export "realloc") (param $old i32) (param $old_sz i32) (param $align i32) (param $new_sz i32) (result i32)
            (local $mask i32)
            (local $ptr i32)
            (local.set $mask (i32.sub (local.get $align) (i32.const 1)))
            (local.set $ptr (i32.and (i32.add (global.get $hp) (local.get $mask)) (i32.xor (local.get $mask) (i32.const -1))))
            (global.set $hp (i32.add (local.get $ptr) (local.get $new_sz)))
            (local.get $ptr))
    )
    (core instance $mem (instantiate $mem_mod))
"#;

struct AllowHttp;
impl ZedHttpHandler for AllowHttp {
    fn fetch(
        &self,
        _req: &ZedHttpRequest,
        _deadline: Instant,
        _cancel: &AtomicBool,
    ) -> Result<ZedHttpResponseData, String> {
        Ok(ZedHttpResponseData {
            headers: vec![],
            body: b"stamp-ok".to_vec(),
        })
    }

    fn fetch_stream(
        &self,
        _req: &ZedHttpRequest,
        _deadline: Instant,
        _cancel: &AtomicBool,
    ) -> Result<ZedHttpResponseStreamData, String> {
        Ok(ZedHttpResponseStreamData {
            headers: vec![],
            reader: Box::new(std::io::Cursor::new(b"stamp-ok".to_vec())),
        })
    }
}

fn build_primary_wasm(binary_name: &str) -> Vec<u8> {
    let esc = api_version_custom(0, 8, 0);
    let bin_len = binary_name.len();
    wat::parse_str(format!(
        r#"(component
            (type $dl-t (enum "bzip2" "bzip2-tar" "gzip" "gzip-tar" "zip" "uncompressed"))
            (import "downloaded-file-type" (type $dl-type (eq $dl-t)))
            (type $ls-t (variant (case "none") (case "downloading") (case "checking-for-update") (case "failed" string)))
            (import "language-server-installation-status" (type $ls-status (eq $ls-t)))
            (import "worktree" (type $wt (sub resource)))
            (import "download-file" (func $dl-file (param "url" string) (param "file-path" string) (param "file-type" $dl-type) (result (result (error string)))))
            (import "set-language-server-installation-status" (func $set-status (param "language-server-name" string) (param "status" $ls-status)))

            (import "zed:extension/process" (instance $proc
                (type $ev-t (list (tuple string string)))
                (type $c-t (record (field "command" string) (field "args" (list string)) (field "env" $ev-t)))
                (export "command" (type $c (eq $c-t)))
            ))
            (alias export $proc "command" (type $cmd))
            (type $range-t (record (field "start" u32) (field "end" u32)))
            (export $range "range" (type $range-t))
            (type $comp-kind-t (variant (case "text") (case "method") (case "function") (case "constructor") (case "field") (case "variable") (case "class") (case "interface") (case "module") (case "property") (case "unit") (case "value") (case "enum") (case "keyword") (case "snippet") (case "color") (case "file") (case "reference") (case "folder") (case "enum-member") (case "constant") (case "struct") (case "event") (case "operator") (case "type-parameter") (case "other" s32)))
            (export $comp-kind "completion-kind" (type $comp-kind-t))
            (type $comp-details-t (record (field "detail" (option string)) (field "description" (option string))))
            (export $comp-details "completion-label-details" (type $comp-details-t))
            (type $ins-fmt-t (variant (case "plain-text") (case "snippet") (case "other" s32)))
            (export $ins-fmt "insert-text-format" (type $ins-fmt-t))
            (type $completion-t (record (field "label" string) (field "label-details" (option $comp-details)) (field "detail" (option string)) (field "kind" (option $comp-kind)) (field "insert-text-format" (option $ins-fmt))))
            (export $completion "completion" (type $completion-t))
            (type $sym-kind-t (variant (case "file") (case "module") (case "namespace") (case "package") (case "class") (case "method") (case "property") (case "field") (case "constructor") (case "enum") (case "interface") (case "function") (case "variable") (case "constant") (case "string") (case "number") (case "boolean") (case "array") (case "object") (case "key") (case "null") (case "enum-member") (case "struct") (case "event") (case "operator") (case "type-parameter") (case "other" s32)))
            (export $sym-kind "symbol-kind" (type $sym-kind-t))
            (type $symbol-t (record (field "kind" $sym-kind) (field "name" string) (field "container-name" (option string))))
            (export $symbol "symbol" (type $symbol-t))
            (type $label-lit-t (record (field "text" string) (field "highlight-name" (option string))))
            (export $label-lit "code-label-span-literal" (type $label-lit-t))
            (type $label-span-t (variant (case "code-range" $range) (case "literal" $label-lit)))
            (export $label-span "code-label-span" (type $label-span-t))
            (type $code-label-t (record (field "code" string) (field "spans" (list $label-span)) (field "filter-range" $range)))
            (export $code-label "code-label" (type $code-label-t))

            {SHIM_MEM_WAT}
            (core func $drop-wt (canon resource.drop $wt))
            (core func $c-dl (canon lower (func $dl-file) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-status (canon lower (func $set-status) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))

            (core module $m
                (@custom "zed:api-version" "{esc}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "h" "drop_wt" (func $drop_wt (param i32)))
                (import "h" "dl" (func $dl (param i32 i32 i32 i32 i32 i32)))
                (import "h" "status" (func $status (param i32 i32 i32 i32 i32)))
                (export "realloc" (func $realloc))

                (data (i32.const 100) "multi") ;; len 5
                (data (i32.const 120) "https://example.invalid/stamp.txt") ;; len 33
                (data (i32.const 160) "stamp.txt") ;; len 9
                (data (i32.const 180) "{binary_name}")
                (data (i32.const 210) "--mock-language-server") ;; len 22
                (data (i32.const 240) "ZED_LSP_ENV") ;; len 11
                (data (i32.const 260) "from-zed-command") ;; len 16
                (data (i32.const 280) "{{\"primary\":true,\"nested\":{{\"fromPrimary\":1}}}}") ;; len 43
                (data (i32.const 340) "{{\"demo\":{{\"mode\":\"primary\",\"count\":1}}}}") ;; len 37
                (data (i32.const 400) "fn demo()") ;; len 9
                (data (i32.const 420) "fn ") ;; len 3
                (data (i32.const 430) "keyword") ;; len 7
                (data (i32.const 440) "demo") ;; len 4
                (data (i32.const 450) "title") ;; len 5

                (func (export "init"))
                (func (export "ls_cmd") (param i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (call $status (i32.const 100) (i32.const 5) (i32.const 2) (i32.const 0) (i32.const 0))
                    (call $status (i32.const 100) (i32.const 5) (i32.const 1) (i32.const 0) (i32.const 0))
                    (call $dl (i32.const 120) (i32.const 33) (i32.const 160) (i32.const 9) (i32.const 5) (i32.const 600))
                    (if (i32.ne (i32.load (i32.const 600)) (i32.const 0))
                        (then
                            (i32.store (i32.const 700) (i32.const 1))
                            (i32.store (i32.const 704) (i32.load (i32.const 604)))
                            (i32.store (i32.const 708) (i32.load (i32.const 608)))
                            (return (i32.const 700))))
                    (call $status (i32.const 100) (i32.const 5) (i32.const 0) (i32.const 0) (i32.const 0))
                    (i32.store (i32.const 620) (i32.const 210))
                    (i32.store (i32.const 624) (i32.const 22))
                    (i32.store (i32.const 640) (i32.const 240))
                    (i32.store (i32.const 644) (i32.const 11))
                    (i32.store (i32.const 648) (i32.const 260))
                    (i32.store (i32.const 652) (i32.const 16))
                    (i32.store (i32.const 700) (i32.const 0))
                    (i32.store (i32.const 704) (i32.const 180))
                    (i32.store (i32.const 708) (i32.const {bin_len}))
                    (i32.store (i32.const 712) (i32.const 620))
                    (i32.store (i32.const 716) (i32.const 1))
                    (i32.store (i32.const 720) (i32.const 640))
                    (i32.store (i32.const 724) (i32.const 1))
                    (i32.const 700))

                (func (export "init_opts") (param i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 752) (i32.const 0))
                    (i32.store (i32.const 756) (i32.const 1))
                    (i32.store (i32.const 760) (i32.const 280))
                    (i32.store (i32.const 764) (i32.const 43))
                    (i32.const 752))

                (func (export "ws_cfg") (param i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 780) (i32.const 0))
                    (i32.store (i32.const 784) (i32.const 1))
                    (i32.store (i32.const 788) (i32.const 340))
                    (i32.store (i32.const 792) (i32.const 37))
                    (i32.const 780))

                (func (export "labels") (param i32 i32 i32 i32) (result i32)
                    (i32.store (i32.const 900) (i32.const 1))
                    (i32.store (i32.const 904) (i32.const 420))
                    (i32.store (i32.const 908) (i32.const 3))
                    (i32.store (i32.const 912) (i32.const 1))
                    (i32.store (i32.const 916) (i32.const 430))
                    (i32.store (i32.const 920) (i32.const 7))

                    (i32.store (i32.const 924) (i32.const 1))
                    (i32.store (i32.const 928) (i32.const 440))
                    (i32.store (i32.const 932) (i32.const 4))
                    (i32.store (i32.const 936) (i32.const 1))
                    (i32.store (i32.const 940) (i32.const 450))
                    (i32.store (i32.const 944) (i32.const 5))

                    (i32.store (i32.const 948) (i32.const 0))
                    (i32.store (i32.const 952) (i32.const 7))
                    (i32.store (i32.const 956) (i32.const 9))

                    (i32.store (i32.const 980) (i32.const 1))
                    (i32.store (i32.const 984) (i32.const 400))
                    (i32.store (i32.const 988) (i32.const 9))
                    (i32.store (i32.const 992) (i32.const 900))
                    (i32.store (i32.const 996) (i32.const 3))
                    (i32.store (i32.const 1000) (i32.const 3))
                    (i32.store (i32.const 1004) (i32.const 7))

                    (i32.store (i32.const 1020) (i32.const 0))
                    (i32.store (i32.const 1024) (i32.const 980))
                    (i32.store (i32.const 1028) (i32.const 1))
                    (i32.const 1020))
            )
            (core instance $i (instantiate $m
                (with "mem" (instance $mem))
                (with "h" (instance
                    (export "drop_wt" (func $drop-wt))
                    (export "dl" (func $c-dl))
                    (export "status" (func $c-status))))))
            (func (export "init-extension") (canon lift (core func $i "init")))
            (func (export "language-server-command") (param "language-server-id" string) (param "worktree" (borrow $wt))
                (result (result $cmd (error string)))
                (canon lift (core func $i "ls_cmd") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "language-server-initialization-options") (param "language-server-id" string) (param "worktree" (borrow $wt))
                (result (result (option string) (error string)))
                (canon lift (core func $i "init_opts") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "language-server-workspace-configuration") (param "language-server-id" string) (param "worktree" (borrow $wt))
                (result (result (option string) (error string)))
                (canon lift (core func $i "ws_cfg") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "labels-for-completions") (param "language-server-id" string) (param "completions" (list $completion))
                (result (result (list (option $code-label)) (error string)))
                (canon lift (core func $i "labels") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "labels-for-symbols") (param "language-server-id" string) (param "symbols" (list $symbol))
                (result (result (list (option $code-label)) (error string)))
                (canon lift (core func $i "labels") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap()
}

fn build_companion_wasm() -> Vec<u8> {
    let esc = api_version_custom(0, 8, 0);
    wat::parse_str(format!(
        r#"(component
            (import "worktree" (type $wt (sub resource)))
            {SHIM_MEM_WAT}
            (core func $drop-wt (canon resource.drop $wt))
            (core module $m
                (@custom "zed:api-version" "{esc}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "h" "drop_wt" (func $drop_wt (param i32)))
                (export "realloc" (func $realloc))
                (data (i32.const 100) "{{\"nested\":{{\"fromExtra\":2}}}}") ;; len 26
                (data (i32.const 150) "{{\"demo\":{{\"mode\":\"merged\",\"extra\":\"yes\"}}}}") ;; len 40
                (func (export "init"))
                (func (export "add_init") (param i32 i32 i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 300) (i32.const 0))
                    (i32.store (i32.const 304) (i32.const 1))
                    (i32.store (i32.const 308) (i32.const 100))
                    (i32.store (i32.const 312) (i32.const 26))
                    (i32.const 300))
                (func (export "add_ws") (param i32 i32 i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 340) (i32.const 0))
                    (i32.store (i32.const 344) (i32.const 1))
                    (i32.store (i32.const 348) (i32.const 150))
                    (i32.store (i32.const 352) (i32.const 40))
                    (i32.const 340))
            )
            (core instance $i (instantiate $m (with "mem" (instance $mem)) (with "h" (instance (export "drop_wt" (func $drop-wt))))))
            (func (export "init-extension") (canon lift (core func $i "init")))
            (func (export "language-server-additional-initialization-options") (param "language-server-id" string) (param "target-language-server-id" string) (param "worktree" (borrow $wt))
                (result (result (option string) (error string)))
                (canon lift (core func $i "add_init") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "language-server-additional-workspace-configuration") (param "language-server-id" string) (param "target-language-server-id" string) (param "worktree" (borrow $wt))
                (result (result (option string) (error string)))
                (canon lift (core func $i "add_ws") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap()
}

fn mock_server() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = stdin().lock();
    let mut out = stdout().lock();
    let mut docs = BTreeMap::<String, String>::new();
    let mut ws_config: Option<Value> = None;
    let mut init_opts: Value = Value::Null;
    let env_val = std::env::var("ZED_LSP_ENV").unwrap_or_default();
    let pid = std::process::id();

    while let Some(msg) = read_lsp_frame(&mut input)? {
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            if msg.get("id").and_then(Value::as_i64) == Some(9001) {
                ws_config = msg.get("result").cloned();
            }
            continue;
        };
        let id = msg.get("id").cloned();
        let params = &msg["params"];
        match method {
            "initialize" => {
                init_opts = params["initializationOptions"].clone();
                assert_eq!(
                    params["capabilities"]["workspace"]["configuration"],
                    json!(true)
                );
                let result = json!({
                    "capabilities": {
                        "textDocumentSync": 1,
                        "completionProvider": { "resolveProvider": true },
                        "documentSymbolProvider": true,
                        "workspaceSymbolProvider": true,
                        "codeActionProvider": true
                    }
                });
                write_lsp_frame(
                    &mut out,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                )?;
            }
            "initialized" => {
                write_lsp_frame(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": 9001,
                        "method": "workspace/configuration",
                        "params": { "items": [{ "section": "demo.mode" }, { "section": "demo.extra" }] }
                    }),
                )?;
            }
            "textDocument/didOpen" => {
                let uri = params["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let lang = params["textDocument"]["languageId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                docs.insert(uri, lang);
            }
            "textDocument/completion" => {
                while ws_config.is_none() {
                    let Some(reply_msg) = read_lsp_frame(&mut input)? else {
                        break;
                    };
                    if reply_msg.get("id").and_then(Value::as_i64) == Some(9001) {
                        ws_config = reply_msg.get("result").cloned();
                    } else if reply_msg.get("method").and_then(Value::as_str)
                        == Some("textDocument/didOpen")
                    {
                        let p = &reply_msg["params"];
                        let u = p["textDocument"]["uri"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned();
                        let l = p["textDocument"]["languageId"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned();
                        docs.insert(u, l);
                    }
                }
                let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                let lang = docs.get(uri).cloned().unwrap_or_default();
                let cfg_str = serde_json::to_string(&ws_config).unwrap_or_default();
                let init_str = serde_json::to_string(&init_opts).unwrap_or_default();
                let result = json!({
                    "items": [{
                        "label": "demo",
                        "kind": 3,
                        "detail": format!("pid={pid};lang={lang};env={env_val};init={init_str};cfg={cfg_str}")
                    }]
                });
                write_lsp_frame(
                    &mut out,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                )?;
            }
            "completionItem/resolve" => {
                let mut item = params.clone();
                item["documentation"] = json!("resolved-from-mock");
                write_lsp_frame(
                    &mut out,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": item }),
                )?;
            }
            "textDocument/documentSymbol" => {
                let range = json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 4 } });
                let result = json!([{
                    "name": "demo",
                    "kind": 12,
                    "range": range,
                    "selectionRange": range
                }]);
                write_lsp_frame(
                    &mut out,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                )?;
            }
            "workspace/symbol" => {
                let uri = docs.keys().next().cloned().unwrap_or_default();
                let range = json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 4 } });
                let result = json!([{
                    "name": "demo",
                    "kind": 12,
                    "containerName": format!("pid:{pid}"),
                    "location": { "uri": uri, "range": range }
                }]);
                write_lsp_frame(
                    &mut out,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                )?;
            }
            "textDocument/codeAction" => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                let edit = json!({
                    "changes": {
                        uri: [{
                            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
                            "newText": "// fixed\n"
                        }]
                    }
                });
                let result = json!([
                    { "title": "QuickFix Action", "kind": "quickfix.import", "edit": edit },
                    { "title": "Refactor Action", "kind": "refactor.rewrite", "edit": edit }
                ]);
                write_lsp_frame(
                    &mut out,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                )?;
            }
            "shutdown" => {
                write_lsp_frame(
                    &mut out,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": Value::Null }),
                )?;
            }
            "exit" => break,
            _ => {
                if id.is_some() {
                    write_lsp_frame(
                        &mut out,
                        &json!({ "jsonrpc": "2.0", "id": id, "result": Value::Null }),
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn install_executable_copy(target: &Path) {
    let exe = std::env::current_exe().unwrap();
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    if fs::hard_link(&exe, target).is_err() {
        fs::copy(&exe, target).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(target).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(target, perms).unwrap();
    }
}

fn run_e2e() {
    let profile = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let host = Arc::new(PluginHost::open(profile.path().to_path_buf()).unwrap());

    let bin_name = if cfg!(windows) {
        "mock-lsp.exe"
    } else {
        "mock-lsp"
    };
    let primary_wasm = build_primary_wasm(bin_name);
    let companion_wasm = build_companion_wasm();

    let pkg_dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(pkg_dir.path().join("languages/alpha")).unwrap();
    fs::create_dir_all(pkg_dir.path().join("languages/beta")).unwrap();
    fs::write(
        pkg_dir.path().join("extension.toml"),
        "id = \"zed.e2e-multi\"\nname = \"E2E Multi LSP\"\nversion = \"0.1.0\"\nschema_version = 1\n\
         languages = [\"languages/alpha\", \"languages/beta\"]\n\
         [language_servers.multi]\nname = \"Multi LSP\"\n\
         languages = [\"AlphaLang\", \"BetaLang\"]\n\
         language_ids = { \"AlphaLang\" = \"alpha-wire\", \"BetaLang\" = \"beta-wire\" }\n\
         code_action_kinds = [\"quickfix\"]\n",
    )
    .unwrap();
    fs::write(
        pkg_dir.path().join("languages/alpha/config.toml"),
        "name = \"AlphaLang\"\npath_suffixes = [\"alpha\"]\n",
    )
    .unwrap();
    fs::write(
        pkg_dir.path().join("languages/beta/config.toml"),
        "name = \"BetaLang\"\npath_suffixes = [\"beta\"]\n",
    )
    .unwrap();
    fs::write(pkg_dir.path().join("extension.wasm"), &primary_wasm).unwrap();
    let primary_id = host.install(pkg_dir.path()).unwrap();

    let extra_dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(extra_dir.path()).unwrap();
    fs::write(
        extra_dir.path().join("extension.toml"),
        "id = \"zed.e2e-extra\"\nname = \"E2E Extra\"\nversion = \"0.1.0\"\nschema_version = 1\nauthors = [\"E2E Test\"]\n",
    )
    .unwrap();
    fs::write(extra_dir.path().join("extension.wasm"), &companion_wasm).unwrap();
    host.install(extra_dir.path()).unwrap();

    let workdir = workdir_path(profile.path(), &primary_id).unwrap();
    install_executable_copy(&workdir.join(bin_name));

    let lsp = Arc::new(LspManager::with_plugins(host.clone()).with_lsp_provider(host.clone()));
    let root = ws
        .path()
        .canonicalize()
        .unwrap_or_else(|_| ws.path().to_path_buf());
    lsp.configure_workspace(&root, &ToolchainSettings::default());

    let alpha_path = root.join("main.alpha");
    let beta_path = root.join("widget.beta");
    fs::write(&alpha_path, "demo").unwrap();
    fs::write(&beta_path, "demo").unwrap();

    // 1. Subscribe before Step 1 so we observe both unapproved warmup attempts
    //    (background open_document + synchronous complete) finish winding down
    //    before granting approval and reopening the document in Step 2.
    let seen_statuses = Arc::new(Mutex::new(Vec::new()));
    let status_log = Arc::clone(&seen_statuses);
    host.subscribe_status(Arc::new(move |pid, srv, st| {
        status_log
            .lock()
            .unwrap()
            .push((pid.to_owned(), srv.to_owned(), st.clone()));
    }));

    // Fail-closed before host approval callback is granted.
    lsp.open_document(&alpha_path, LanguageId::Plugin, "demo")
        .unwrap();
    let denied = lsp.complete(&alpha_path, "demo", TextPosition::default());
    assert!(
        denied.is_err(),
        "expected fail-closed denial without approval"
    );

    // Wait until Step 1's background open_document warmup AND synchronous complete
    // have both emitted Downloading and completed TaskHub cleanup before flipping approval.
    let step1_deadline = Instant::now() + Duration::from_secs(15);
    let mut finished_tasks = 0usize;
    while Instant::now() < step1_deadline {
        for event in host.drain_ui_events() {
            if let PluginUiEvent::Task(task) = event
                && !task.active
            {
                finished_tasks += 1;
            }
        }
        let downloading_count = seen_statuses
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, _, s)| matches!(s, PluginLspInstallationStatus::Downloading))
            .count();
        if finished_tasks >= 2 && downloading_count >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        finished_tasks >= 2,
        "expected both unapproved warmup attempts to finish before approval; finished_tasks={finished_tasks}, statuses={:?}",
        *seen_statuses.lock().unwrap()
    );
    seen_statuses.lock().unwrap().clear();

    // 2. Grant approval and record live installation statuses & TaskHub events.
    let callbacks = ZedHostCallbacks {
        http: Arc::new(AllowHttp),
        approval: Some(Arc::new(|_| true)),
        ..Default::default()
    };
    host.set_zed_host_callbacks(callbacks);
    let _ = host.drain_ui_events();

    // Reopen document after granting approval -> triggers asynchronous lazy startup.
    lsp.close_document(&alpha_path).unwrap();
    lsp.open_document(&alpha_path, LanguageId::Plugin, "demo()")
        .unwrap();

    // Wait for lazy warmup -> CheckingForUpdate -> Downloading -> None -> didOpen.
    // If Step 1's background thread had not yet dropped ResetInFlight on the initial
    // open_document call, reopen once after no Step 2 status arrives within 250ms.
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut last_open = Instant::now();
    let mut saw_none = false;
    while Instant::now() < deadline {
        let is_empty = {
            let log = seen_statuses.lock().unwrap();
            if log
                .iter()
                .any(|(_, _, s)| matches!(s, PluginLspInstallationStatus::None))
            {
                saw_none = true;
                break;
            }
            log.is_empty()
        };
        if is_empty && last_open.elapsed() >= Duration::from_millis(250) {
            lsp.close_document(&alpha_path).unwrap();
            lsp.open_document(&alpha_path, LanguageId::Plugin, "demo()")
                .unwrap();
            last_open = Instant::now();
        } else {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    assert!(
        saw_none,
        "expected live status notifications during lazy open_document warmup; seen_statuses={:?}",
        *seen_statuses.lock().unwrap()
    );

    let tasks: Vec<_> = host
        .drain_ui_events()
        .into_iter()
        .filter_map(|e| match e {
            PluginUiEvent::Task(t) => Some(t),
            _ => None,
        })
        .collect();
    assert!(
        !tasks.is_empty(),
        "expected TaskHub progress events for LSP download"
    );

    // 3. Open second language (.beta) declared by the same server; verify shared PID + CodeLabel.
    lsp.open_document(&beta_path, LanguageId::Plugin, "demo")
        .unwrap();

    let alpha_comps = lsp
        .complete_labeled(&alpha_path, "demo()", TextPosition::default())
        .unwrap();
    let beta_comps = lsp
        .complete_labeled(&beta_path, "demo", TextPosition::default())
        .unwrap();
    assert_eq!(alpha_comps.len(), 1);
    assert_eq!(beta_comps.len(), 1);

    let (alpha_item, alpha_label) = &alpha_comps[0];
    let (beta_item, _) = &beta_comps[0];
    assert_eq!(alpha_item.label, "fn demo()");
    assert_eq!(alpha_item.filter_text.as_deref(), Some("demo"));
    assert_eq!(alpha_item.insert_text.as_deref(), Some("demo"));
    assert_eq!(
        alpha_label.as_ref().unwrap().rendered_spans(),
        vec![
            ("fn ".to_owned(), Some("keyword".to_owned())),
            ("demo".to_owned(), Some("title".to_owned())),
            ("()".to_owned(), None),
        ]
    );

    // Resolve completion even though CodeLabel updated item.label!
    let resolved = lsp
        .resolve_completion(&alpha_path, "demo()", alpha_item)
        .unwrap();
    assert_eq!(
        resolved.documentation.as_deref(),
        Some("resolved-from-mock")
    );

    let alpha_detail = alpha_item.detail.as_deref().unwrap();
    let beta_detail = beta_item.detail.as_deref().unwrap();
    assert!(alpha_detail.contains("lang=alpha-wire"), "{alpha_detail}");
    assert!(beta_detail.contains("lang=beta-wire"), "{beta_detail}");
    assert!(
        alpha_detail.contains("env=from-zed-command"),
        "{alpha_detail}"
    );
    assert!(
        alpha_detail.contains("\"primary\":true") && alpha_detail.contains("\"fromExtra\":2"),
        "{alpha_detail}"
    );
    assert!(
        alpha_detail.contains("[\"merged\",\"yes\"]"),
        "{alpha_detail}"
    );

    let extract_pid = |detail: &str| -> String {
        detail
            .split(';')
            .find_map(|part| part.strip_prefix("pid="))
            .unwrap()
            .to_owned()
    };
    let pids: BTreeSet<String> = [extract_pid(alpha_detail), extract_pid(beta_detail)]
        .into_iter()
        .collect();
    assert_eq!(
        pids.len(),
        1,
        "multiple languages under same server must share ONE process"
    );

    // 4. code_action_kinds = ["quickfix"] filters out refactor actions.
    let actions = lsp
        .code_actions(&alpha_path, "demo()", TextRange::default())
        .unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].title, "QuickFix Action");
    assert_eq!(actions[0].kind.as_deref(), Some("quickfix.import"));

    // 5. Document symbols & workspace symbols both receive CodeLabels.
    let doc_syms = lsp.document_symbols_labeled(&alpha_path, "demo()").unwrap();
    assert_eq!(doc_syms.len(), 1);
    assert_eq!(doc_syms[0].1.as_ref().unwrap().text(), "fn demo()");

    let ws_syms = lsp.workspace_symbols_labeled("demo").unwrap();
    assert!(!ws_syms.is_empty());
    assert!(
        ws_syms
            .iter()
            .any(|(_, lbl)| lbl.as_ref().is_some_and(|l| l.text() == "fn demo()"))
    );

    lsp.shutdown().unwrap();
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--mock-language-server") {
        mock_server().unwrap();
        return;
    }
    run_e2e();
}
