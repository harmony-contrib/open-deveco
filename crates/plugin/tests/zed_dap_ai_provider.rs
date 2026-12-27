//! End-to-end integration tests for `PluginHost as &dyn PluginDapAiProvider`:
//! Wasmtime Zed runtime bindings, schema path containment, loopback TCP checks,
//! context servers, slash commands, indexed docs providers, and SHA-256 verified
//! OS/Arch `[agent_servers]` downloads.

use flate2::{Compression, write::GzEncoder};
use open_deveco_core::{
    PluginDapAiProvider, PluginDebugConfig, PluginDebugRequest, PluginDebugStartRequest,
    PluginDebugTaskDefinition, PluginTaskTemplate, plugin::PluginService,
};
use open_deveco_plugin::{
    PluginHost,
    zed_runtime::{
        ZedCapabilityKind, ZedHostCallbacks, ZedHttpHandler, ZedHttpRequest, ZedHttpResponseData,
        ZedHttpResponseStreamData, workdir_path,
    },
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    net::{IpAddr, Ipv4Addr},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

#[derive(Default)]
struct MockHttp {
    routes: Mutex<BTreeMap<String, Vec<u8>>>,
    seen: Mutex<Vec<String>>,
}

impl MockHttp {
    fn register(&self, url: &str, body: Vec<u8>) {
        self.routes.lock().unwrap().insert(url.to_owned(), body);
    }

    fn seen_urls(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

impl ZedHttpHandler for MockHttp {
    fn fetch(
        &self,
        req: &ZedHttpRequest,
        _deadline: Instant,
        _cancel: &AtomicBool,
    ) -> Result<ZedHttpResponseData, String> {
        self.seen.lock().unwrap().push(req.url.clone());
        let body = self
            .routes
            .lock()
            .unwrap()
            .get(&req.url)
            .cloned()
            .ok_or_else(|| format!("Unexpected URL {}", req.url))?;
        Ok(ZedHttpResponseData {
            headers: vec![("content-type".into(), "application/octet-stream".into())],
            body,
        })
    }

    fn fetch_stream(
        &self,
        req: &ZedHttpRequest,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<ZedHttpResponseStreamData, String> {
        let data = self.fetch(req, deadline, cancel)?;
        Ok(ZedHttpResponseStreamData {
            headers: data.headers,
            reader: Box::new(std::io::Cursor::new(data.body)),
        })
    }
}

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

fn tar_gz_bytes(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut builder = tar::Builder::new(&mut encoder);
        for (path, data, mode) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(*mode);
            header.set_cksum();
            builder.append_data(&mut header, path, *data).unwrap();
        }
        builder.finish().unwrap();
    }
    encoder.finish().unwrap()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn current_platform_key() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-aarch64",
        ("macos", _) => "darwin-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        ("linux", "x86") => "linux-x86",
        ("linux", _) => "linux-x86_64",
        ("windows", "aarch64") => "windows-aarch64",
        ("windows", "x86") => "windows-x86",
        ("windows", _) => "windows-x86_64",
        _ => "linux-x86_64",
    }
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

fn build_full_provider_wasm() -> Vec<u8> {
    let esc_080 = api_version_custom(0, 8, 0);
    wat::parse_str(format!(
        r#"(component
            (type $range-t (record (field "start" u32) (field "end" u32)))
            (export $range "range" (type $range-t))
            (type $env-vars (list (tuple string string)))
            (type $cmd-t (record (field "command" string) (field "args" (list string)) (field "env" $env-vars)))
            (export $cmd "command" (type $cmd-t))

            (type $slash-cmd-t (record (field "name" string) (field "description" string) (field "tooltip-text" string) (field "requires-argument" bool)))
            (export $slash-cmd "slash-command" (type $slash-cmd-t))
            (type $slash-comp-t (record (field "label" string) (field "new-text" string) (field "run-command" bool)))
            (export $slash-comp "slash-command-argument-completion" (type $slash-comp-t))
            (type $slash-sec-t (record (field "range" $range) (field "label" string)))
            (export $slash-sec "slash-command-output-section" (type $slash-sec-t))
            (type $slash-out-t (record (field "text" string) (field "sections" (list $slash-sec))))
            (export $slash-out "slash-command-output" (type $slash-out-t))

            (import "zed:extension/context-server" (instance $ctx_iface
                (type $ctx-cfg-t (record (field "installation-instructions" string) (field "settings-schema" string) (field "default-settings" string)))
                (export "context-server-configuration" (type $cc (eq $ctx-cfg-t)))
            ))
            (alias export $ctx_iface "context-server-configuration" (type $ctx-cfg))

            (type $ipv4 (tuple u8 u8 u8 u8))
            (type $ipv6 (tuple u16 u16 u16 u16 u16 u16 u16 u16))
            (type $ip-addr-t (variant (case "ipv4" $ipv4) (case "ipv6" $ipv6)))
            (export $ip-addr "ip-address" (type $ip-addr-t))

            (import "zed:extension/dap" (instance $dap_iface
                (type $ip4 (tuple u8 u8 u8 u8))
                (type $ip6 (tuple u16 u16 u16 u16 u16 u16 u16 u16))
                (type $ia-t (variant (case "ipv4" $ip4) (case "ipv6" $ip6)))
                (export "ip-address" (type $ia (eq $ia-t)))
                (type $tt-t (record (field "port" (option u16)) (field "host" (option $ia)) (field "timeout" (option u64))))
                (export "tcp-arguments-template" (type $tt (eq $tt-t)))
                (type $ta-t (record (field "port" u16) (field "host" $ia) (field "timeout" (option u64))))
                (export "tcp-arguments" (type $ta (eq $ta-t)))
                (type $sr-t (enum "launch" "attach"))
                (export "start-debugging-request-arguments-request" (type $sr (eq $sr-t)))
                (type $sa-t (record (field "configuration" string) (field "request" $sr)))
                (export "start-debugging-request-arguments" (type $sa (eq $sa-t)))
                (type $dt-t (record (field "label" string) (field "adapter" string) (field "config" string) (field "tcp-connection" (option $tt))))
                (export "debug-task-definition" (type $dt (eq $dt-t)))
                (type $db-t (record (field "command" (option string)) (field "arguments" (list string)) (field "envs" $env-vars) (field "cwd" (option string)) (field "connection" (option $ta)) (field "request-args" $sa)))
                (export "debug-adapter-binary" (type $db (eq $db-t)))
                (export "resolve-tcp-template" (func (param "template" $tt) (result (result $ta (error string)))))
            ))
            (alias export $dap_iface "start-debugging-request-arguments-request" (type $start-req))
            (alias export $dap_iface "debug-task-definition" (type $dbg-task))
            (alias export $dap_iface "debug-adapter-binary" (type $dap-bin))

            (type $launch-req-t (record (field "program" string) (field "cwd" (option string)) (field "args" (list string)) (field "envs" $env-vars)))
            (export $launch-req "launch-request" (type $launch-req-t))
            (type $attach-req-t (record (field "process-id" (option u32))))
            (export $attach-req "attach-request" (type $attach-req-t))
            (type $dbg-req-t (variant (case "launch" $launch-req) (case "attach" $attach-req)))
            (export $dbg-req "debug-request" (type $dbg-req-t))
            (type $dbg-cfg-t (record (field "label" string) (field "adapter" string) (field "request" $dbg-req) (field "stop-on-entry" (option bool))))
            (export $dbg-cfg "debug-config" (type $dbg-cfg-t))
            (type $task-tpl-t (record (field "label" string) (field "command" string) (field "args" (list string)) (field "env" $env-vars) (field "cwd" (option string))))
            (export $task-tpl "task-template" (type $task-tpl-t))
            (type $build-tpl-payload-t (record (field "locator-name" (option string)) (field "template" $task-tpl)))
            (export $build-tpl-payload "build-task-definition-template-payload" (type $build-tpl-payload-t))
            (type $build-def-t (variant (case "by-name" string) (case "template" $build-tpl-payload)))
            (export $build-def "build-task-definition" (type $build-def-t))
            (type $tcp-tpl-t (record (field "port" (option u16)) (field "host" (option $ip-addr)) (field "timeout" (option u64))))
            (export $tcp-tpl "tcp-arguments-template" (type $tcp-tpl-t))
            (type $dbg-scenario-t (record (field "label" string) (field "adapter" string) (field "build" (option $build-def)) (field "config" string) (field "tcp-connection" (option $tcp-tpl))))
            (export $dbg-scenario "debug-scenario" (type $dbg-scenario-t))

            (import "worktree" (type $wt (sub resource)))
            (import "project" (type $proj (sub resource)))
            (import "key-value-store" (type $kv (sub resource)))
            (import "[method]key-value-store.insert" (func $kv-ins (param "self" (borrow $kv)) (param "key" string) (param "value" string) (result (result (error string)))))

            {SHIM_MEM_WAT}
            (core func $drop-wt (canon resource.drop $wt))
            (core func $drop-proj (canon resource.drop $proj))
            (core func $drop-kv (canon resource.drop $kv))
            (core func $c-tcp (canon lower (func $dap_iface "resolve-tcp-template") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-kv-ins (canon lower (func $kv-ins) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))

            (core module $m
                (@custom "zed:api-version" "{esc_080}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "h" "drop_wt" (func $drop_wt (param i32)))
                (import "h" "drop_proj" (func $drop_proj (param i32)))
                (import "h" "drop_kv" (func $drop_kv (param i32)))
                (import "h" "tcp" (func $tcp (param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i64 i32)))
                (import "h" "kv_ins" (func $kv_ins (param i32 i32 i32 i32 i32 i32)))
                (export "realloc" (func $realloc))

                (data (i32.const 100) "{{\"type\":\"object\"}}") ;; len 17
                (data (i32.const 140) "arg1")                   ;; len 4
                (data (i32.const 160) "slash body text")        ;; len 15
                (data (i32.const 180) "Header")                 ;; len 6
                (data (i32.const 200) "Install readme")         ;; len 14
                (data (i32.const 220) "mcp-bin")                ;; len 7
                (data (i32.const 240) "mock-dap")               ;; len 8
                (data (i32.const 260) "scen-label")             ;; len 10
                (data (i32.const 280) "doc-key")                ;; len 7
                (data (i32.const 300) "doc-val")                ;; len 7
                (data (i32.const 320) "{{\"program\":\"a\"}}")    ;; len 15

                (func (export "init"))

                (func (export "get_dap") (param $in i32) (result i32)
                    (call $drop_wt (i32.load (i32.add (local.get $in) (i32.const 92))))
                    (call $tcp
                        (i32.const 0) (i32.const 0)
                        (i32.const 0) (i32.const 0)
                        (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                        (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                        (i32.const 0) (i64.const 0) (i32.const 400))
                    (if (i32.ne (i32.load (i32.const 400)) (i32.const 0)) (then unreachable))
                    ;; Result<DebugAdapterBinary, string> at 512 (payload at 520, conn at 560, tcp at 568):
                    (i32.store (i32.const 512) (i32.const 0))
                    (i32.store (i32.const 520) (i32.const 1))
                    (i32.store (i32.const 524) (i32.const 240))
                    (i32.store (i32.const 528) (i32.const 8))
                    (i32.store (i32.const 560) (i32.const 1))
                    (i32.store16 (i32.const 568) (i32.load16_u (i32.const 408)))
                    (i32.store8 (i32.const 570) (i32.load8_u (i32.const 410)))
                    (i32.store (i32.const 572) (i32.load (i32.const 412)))
                    (i32.store (i32.const 608) (i32.const 320))
                    (i32.store (i32.const 612) (i32.const 15))
                    (i32.store (i32.const 616) (i32.const 0))
                    (i32.const 512))

                (func (export "req_kind") (param i32 i32 i32 i32) (result i32)
                    (i32.store (i32.const 620) (i32.const 0))
                    (i32.store (i32.const 624) (i32.const 0))
                    (i32.const 620))

                (func (export "cfg_to_scen") (param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)
                    (i32.store (i32.const 704) (i32.const 0))
                    (i32.store (i32.const 712) (i32.const 260))
                    (i32.store (i32.const 716) (i32.const 10))
                    (i32.store (i32.const 720) (i32.const 240))
                    (i32.store (i32.const 724) (i32.const 8))
                    (i32.store (i32.const 728) (i32.const 0))
                    (i32.store (i32.const 788) (i32.const 100))
                    (i32.store (i32.const 792) (i32.const 17))
                    (i32.store (i32.const 800) (i32.const 0))
                    (i32.const 704))

                (func (export "loc_create") (param i32) (result i32)
                    (i32.store (i32.const 840) (i32.const 0))
                    (i32.const 840))

                (func (export "run_loc") (param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)
                    (i32.store (i32.const 880) (i32.const 0))
                    (i32.store (i32.const 884) (i32.const 1))
                    (i32.store (i32.const 888) (i32.const 1))
                    (i32.store (i32.const 892) (i32.const 42))
                    (i32.const 880))

                (func (export "ctx_cmd") (param i32 i32) (param $proj i32) (result i32)
                    (call $drop_proj (local.get $proj))
                    (i32.store (i32.const 920) (i32.const 0))
                    (i32.store (i32.const 924) (i32.const 220))
                    (i32.store (i32.const 928) (i32.const 7))
                    (i32.store (i32.const 932) (i32.const 0))
                    (i32.store (i32.const 936) (i32.const 0))
                    (i32.store (i32.const 940) (i32.const 0))
                    (i32.store (i32.const 944) (i32.const 0))
                    (i32.const 920))

                (func (export "ctx_cfg") (param i32 i32) (param $proj i32) (result i32)
                    (call $drop_proj (local.get $proj))
                    (i32.store (i32.const 960) (i32.const 0))
                    (i32.store (i32.const 964) (i32.const 1))
                    (i32.store (i32.const 968) (i32.const 200))
                    (i32.store (i32.const 972) (i32.const 14))
                    (i32.store (i32.const 976) (i32.const 100))
                    (i32.store (i32.const 980) (i32.const 17))
                    (i32.store (i32.const 984) (i32.const 100))
                    (i32.store (i32.const 988) (i32.const 17))
                    (i32.const 960))

                (func (export "comp_slash") (param i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)
                    (i32.store (i32.const 1020) (i32.const 140))
                    (i32.store (i32.const 1024) (i32.const 4))
                    (i32.store (i32.const 1028) (i32.const 140))
                    (i32.store (i32.const 1032) (i32.const 4))
                    (i32.store8 (i32.const 1036) (i32.const 1))
                    (i32.store (i32.const 1040) (i32.const 0))
                    (i32.store (i32.const 1044) (i32.const 1020))
                    (i32.store (i32.const 1048) (i32.const 1))
                    (i32.const 1040))

                (func (export "run_slash") (param i32 i32 i32 i32 i32 i32 i32 i32 i32) (param $wt_some i32) (param $wt i32) (result i32)
                    (if (local.get $wt_some) (then (call $drop_wt (local.get $wt))))
                    ;; SlashCommandOutputSection at 1072: start(0), end(10), label(180,6)
                    (i32.store (i32.const 1072) (i32.const 0))
                    (i32.store (i32.const 1076) (i32.const 10))
                    (i32.store (i32.const 1080) (i32.const 180))
                    (i32.store (i32.const 1084) (i32.const 6))
                    ;; Result<SlashCommandOutput, string> at 1100: ok(0), text(160,15), sections(1072,1)
                    (i32.store (i32.const 1100) (i32.const 0))
                    (i32.store (i32.const 1104) (i32.const 160))
                    (i32.store (i32.const 1108) (i32.const 15))
                    (i32.store (i32.const 1112) (i32.const 1072))
                    (i32.store (i32.const 1116) (i32.const 1))
                    (i32.const 1100))

                (func (export "suggest_docs") (param i32 i32) (result i32)
                    (i32.store (i32.const 1140) (i32.const 140))
                    (i32.store (i32.const 1144) (i32.const 4))
                    (i32.store (i32.const 1160) (i32.const 0))
                    (i32.store (i32.const 1164) (i32.const 1140))
                    (i32.store (i32.const 1168) (i32.const 1))
                    (i32.const 1160))

                (func (export "idx_docs") (param i32 i32 i32 i32) (param $kv i32) (result i32)
                    (call $kv_ins (local.get $kv) (i32.const 280) (i32.const 7) (i32.const 300) (i32.const 7) (i32.const 1200))
                    (call $drop_kv (local.get $kv))
                    (i32.const 1200))
            )
            (core instance $i (instantiate $m
                (with "mem" (instance $mem))
                (with "h" (instance
                    (export "drop_wt" (func $drop-wt))
                    (export "drop_proj" (func $drop-proj))
                    (export "drop_kv" (func $drop-kv))
                    (export "tcp" (func $c-tcp))
                    (export "kv_ins" (func $c-kv-ins))))))
            (func (export "init-extension") (canon lift (core func $i "init")))
            (func (export "get-dap-binary") (param "adapter-name" string) (param "config" $dbg-task) (param "user-installed-path" (option string)) (param "worktree" (borrow $wt))
                (result (result $dap-bin (error string)))
                (canon lift (core func $i "get_dap") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "dap-request-kind") (param "adapter-name" string) (param "config" string)
                (result (result $start-req (error string)))
                (canon lift (core func $i "req_kind") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "dap-config-to-scenario") (param "config" $dbg-cfg)
                (result (result $dbg-scenario (error string)))
                (canon lift (core func $i "cfg_to_scen") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "dap-locator-create-scenario") (param "locator-name" string) (param "build-config-template" $task-tpl) (param "resolved-label" string) (param "debug-adapter-name" string)
                (result (option $dbg-scenario))
                (canon lift (core func $i "loc_create") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "run-dap-locator") (param "locator-name" string) (param "config" $task-tpl)
                (result (result $dbg-req (error string)))
                (canon lift (core func $i "run_loc") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "context-server-command") (param "context-server-id" string) (param "project" (borrow $proj))
                (result (result $cmd (error string)))
                (canon lift (core func $i "ctx_cmd") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "context-server-configuration") (param "context-server-id" string) (param "project" (borrow $proj))
                (result (result (option $ctx-cfg) (error string)))
                (canon lift (core func $i "ctx_cfg") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "complete-slash-command-argument") (param "command" $slash-cmd) (param "args" (list string))
                (result (result (list $slash-comp) (error string)))
                (canon lift (core func $i "comp_slash") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "run-slash-command") (param "command" $slash-cmd) (param "args" (list string)) (param "worktree" (option (borrow $wt)))
                (result (result $slash-out (error string)))
                (canon lift (core func $i "run_slash") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "suggest-docs-packages") (param "provider-name" string)
                (result (result (list string) (error string)))
                (canon lift (core func $i "suggest_docs") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "index-docs") (param "provider-name" string) (param "package-name" string) (param "database" (borrow $kv))
                (result (result (error string)))
                (canon lift (core func $i "idx_docs") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap()
}

fn build_bad_loopback_dap_wasm() -> Vec<u8> {
    let esc_080 = api_version_custom(0, 8, 0);
    wat::parse_str(format!(
        r#"(component
            (type $env-vars (list (tuple string string)))
            (import "zed:extension/dap" (instance $dap_iface
                (type $ip4 (tuple u8 u8 u8 u8))
                (type $ip6 (tuple u16 u16 u16 u16 u16 u16 u16 u16))
                (type $ia-t (variant (case "ipv4" $ip4) (case "ipv6" $ip6)))
                (export "ip-address" (type $ia (eq $ia-t)))
                (type $tt-t (record (field "port" (option u16)) (field "host" (option $ia)) (field "timeout" (option u64))))
                (export "tcp-arguments-template" (type $tt (eq $tt-t)))
                (type $ta-t (record (field "port" u16) (field "host" $ia) (field "timeout" (option u64))))
                (export "tcp-arguments" (type $ta (eq $ta-t)))
                (type $sr-t (enum "launch" "attach"))
                (export "start-debugging-request-arguments-request" (type $sr (eq $sr-t)))
                (type $sa-t (record (field "configuration" string) (field "request" $sr)))
                (export "start-debugging-request-arguments" (type $sa (eq $sa-t)))
                (type $dt-t (record (field "label" string) (field "adapter" string) (field "config" string) (field "tcp-connection" (option $tt))))
                (export "debug-task-definition" (type $dt (eq $dt-t)))
                (type $db-t (record (field "command" (option string)) (field "arguments" (list string)) (field "envs" $env-vars) (field "cwd" (option string)) (field "connection" (option $ta)) (field "request-args" $sa)))
                (export "debug-adapter-binary" (type $db (eq $db-t)))
            ))
            (alias export $dap_iface "debug-task-definition" (type $dbg-task))
            (alias export $dap_iface "debug-adapter-binary" (type $dap-bin))
            (import "worktree" (type $wt (sub resource)))
            {SHIM_MEM_WAT}
            (core func $drop-wt (canon resource.drop $wt))
            (core module $m
                (@custom "zed:api-version" "{esc_080}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "h" "drop_wt" (func $drop_wt (param i32)))
                (export "realloc" (func $realloc))
                (data (i32.const 100) "{{\"program\":\"bad\"}}")
                (func (export "init"))
                (func (export "get_dap") (param $in i32) (result i32)
                    (call $drop_wt (i32.load (i32.add (local.get $in) (i32.const 92))))
                    ;; Return Ok(connection = Some(port=4711, host=ipv4(0.0.0.0))) -> must be rejected
                    (i32.store (i32.const 512) (i32.const 0))
                    (i32.store (i32.const 560) (i32.const 1))
                    (i32.store16 (i32.const 568) (i32.const 4711))
                    (i32.store8 (i32.const 570) (i32.const 0))
                    (i32.store (i32.const 572) (i32.const 0))
                    (i32.store (i32.const 608) (i32.const 100))
                    (i32.store (i32.const 612) (i32.const 17))
                    (i32.store (i32.const 616) (i32.const 0))
                    (i32.const 512))
            )
            (core instance $i (instantiate $m (with "mem" (instance $mem)) (with "h" (instance (export "drop_wt" (func $drop-wt))))))
            (func (export "init-extension") (canon lift (core func $i "init")))
            (func (export "get-dap-binary") (param "adapter-name" string) (param "config" $dbg-task) (param "user-installed-path" (option string)) (param "worktree" (borrow $wt))
                (result (result $dap-bin (error string)))
                (canon lift (core func $i "get_dap") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap()
}

#[test]
fn zed_provider_bridges_dap_schemas_context_slash_docs_and_verified_agent_servers() {
    let profile = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().to_owned()).unwrap();
    let mock_http = Arc::new(MockHttp::default());

    let archive_url = "https://example.invalid/agent-bundle.tar.gz";
    let agent_tar = tar_gz_bytes(&[("bin/agent-bin", b"#!/bin/sh\necho ok\n", 0o755)]);
    let valid_sha = sha256_hex(&agent_tar);
    mock_http.register(archive_url, agent_tar);

    let approved = Arc::new(AtomicBool::new(false));
    let approved_cb = approved.clone();
    host.set_zed_host_callbacks(ZedHostCallbacks {
        approval: Some(Arc::new(move |req| {
            req.kind == ZedCapabilityKind::DownloadFile && approved_cb.load(Ordering::Acquire)
        })),
        http: mock_http.clone(),
        ..Default::default()
    });

    let pkg = tempfile::tempdir().unwrap();
    let plat = current_platform_key();
    fs::create_dir_all(pkg.path().join("schemas")).unwrap();
    fs::write(
        pkg.path().join("schemas/dap.json"),
        r#"{"type":"object","required":["program"],"properties":{"program":{"type":"string"}}}"#,
    )
    .unwrap();
    fs::write(
        pkg.path().join("extension.toml"),
        format!(
            r#"
id = "zed.full-suite"
name = "Zed Full Suite"
version = "0.8.0"
schema_version = 1
authors = ["Zed"]

[debug_adapters.mock-dap]
schema_path = "schemas/dap.json"

[debug_locators.mock-locator]

[context_servers.mock-ctx]

[slash_commands.review]
description = "Review changes"
tooltip_text = "Run structured review"
requires_argument = true

[indexed_docs_providers.mock-docs]

[agent_servers.my-agent]
name = "My Agent"
default_mode = "code"
favorite_models = ["local"]
[agent_servers.my-agent.env]
BASE_ENV = "1"
[agent_servers.my-agent.targets.{plat}]
archive = "{archive_url}"
sha256 = "{valid_sha}"
cmd = "bin/agent-bin"
args = ["--stdio"]
"#
        ),
    )
    .unwrap();
    fs::write(
        pkg.path().join("extension.wasm"),
        build_full_provider_wasm(),
    )
    .unwrap();
    let id = host.install(pkg.path()).unwrap();

    // Populate executable stubs inside the extension workdir so `resolve_command_binary`
    // can resolve `"mock-dap"` and `"mcp-bin"` without falling back to host PATH.
    let sandbox_dir = workdir_path(profile.path(), &id).unwrap();
    fs::create_dir_all(&sandbox_dir).unwrap();
    let write_exec = |name: &str| {
        let path = sandbox_dir.join(name);
        fs::write(&path, b"#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    };
    let mock_dap_bin = write_exec("mock-dap");
    let mcp_bin = write_exec("mcp-bin");

    // Also install a second adapter returning 0.0.0.0 TCP to verify non-loopback rejection.
    let bad_pkg = tempfile::tempdir().unwrap();
    fs::write(
        bad_pkg.path().join("extension.toml"),
        "id = \"zed.bad-tcp\"\nname = \"Bad TCP\"\nversion = \"0.1.0\"\nschema_version = 1\n[debug_adapters.bad]\n",
    )
    .unwrap();
    fs::write(
        bad_pkg.path().join("extension.wasm"),
        build_bad_loopback_dap_wasm(),
    )
    .unwrap();
    let bad_id = host.install(bad_pkg.path()).unwrap();

    let catalog = host.catalog();
    let provider: &dyn PluginDapAiProvider = &host;

    // 1. Debug adapters & schema path containment.
    let escape_pkg = tempfile::tempdir().unwrap();
    fs::write(
        escape_pkg.path().join("extension.toml"),
        "id = \"zed.escape-dap\"\nname = \"Escape DAP\"\nversion = \"0.1.0\"\nschema_version = 1\n\
         [debug_adapters.escape-dap]\nschema_path = \"../../outside.json\"\n",
    )
    .unwrap();
    assert!(
        host.install(escape_pkg.path()).is_err(),
        "path traversal in schema_path must be rejected at install time"
    );

    let adapters = provider.debug_adapters(&catalog);
    assert!(
        adapters
            .iter()
            .any(|a| a.plugin_id == id && a.adapter_name == "mock-dap")
    );
    let schema = provider
        .debug_adapter_schema(&id, "mock-dap")
        .unwrap()
        .expect("schema");
    assert_eq!(schema["type"], "object");

    // 2. DAP binary (loopback enforced), request kind, scenario, locator.
    let bin = provider
        .get_dap_binary(
            &id,
            "mock-dap",
            &PluginDebugTaskDefinition {
                label: "Run".into(),
                adapter: "mock-dap".into(),
                config: r#"{"program":"a"}"#.into(),
                tcp_connection: None,
            },
            None,
            ws.path(),
        )
        .unwrap();
    assert_eq!(
        bin.command.as_deref(),
        Some(mock_dap_bin.to_string_lossy().as_ref())
    );
    let conn = bin.connection.expect("loopback TCP connection");
    assert_eq!(conn.host, IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_ne!(conn.port, 0);

    let bad_err = provider
        .get_dap_binary(
            &bad_id,
            "bad",
            &PluginDebugTaskDefinition {
                label: "Bad".into(),
                adapter: "bad".into(),
                config: "{}".into(),
                tcp_connection: None,
            },
            None,
            ws.path(),
        )
        .unwrap_err();
    assert!(
        bad_err.to_ascii_lowercase().contains("loopback"),
        "expected loopback error for 0.0.0.0 DAP TCP, got: {bad_err}"
    );

    assert_eq!(
        provider.dap_request_kind(&id, "mock-dap", "{}").unwrap(),
        PluginDebugStartRequest::Launch
    );
    let scen = provider
        .dap_config_to_scenario(
            &id,
            &PluginDebugConfig {
                label: "Run".into(),
                adapter: "mock-dap".into(),
                request: PluginDebugRequest::Launch {
                    program: "a".into(),
                    cwd: None,
                    args: vec![],
                    envs: BTreeMap::new(),
                },
                stop_on_entry: Some(true),
            },
        )
        .unwrap();
    assert_eq!(scen.adapter, "mock-dap");
    let loc_req = provider
        .run_dap_locator(&id, "mock-locator", &PluginTaskTemplate::default())
        .unwrap();
    assert_eq!(
        loc_req,
        PluginDebugRequest::Attach {
            process_id: Some(42)
        }
    );

    // 3. Context servers, slash commands, indexed docs.
    assert_eq!(provider.context_servers(&catalog).len(), 1);
    assert_eq!(
        provider
            .context_server_command(&id, "mock-ctx", Some(ws.path()))
            .unwrap()
            .command,
        mcp_bin.to_string_lossy()
    );
    assert_eq!(
        provider
            .context_server_configuration(&id, "mock-ctx", Some(ws.path()))
            .unwrap()
            .unwrap()
            .installation_instructions,
        "Install readme"
    );

    let cmds = provider.slash_commands(&catalog);
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].name, "review");
    let comps = provider
        .complete_slash_command_argument(&id, &cmds[0], &["a".into()])
        .unwrap();
    assert_eq!(comps[0].new_text, "arg1");
    let out = provider
        .run_slash_command(&id, &cmds[0], &["arg1".into()], Some(ws.path()))
        .unwrap();
    assert_eq!(out.text, "slash body text");
    assert_eq!(out.sections.len(), 1);
    assert_eq!(out.sections[0].label, "Header");
    assert_eq!(out.sections[0].start, 0);
    assert_eq!(out.sections[0].end, 10);

    assert_eq!(provider.indexed_docs_providers(&catalog).len(), 1);
    assert_eq!(
        provider.suggest_docs_packages(&id, "mock-docs").unwrap(),
        vec!["arg1"]
    );
    assert_eq!(
        provider.index_docs(&id, "mock-docs", "arg1").unwrap()["doc-key"],
        "doc-val"
    );

    // 4. External agent server approval + SHA-256 verification + caching.
    assert!(
        provider
            .resolve_agent_server(&id, "my-agent", false)
            .is_err()
    );
    assert!(
        provider
            .resolve_agent_server(&id, "my-agent", true)
            .is_err()
    );
    assert!(mock_http.seen_urls().is_empty());

    approved.store(true, Ordering::Release);
    let launch = provider
        .resolve_agent_server(&id, "my-agent", true)
        .unwrap();
    assert!(Path::new(&launch.command).is_file());
    assert_eq!(launch.env.get("BASE_ENV").map(String::as_str), Some("1"));
    assert_eq!(mock_http.seen_urls(), vec![archive_url]);

    // Second resolve uses extracted binary on disk without re-downloading.
    let cached = provider
        .resolve_agent_server(&id, "my-agent", false)
        .unwrap();
    assert_eq!(cached.command, launch.command);
    assert_eq!(mock_http.seen_urls().len(), 1);

    // Updating archive/sha256 invalidates the previous cache directory and prunes stale files.
    let upd_pkg = tempfile::tempdir().unwrap();
    let archive_url_v1 = "https://example.invalid/up-v1.tar.gz";
    let tar_v1 = tar_gz_bytes(&[("bin/agent-bin", b"#!/bin/sh\necho v1\n", 0o755)]);
    let sha_v1 = sha256_hex(&tar_v1);
    mock_http.register(archive_url_v1, tar_v1);
    let archive_url_v2 = "https://example.invalid/up-v2.tar.gz";
    let tar_v2 = tar_gz_bytes(&[("bin/agent-bin", b"#!/bin/sh\necho v2\n", 0o755)]);
    let sha_v2 = sha256_hex(&tar_v2);
    mock_http.register(archive_url_v2, tar_v2);
    fs::write(
        upd_pkg.path().join("extension.toml"),
        format!(
            r#"
id = "zed.upgrade-agent"
name = "Upgrade Agent"
version = "0.1.0"
schema_version = 1
[agent_servers.up-agent.targets.{plat}]
archive = "{archive_url_v1}"
sha256 = "{sha_v1}"
cmd = "bin/agent-bin"
"#
        ),
    )
    .unwrap();
    host.install_dev_extension(upd_pkg.path(), false).unwrap();
    let upd_id = "zed.upgrade-agent";
    let upd_v1 = provider
        .resolve_agent_server(upd_id, "up-agent", true)
        .unwrap();
    assert!(Path::new(&upd_v1.command).is_file());

    fs::write(
        upd_pkg.path().join("extension.toml"),
        format!(
            r#"
id = "zed.upgrade-agent"
name = "Upgrade Agent"
version = "0.2.0"
schema_version = 1
[agent_servers.up-agent.targets.{plat}]
archive = "{archive_url_v2}"
sha256 = "{sha_v2}"
cmd = "bin/agent-bin"
"#
        ),
    )
    .unwrap();
    host.reload(upd_id).unwrap();
    assert!(
        provider
            .resolve_agent_server(upd_id, "up-agent", false)
            .is_err(),
        "stale cached binary must be rejected when archive/sha256 changes"
    );
    let upd_v2 = provider
        .resolve_agent_server(upd_id, "up-agent", true)
        .unwrap();
    assert_ne!(upd_v2.command, upd_v1.command);
    assert!(!Path::new(&upd_v1.command).exists());
    assert_eq!(
        fs::read_to_string(&upd_v2.command).unwrap(),
        "#!/bin/sh\necho v2\n"
    );

    // Uncompressed and Gzip single-binary downloads preserve nested relative cmd paths and reject $PATH fallback.
    let gzip_url = "https://example.invalid/single-agent.gz";
    let mut gz_enc = GzEncoder::new(Vec::new(), Compression::default());
    std::io::Write::write_all(&mut gz_enc, b"#!/bin/sh\necho gz\n").unwrap();
    let gz_bytes = gz_enc.finish().unwrap();
    let gz_sha = sha256_hex(&gz_bytes);
    mock_http.register(gzip_url, gz_bytes);

    let raw_url = "https://example.invalid/single-agent-bin";
    let raw_bytes = b"#!/bin/sh\necho raw\n".to_vec();
    let raw_sha = sha256_hex(&raw_bytes);
    mock_http.register(raw_url, raw_bytes);

    let missing_sh_url = "https://example.invalid/no-sh.tar.gz";
    let no_sh_tar = tar_gz_bytes(&[("bin/other", b"#!/bin/sh\necho other\n", 0o755)]);
    let no_sh_sha = sha256_hex(&no_sh_tar);
    mock_http.register(missing_sh_url, no_sh_tar);
    let host_path_cmd = if cfg!(windows) { "cmd.exe" } else { "sh" };

    let single_pkg = tempfile::tempdir().unwrap();
    fs::write(
        single_pkg.path().join("extension.toml"),
        format!(
            r#"
id = "zed.single-agent"
name = "Single Agent"
version = "0.1.0"
schema_version = 1
[agent_servers.gz-nested.targets.{plat}]
archive = "{gzip_url}"
sha256 = "{gz_sha}"
cmd = "bin/nested-gz"
[agent_servers.raw-nested.targets.{plat}]
archive = "{raw_url}"
sha256 = "{raw_sha}"
cmd = "bin/nested-raw"
[agent_servers.no-path-bypass.targets.{plat}]
archive = "{missing_sh_url}"
sha256 = "{no_sh_sha}"
cmd = "{host_path_cmd}"
"#
        ),
    )
    .unwrap();
    let single_id = host.install(single_pkg.path()).unwrap();
    let gz_launch = provider
        .resolve_agent_server(&single_id, "gz-nested", true)
        .unwrap();
    assert!(Path::new(&gz_launch.command).ends_with(Path::new("bin").join("nested-gz")));
    assert!(Path::new(&gz_launch.command).is_file());

    let raw_launch = provider
        .resolve_agent_server(&single_id, "raw-nested", true)
        .unwrap();
    assert!(Path::new(&raw_launch.command).ends_with(Path::new("bin").join("nested-raw")));
    assert!(Path::new(&raw_launch.command).is_file());

    assert!(
        provider
            .resolve_agent_server(&single_id, "no-path-bypass", true)
            .is_err(),
        "agent_servers with archive must never fall back to host $PATH sh"
    );

    // Tampered archive SHA-256 must fail verification before extraction.
    let bad_sha_pkg = tempfile::tempdir().unwrap();
    fs::write(
        bad_sha_pkg.path().join("extension.toml"),
        format!(
            "id = \"zed.bad-sha\"\nname = \"Bad SHA\"\nversion = \"0.1.0\"\nschema_version = 1\n\
             [agent_servers.a.targets.{plat}]\narchive = \"{archive_url}\"\nsha256 = \"{}\"\ncmd = \"bin/agent-bin\"\n",
            "0".repeat(64)
        ),
    )
    .unwrap();
    fs::write(
        bad_sha_pkg.path().join("extension.wasm"),
        build_full_provider_wasm(),
    )
    .unwrap();
    let bad_sha_id = host.install(bad_sha_pkg.path()).unwrap();
    assert!(
        provider
            .resolve_agent_server(&bad_sha_id, "a", true)
            .is_err()
    );
}
