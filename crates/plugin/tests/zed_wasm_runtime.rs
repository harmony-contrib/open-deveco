//! Integration tests for the multi-version Zed (`zed:extension`) Wasmtime
//! component host, WASI 0.2 per-extension sandbox, capability gates, and budgets.

use flate2::{Compression, write::GzEncoder};
use open_deveco_plugin::api::PluginService;
use open_deveco_plugin::{
    PluginHost,
    zed_runtime::{
        ZedApiVersion, ZedArchitecture, ZedCallBudget, ZedCallKind, ZedCapabilityKind,
        ZedCompletion, ZedCompletionKind, ZedContextServerConfig, ZedDebugConfig, ZedDebugRequest,
        ZedDebugStartRequest, ZedDebugTaskDefinition, ZedHostCallbacks, ZedHttpHandler,
        ZedHttpRequest, ZedHttpResponseData, ZedHttpResponseStreamData, ZedInsertTextFormat,
        ZedIpAddress, ZedLsInstallationStatus, ZedOs, ZedProjectSnapshot, ZedRuntime,
        ZedSlashCommand, ZedSymbol, ZedSymbolKind, ZedTaskTemplate, ZedWorktreeSnapshot,
        parse_zed_api_version, workdir_path,
    },
};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

struct MockRoute {
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    chunk_size: Option<usize>,
}

#[derive(Default)]
struct MockHttpServer {
    routes: Mutex<BTreeMap<String, MockRoute>>,
    seen_urls: Mutex<Vec<String>>,
}

impl MockHttpServer {
    fn register(&self, url: impl Into<String>, body: Vec<u8>, chunk_size: Option<usize>) {
        self.routes.lock().unwrap().insert(
            url.into(),
            MockRoute {
                headers: vec![("content-type".into(), "application/octet-stream".into())],
                body,
                chunk_size,
            },
        );
    }

    fn seen_urls(&self) -> Vec<String> {
        self.seen_urls.lock().unwrap().clone()
    }
}

impl ZedHttpHandler for MockHttpServer {
    fn fetch(
        &self,
        req: &ZedHttpRequest,
        _deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<ZedHttpResponseData, String> {
        if cancel.load(Ordering::Acquire) {
            return Err("Mock cancelled".into());
        }
        self.seen_urls.lock().unwrap().push(req.url.clone());
        let routes = self.routes.lock().unwrap();
        let route = routes
            .get(&req.url)
            .ok_or_else(|| format!("Unexpected mock HTTP URL: {}", req.url))?;
        Ok(ZedHttpResponseData {
            headers: route.headers.clone(),
            body: route.body.clone(),
        })
    }

    fn fetch_stream(
        &self,
        req: &ZedHttpRequest,
        _deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<ZedHttpResponseStreamData, String> {
        if cancel.load(Ordering::Acquire) {
            return Err("Mock cancelled".into());
        }
        self.seen_urls.lock().unwrap().push(req.url.clone());
        let routes = self.routes.lock().unwrap();
        let route = routes
            .get(&req.url)
            .ok_or_else(|| format!("Unexpected mock HTTP URL: {}", req.url))?;
        struct ChunkedReader {
            data: Vec<u8>,
            pos: usize,
            chunk: usize,
        }
        impl io::Read for ChunkedReader {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.pos >= self.data.len() {
                    return Ok(0);
                }
                let max = self.chunk.min(buf.len()).min(self.data.len() - self.pos);
                buf[..max].copy_from_slice(&self.data[self.pos..self.pos + max]);
                self.pos += max;
                Ok(max)
            }
        }
        let chunk = route.chunk_size.unwrap_or(route.body.len().max(1));
        Ok(ZedHttpResponseStreamData {
            headers: route.headers.clone(),
            reader: Box::new(ChunkedReader {
                data: route.body.clone(),
                pos: 0,
                chunk,
            }),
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

fn gzip_bytes(data: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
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

fn tar_gz_with_raw_header_path(raw_path: &str, is_symlink: bool) -> Vec<u8> {
    let mut tar_buf = Vec::new();
    let mut header = [0u8; 512];
    let path_bytes = raw_path.as_bytes();
    header[..path_bytes.len()].copy_from_slice(path_bytes);
    header[100..108].copy_from_slice(b"0000755\0");
    header[108..116].copy_from_slice(b"0000000\0");
    header[116..124].copy_from_slice(b"0000000\0");
    header[124..136].copy_from_slice(b"00000000004\0");
    header[136..148].copy_from_slice(b"00000000000\0");
    header[148..156].copy_from_slice(b"        ");
    header[156] = if is_symlink { b'2' } else { b'0' };
    if is_symlink {
        let target = b"/etc/passwd";
        header[157..157 + target.len()].copy_from_slice(target);
    }
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    let checksum: u32 = header.iter().map(|&b| b as u32).sum();
    let cksum_str = format!("{checksum:06o}\0 ");
    header[148..156].copy_from_slice(cksum_str.as_bytes());
    tar_buf.extend_from_slice(&header);
    let mut data_block = [0u8; 512];
    data_block[..4].copy_from_slice(b"evil");
    tar_buf.extend_from_slice(&data_block);
    tar_buf.extend_from_slice(&[0u8; 1024]);
    gzip_bytes(&tar_buf)
}

fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }
    buf.into_inner()
}

fn write_zed_package(dir: &Path, id: &str, wasm: &[u8]) {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("extension.toml"),
        format!(
            "id = \"{id}\"\nname = \"Zed {id}\"\nversion = \"0.1.0\"\nschema_version = 1\nauthors = [\"Zed Test\"]\n"
        ),
    )
    .unwrap();
    fs::write(dir.join("extension.wasm"), wasm).unwrap();
}

fn install_zed(host: &PluginHost, id: &str, wasm: &[u8]) -> String {
    let dir = tempfile::tempdir().unwrap();
    write_zed_package(dir.path(), id, wasm);
    host.install(dir.path()).unwrap()
}

/// Core memory/realloc preamble so Component Model `canon lower` calls can bind
/// `(memory ...)` and `(realloc ...)` before the main guest module is instantiated.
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

fn wat_version_only(ver_esc: Option<&str>, extra: &str) -> Vec<u8> {
    let custom = ver_esc
        .map(|v| format!(r#"(@custom "zed:api-version" "{v}")"#))
        .unwrap_or_default();
    wat::parse_str(format!(
        r#"(component
            {extra}
            (core module $m
                {custom}
                (func (export "init")))
            (core instance $i (instantiate $m))
            (func (export "init-extension") (canon lift (core func $i "init"))))"#
    ))
    .unwrap()
}

#[test]
fn parses_zed_api_versions_and_rejects_invalid_or_unknown_imports() {
    let temp = tempfile::tempdir().unwrap();
    let rt = ZedRuntime::new().unwrap();

    let expected_tracks = [
        ((0, 0, 1), ZedApiVersion::V0_0_1),
        ((0, 0, 4), ZedApiVersion::V0_0_4),
        ((0, 0, 6), ZedApiVersion::V0_0_6),
        ((0, 1, 0), ZedApiVersion::V0_1_0),
        ((0, 2, 0), ZedApiVersion::V0_2_0),
        ((0, 3, 0), ZedApiVersion::V0_3_0),
        ((0, 4, 0), ZedApiVersion::V0_4_0),
        ((0, 5, 0), ZedApiVersion::V0_5_0),
        ((0, 6, 0), ZedApiVersion::V0_6_0),
        ((0, 7, 0), ZedApiVersion::V0_6_0),
        ((0, 8, 0), ZedApiVersion::V0_8_0),
    ];
    for ((maj, min, pat), track) in expected_tracks {
        let esc = api_version_custom(maj, min, pat);
        let wasm = wat_version_only(Some(&esc), "");
        assert_eq!(
            parse_zed_api_version(&wasm).unwrap(),
            Some(semver::Version::new(maj as u64, min as u64, pat as u64))
        );
        let inst = rt
            .compile(
                temp.path(),
                &format!("ext-{maj}-{min}-{pat}"),
                &wasm,
                ZedHostCallbacks::default(),
            )
            .unwrap();
        assert_eq!(inst.api_version(), track);
    }

    let too_new = wat_version_only(Some(&api_version_custom(0, 9, 0)), "");
    assert!(
        rt.compile(
            temp.path(),
            "too-new",
            &too_new,
            ZedHostCallbacks::default()
        )
        .is_err()
    );
    let malformed = wat_version_only(Some("\\00\\01\\02\\03"), "");
    assert!(
        rt.compile(
            temp.path(),
            "bad-section",
            &malformed,
            ZedHostCallbacks::default()
        )
        .is_err()
    );

    let foreign = wat_version_only(
        Some(&api_version_custom(0, 8, 0)),
        r#"(import "vendor:host/files@0.2.0" (instance))"#,
    );
    let err = rt
        .compile(
            temp.path(),
            "foreign",
            &foreign,
            ZedHostCallbacks::default(),
        )
        .err()
        .unwrap();
    assert!(err.contains("Unsupported Zed plugin import"));

    let plain = wat::parse_str("(component)").unwrap();
    assert!(
        rt.compile(temp.path(), "plain", &plain, ZedHostCallbacks::default())
            .is_err()
    );

    let inferred = wat_version_only(
        None,
        r#"(import "zed:extension/platform@0.6.0" (instance))"#,
    );
    let inst = rt
        .compile(
            temp.path(),
            "inferred",
            &inferred,
            ZedHostCallbacks::default(),
        )
        .unwrap();
    assert_eq!(inst.api_version(), ZedApiVersion::V0_6_0);
}

#[test]
fn wasi_sandbox_enforces_workdir_only_no_host_env_and_singleton_init_once() {
    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().to_owned()).unwrap();
    let outside_secret = profile.path().join("host-secret.txt");
    fs::write(&outside_secret, "TOP_SECRET").unwrap();

    let esc = api_version_custom(0, 8, 0);
    let wasm = wat::parse_str(format!(
        r#"(component
            (import "wasi:io/error@0.2.0" (instance $io-error
                (export "error" (type $error (sub resource)))
            ))
            (alias export $io-error "error" (type $outer-err))
            (import "wasi:io/streams@0.2.0" (instance $io-streams
                (alias outer 1 $outer-err (type $err))
                (type $se-t (variant (case "last-operation-failed" (own $err)) (case "closed")))
                (export "stream-error" (type $se (eq $se-t)))
                (export "output-stream" (type $out-stream (sub resource)))
                (export "[method]output-stream.blocking-write-and-flush" (func (param "self" (borrow $out-stream)) (param "contents" (list u8)) (result (result (error $se)))))
            ))
            (alias export $io-streams "output-stream" (type $outer-os))
            (import "wasi:cli/stdout@0.2.0" (instance $wasi-stdout
                (alias outer 1 $outer-os (type $os))
                (export "get-stdout" (func (result (own $os))))
            ))
            (import "wasi:cli/environment@0.2.0" (instance $wasi-env
                (export "get-environment" (func (result (list (tuple string string)))))
            ))
            (import "wasi:filesystem/types@0.2.0" (instance $wasi-fs-types
                (export "descriptor" (type $descriptor (sub resource)))
                (type $we-t (enum "access" "would-block" "already" "bad-descriptor" "busy" "deadlock" "quota" "exist" "file-too-large" "illegal-byte-sequence" "in-progress" "interrupted" "invalid" "io" "is-directory" "loop" "too-many-links" "message-size" "name-too-long" "no-device" "no-entry" "no-lock" "insufficient-memory" "insufficient-space" "not-directory" "not-empty" "not-recoverable" "unsupported" "no-tty" "no-such-device" "overflow" "not-permitted" "pipe" "read-only" "invalid-seek" "text-file-busy" "cross-device"))
                (type $pf-t (flags "symlink-follow"))
                (type $of-t (flags "create" "directory" "exclusive" "truncate"))
                (type $df-t (flags "read" "write" "file-integrity-sync" "data-integrity-sync" "requested-write-sync" "mutate-directory"))
                (export "error-code" (type $we (eq $we-t)))
                (export "path-flags" (type $pf (eq $pf-t)))
                (export "open-flags" (type $of (eq $of-t)))
                (export "descriptor-flags" (type $df (eq $df-t)))
                (alias outer 1 $outer-os (type $os))
                (export "[method]descriptor.open-at" (func (param "self" (borrow $descriptor)) (param "path-flags" $pf) (param "path" string) (param "open-flags" $of) (param "flags" $df) (result (result (own $descriptor) (error $we)))))
                (export "[method]descriptor.write-via-stream" (func (param "self" (borrow $descriptor)) (param "offset" u64) (result (result (own $os) (error $we)))))
            ))
            (alias export $wasi-fs-types "descriptor" (type $outer-desc))
            (import "wasi:filesystem/preopens@0.2.0" (instance $wasi-preopens
                (alias outer 1 $outer-desc (type $desc))
                (export "get-directories" (func (result (list (tuple (own $desc) string)))))
            ))

            (import "worktree" (type $wt (sub resource)))
            (type $env-vars (list (tuple string string)))
            (type $cmd-t (record (field "command" string) (field "args" (list string)) (field "env" $env-vars)))
            (export $cmd "command" (type $cmd-t))

            {SHIM_MEM_WAT}
            (core func $drop-wt (canon resource.drop $wt))
            (core func $stdout-get (canon lower (func $wasi-stdout "get-stdout")))
            (core func $env-get (canon lower (func $wasi-env "get-environment") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $preopens-get (canon lower (func $wasi-preopens "get-directories") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $open-at (canon lower (func $wasi-fs-types "[method]descriptor.open-at") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $write-stream (canon lower (func $wasi-fs-types "[method]descriptor.write-via-stream") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $stream-write (canon lower (func $io-streams "[method]output-stream.blocking-write-and-flush") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))

            (core module $m
                (@custom "zed:api-version" "{esc}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "wasi" "stdout" (func $stdout (result i32)))
                (import "wasi" "env" (func $env (param i32)))
                (import "wasi" "preopens" (func $preopens (param i32)))
                (import "wasi" "open_at" (func $open_at (param i32 i32 i32 i32 i32 i32 i32)))
                (import "wasi" "write_stream" (func $write_stream (param i32 i64 i32)))
                (import "wasi" "stream_write" (func $stream_write (param i32 i32 i32 i32)))
                (import "wasi" "drop_wt" (func $drop_wt (param i32)))
                (export "realloc" (func $realloc))
                (data (i32.const 1024) "boot\n")
                (data (i32.const 1040) "hello.txt")
                (data (i32.const 1056) "sandboxed-ok")
                (data (i32.const 1088) "../host-secret.txt")
                (data (i32.const 1120) "etc/passwd")
                (data (i32.const 1152) "srv-0-0")
                (func (export "init")
                    (local $out i32)
                    (local $dir i32)
                    (local $file i32)
                    (local $fstream i32)
                    (i32.store (i32.const 0) (i32.add (i32.load (i32.const 0)) (i32.const 1)))
                    ;; Host env vars must remain completely empty.
                    (call $env (i32.const 512))
                    (if (i32.ne (i32.load (i32.const 516)) (i32.const 0))
                        (then unreachable))
                    ;; Write "boot\n" to captured stdout.
                    (local.set $out (call $stdout))
                    (call $stream_write (local.get $out) (i32.const 1024) (i32.const 5) (i32.const 544))
                    ;; Only "." and "/" preopens are present (2 entries).
                    (call $preopens (i32.const 560))
                    (if (i32.ne (i32.load (i32.const 564)) (i32.const 2))
                        (then unreachable))
                    (local.set $dir (i32.load (i32.load (i32.const 560))))
                    ;; Create and write "hello.txt" inside sandbox workdir.
                    (call $open_at (local.get $dir) (i32.const 0) (i32.const 1040) (i32.const 9) (i32.const 9) (i32.const 3) (i32.const 600))
                    (if (i32.ne (i32.load (i32.const 600)) (i32.const 0))
                        (then unreachable))
                    (local.set $file (i32.load (i32.const 604)))
                    (call $write_stream (local.get $file) (i64.const 0) (i32.const 624))
                    (local.set $fstream (i32.load (i32.const 628)))
                    (call $stream_write (local.get $fstream) (i32.const 1056) (i32.const 12) (i32.const 640))
                    ;; Traversal "../host-secret.txt" must be denied by WASI cap-std sandbox.
                    (call $open_at (local.get $dir) (i32.const 0) (i32.const 1088) (i32.const 18) (i32.const 0) (i32.const 1) (i32.const 660))
                    (if (i32.eq (i32.load (i32.const 660)) (i32.const 0))
                        (then unreachable))
                    ;; Rooted "/" preopen maps only to sandbox, so host "etc/passwd" does not exist.
                    (local.set $dir (i32.load (i32.add (i32.load (i32.const 560)) (i32.const 12))))
                    (call $open_at (local.get $dir) (i32.const 0) (i32.const 1120) (i32.const 10) (i32.const 0) (i32.const 1) (i32.const 680))
                    (if (i32.eq (i32.load (i32.const 680)) (i32.const 0))
                        (then unreachable))
                )
                (func (export "ls_cmd") (param i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 4) (i32.add (i32.load (i32.const 4)) (i32.const 1)))
                    (i32.store8 (i32.const 1156) (i32.add (i32.const 48) (i32.load (i32.const 0))))
                    (i32.store8 (i32.const 1158) (i32.add (i32.const 48) (i32.load (i32.const 4))))
                    (i32.store (i32.const 700) (i32.const 0))
                    (i32.store (i32.const 704) (i32.const 1152))
                    (i32.store (i32.const 708) (i32.const 7))
                    (i32.store (i32.const 712) (i32.const 0))
                    (i32.store (i32.const 716) (i32.const 0))
                    (i32.store (i32.const 720) (i32.const 0))
                    (i32.store (i32.const 724) (i32.const 0))
                    (i32.const 700))
            )
            (core instance $i (instantiate $m
                (with "mem" (instance $mem))
                (with "wasi" (instance
                    (export "stdout" (func $stdout-get))
                    (export "env" (func $env-get))
                    (export "preopens" (func $preopens-get))
                    (export "open_at" (func $open-at))
                    (export "write_stream" (func $write-stream))
                    (export "stream_write" (func $stream-write))
                    (export "drop_wt" (func $drop-wt))))))
            (func (export "init-extension") (canon lift (core func $i "init")))
            (func (export "language-server-command") (param "language-server-id" string) (param "worktree" (borrow $wt))
                (result (result $cmd (error string)))
                (canon lift (core func $i "ls_cmd") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap();

    let id = install_zed(&host, "zed-sandbox-test", &wasm);
    let ws = tempfile::tempdir().unwrap();
    let wt = ZedWorktreeSnapshot::new(1, ws.path());

    // First call triggers init-extension once (1) and executes ls_cmd (1).
    let cmd1 = host.zed_language_server_command(&id, "ls", &wt).unwrap();
    assert_eq!(cmd1.command, "srv-1-1");
    // Second call reuses the same singleton memory (init still 1, calls becomes 2).
    let cmd2 = host.zed_language_server_command(&id, "ls", &wt).unwrap();
    assert_eq!(cmd2.command, "srv-1-2");

    let sandbox_dir = workdir_path(profile.path(), &id).unwrap();
    assert_eq!(
        fs::read_to_string(sandbox_dir.join("hello.txt")).unwrap(),
        "sandboxed-ok"
    );

    let status = host.zed_extension_status(&id).unwrap();
    assert!(status.initialized);
    assert!(!status.cancelled);
    assert_eq!(status.captured_output.stdout, "boot\n");
    assert_eq!(status.workdir, sandbox_dir);

    // Explicit shutdown drops live singleton; next call runs init-extension fresh again.
    host.zed_extension(&id).unwrap().shutdown_instance();
    let cmd3 = host.zed_language_server_command(&id, "ls", &wt).unwrap();
    assert_eq!(cmd3.command, "srv-1-1");
}

#[test]
fn capability_gates_block_unapproved_ops_and_run_approved_http_github_node_process() {
    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().to_owned()).unwrap();
    let mock_http = Arc::new(MockHttpServer::default());
    mock_http.register(
        "https://example.invalid/ping",
        b"pong-body".to_vec(),
        Some(4),
    );
    mock_http.register(
        "https://api.github.com/repos/example/tool/releases?per_page=20",
        serde_json::to_vec(&serde_json::json!([{
            "tag_name": "v1.2.3",
            "prerelease": false,
            "draft": false,
            "assets": [{
                "name": "tool-mac.tar.gz",
                "browser_download_url": "https://example.invalid/tool.tar.gz",
                "digest": "sha256:abcd"
            }]
        }]))
        .unwrap(),
        None,
    );
    mock_http.register(
        "https://api.github.com/repos/example/tool/releases/tags/v1.0.0",
        serde_json::to_vec(&serde_json::json!({
            "tag_name": "v1.0.0",
            "prerelease": false,
            "draft": false,
            "assets": [{
                "name": "tool-old.zip",
                "browser_download_url": "https://example.invalid/old.zip"
            }]
        }))
        .unwrap(),
        None,
    );
    mock_http.register(
        "https://example.invalid/raw.txt",
        b"hello-dl".to_vec(),
        None,
    );

    let esc = api_version_custom(0, 8, 0);
    let cargo_bin = env!("CARGO");
    let cargo_hex_len = cargo_bin.len();
    let cargo_escaped = cargo_bin.replace('\\', "\\\\").replace('"', "\\\"");

    // Uses different language-server-id values to dispatch each host import check:
    // "fetch", "stream", "gh-latest", "gh-tag", "dl", "npm-install", "npm-installed", "proc"
    let wasm = wat::parse_str(format!(
        r#"(component
            (type $dl-t (enum "bzip2" "bzip2-tar" "gzip" "gzip-tar" "zip" "uncompressed"))
            (import "downloaded-file-type" (type $dl-type (eq $dl-t)))
            (type $ls-t (variant (case "none") (case "downloading") (case "checking-for-update") (case "failed" string)))
            (import "language-server-installation-status" (type $ls-status (eq $ls-t)))

            (import "worktree" (type $wt (sub resource)))
            (import "zed:extension/http-client" (instance $http
                (export "http-response-stream" (type $stream (sub resource)))
                (type $hm-t (enum "get" "head" "post" "put" "delete" "options" "patch"))
                (export "http-method" (type $hm (eq $hm-t)))
                (type $rp-t (variant (case "no-follow") (case "follow-limit" u32) (case "follow-all")))
                (export "redirect-policy" (type $rp (eq $rp-t)))
                (type $req-t (record (field "method" $hm) (field "url" string) (field "headers" (list (tuple string string))) (field "body" (option (list u8))) (field "redirect-policy" $rp)))
                (export "http-request" (type $req (eq $req-t)))
                (type $resp-t (record (field "headers" (list (tuple string string))) (field "body" (list u8))))
                (export "http-response" (type $resp (eq $resp-t)))
                (export "fetch" (func (param "req" $req) (result (result $resp (error string)))))
                (export "fetch-stream" (func (param "req" $req) (result (result (own $stream) (error string)))))
                (export "[method]http-response-stream.next-chunk" (func (param "self" (borrow $stream)) (result (result (option (list u8)) (error string)))))
            ))
            (import "zed:extension/github" (instance $gh
                (type $go-t (record (field "require-assets" bool) (field "pre-release" bool)))
                (export "github-release-options" (type $go (eq $go-t)))
                (type $ga-t (record (field "name" string) (field "download-url" string) (field "digest" (option string))))
                (export "github-release-asset" (type $ga (eq $ga-t)))
                (type $gr-t (record (field "version" string) (field "assets" (list $ga))))
                (export "github-release" (type $gr (eq $gr-t)))
                (export "latest-github-release" (func (param "repo" string) (param "options" $go) (result (result $gr (error string)))))
                (export "github-release-by-tag-name" (func (param "repo" string) (param "tag" string) (result (result $gr (error string)))))
            ))
            (import "zed:extension/nodejs" (instance $node
                (export "npm-package-latest-version" (func (param "package-name" string) (result (result string (error string)))))
                (export "npm-package-installed-version" (func (param "package-name" string) (result (result (option string) (error string)))))
                (export "npm-install-package" (func (param "package-name" string) (param "version" string) (result (result (error string)))))
            ))
            (import "zed:extension/process" (instance $proc
                (type $ev-t (list (tuple string string)))
                (type $c-t (record (field "command" string) (field "args" (list string)) (field "env" $ev-t)))
                (export "command" (type $c (eq $c-t)))
                (type $o-t (record (field "status" (option s32)) (field "stdout" (list u8)) (field "stderr" (list u8))))
                (export "output" (type $o (eq $o-t)))
                (export "run-command" (func (param "command" $c) (result (result $o (error string)))))
            ))
            (alias export $proc "command" (type $cmd))
            (import "download-file" (func $dl-file (param "url" string) (param "file-path" string) (param "file-type" $dl-type) (result (result (error string)))))
            (import "set-language-server-installation-status" (func $set-status (param "language-server-name" string) (param "status" $ls-status)))

            {SHIM_MEM_WAT}
            (core func $drop-wt (canon resource.drop $wt))
            (core func $c-fetch (canon lower (func $http "fetch") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-stream (canon lower (func $http "fetch-stream") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-chunk (canon lower (func $http "[method]http-response-stream.next-chunk") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-gh-latest (canon lower (func $gh "latest-github-release") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-gh-tag (canon lower (func $gh "github-release-by-tag-name") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-npm-latest (canon lower (func $node "npm-package-latest-version") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-npm-inst (canon lower (func $node "npm-install-package") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-npm-has (canon lower (func $node "npm-package-installed-version") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-proc (canon lower (func $proc "run-command") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-dl (canon lower (func $dl-file) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-status (canon lower (func $set-status) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))

            (core module $m
                (@custom "zed:api-version" "{esc}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "host" "fetch" (func $fetch (param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32)))
                (import "host" "stream" (func $stream (param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32)))
                (import "host" "chunk" (func $chunk (param i32 i32)))
                (import "host" "gh_latest" (func $gh_latest (param i32 i32 i32 i32 i32)))
                (import "host" "gh_tag" (func $gh_tag (param i32 i32 i32 i32 i32)))
                (import "host" "npm_latest" (func $npm_latest (param i32 i32 i32)))
                (import "host" "npm_inst" (func $npm_inst (param i32 i32 i32 i32 i32)))
                (import "host" "npm_has" (func $npm_has (param i32 i32 i32)))
                (import "host" "proc" (func $proc (param i32 i32 i32 i32 i32 i32 i32)))
                (import "host" "dl" (func $dl (param i32 i32 i32 i32 i32 i32)))
                (import "host" "status" (func $status (param i32 i32 i32 i32 i32)))
                (import "host" "drop_wt" (func $drop_wt (param i32)))
                (export "realloc" (func $realloc))

                (data (i32.const 1000) "https://example.invalid/ping")       ;; len 28
                (data (i32.const 1050) "https://example.invalid/raw.txt")    ;; len 31
                (data (i32.const 1100) "saved.txt")                          ;; len 9
                (data (i32.const 1120) "example/tool")                       ;; len 12
                (data (i32.const 1140) "v1.0.0")                             ;; len 6
                (data (i32.const 1160) "ark-lsp")                            ;; len 7
                (data (i32.const 1180) "1.0.0")                              ;; len 5
                (data (i32.const 1200) "{cargo_escaped}")                    ;; len {cargo_hex_len}
                (data (i32.const 1400) "--version")                          ;; len 9
                (data (i32.const 1420) "ls-main")                            ;; len 7

                (func $ok_cmd (param $ptr i32) (param $len i32) (result i32)
                    (i32.store (i32.const 2000) (i32.const 0))
                    (i32.store (i32.const 2004) (local.get $ptr))
                    (i32.store (i32.const 2008) (local.get $len))
                    (i32.store (i32.const 2012) (i32.const 0))
                    (i32.store (i32.const 2016) (i32.const 0))
                    (i32.store (i32.const 2020) (i32.const 0))
                    (i32.store (i32.const 2024) (i32.const 0))
                    (i32.const 2000))

                (func $ret_res (param $res_ptr i32) (result i32)
                    ;; Expect Result<(), string> at $res_ptr: if Ok return empty command, if Err return Err string at 2000
                    (if (i32.eq (i32.load (local.get $res_ptr)) (i32.const 0))
                        (then (return (call $ok_cmd (i32.const 1100) (i32.const 9)))))
                    (i32.store (i32.const 2000) (i32.const 1))
                    (i32.store (i32.const 2004) (i32.load (i32.add (local.get $res_ptr) (i32.const 4))))
                    (i32.store (i32.const 2008) (i32.load (i32.add (local.get $res_ptr) (i32.const 8))))
                    (i32.const 2000))

                (func (export "init")
                    ;; Emit installation status transitions cleanly during lifecycle.
                    (call $status (i32.const 1420) (i32.const 7) (i32.const 1) (i32.const 0) (i32.const 0))
                    (call $status (i32.const 1420) (i32.const 7) (i32.const 0) (i32.const 0) (i32.const 0)))

                (func (export "ls_cmd") (param $id_ptr i32) (param $id_len i32) (param $wt i32) (result i32)
                    (local $tag i32)
                    (local $handle i32)
                    (local $total i32)
                    (call $drop_wt (local.get $wt))
                    (local.set $tag (i32.load8_u (local.get $id_ptr)))

                    ;; 'f' -> fetch("https://example.invalid/ping")
                    (if (i32.eq (local.get $tag) (i32.const 102))
                        (then
                            (call $fetch (i32.const 0) (i32.const 1000) (i32.const 28) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 400))
                            (if (i32.ne (i32.load (i32.const 400)) (i32.const 0))
                                (then
                                    (i32.store (i32.const 2000) (i32.const 1))
                                    (i32.store (i32.const 2004) (i32.load (i32.const 404)))
                                    (i32.store (i32.const 2008) (i32.load (i32.const 408)))
                                    (return (i32.const 2000))))
                            ;; response at 400: +0 disc, +4 hdr ptr, +8 hdr len, +12 body ptr, +16 body len
                            (return (call $ok_cmd (i32.load (i32.const 412)) (i32.load (i32.const 416))))))

                    ;; 's' -> fetch-stream & sum chunks into mem[1600] ("chunks=09")
                    (if (i32.eq (local.get $tag) (i32.const 115))
                        (then
                            (call $stream (i32.const 0) (i32.const 1000) (i32.const 28) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 400))
                            (if (i32.ne (i32.load (i32.const 400)) (i32.const 0))
                                (then
                                    (i32.store (i32.const 2000) (i32.const 1))
                                    (i32.store (i32.const 2004) (i32.load (i32.const 404)))
                                    (i32.store (i32.const 2008) (i32.load (i32.const 408)))
                                    (return (i32.const 2000))))
                            (local.set $handle (i32.load (i32.const 404)))
                            (local.set $total (i32.const 0))
                            (block $done
                                (loop $more
                                    (call $chunk (local.get $handle) (i32.const 420))
                                    (if (i32.ne (i32.load (i32.const 420)) (i32.const 0))
                                        (then unreachable))
                                    ;; option<list<u8>> at 424: +0 some, +4 ptr, +8 len
                                    (br_if $done (i32.eq (i32.load (i32.const 424)) (i32.const 0)))
                                    (local.set $total (i32.add (local.get $total) (i32.load (i32.const 432))))
                                    (br $more)))
                            (i32.store8 (i32.const 1600) (i32.add (i32.const 48) (local.get $total)))
                            (return (call $ok_cmd (i32.const 1600) (i32.const 1)))))

                    ;; 'g' -> latest-github-release or tag
                    (if (i32.eq (local.get $tag) (i32.const 103))
                        (then
                            (if (i32.eq (local.get $id_len) (i32.const 6)) ;; "gh-tag"
                                (then
                                    (call $gh_tag (i32.const 1120) (i32.const 12) (i32.const 1140) (i32.const 6) (i32.const 400)))
                                (else
                                    (call $gh_latest (i32.const 1120) (i32.const 12) (i32.const 1) (i32.const 0) (i32.const 400))))
                            (if (i32.ne (i32.load (i32.const 400)) (i32.const 0))
                                (then
                                    (i32.store (i32.const 2000) (i32.const 1))
                                    (i32.store (i32.const 2004) (i32.load (i32.const 404)))
                                    (i32.store (i32.const 2008) (i32.load (i32.const 408)))
                                    (return (i32.const 2000))))
                            ;; github-release: +0 disc, +4 version ptr, +8 version len
                            (return (call $ok_cmd (i32.load (i32.const 404)) (i32.load (i32.const 408))))))

                    ;; 'd' -> download-file("https://example.invalid/raw.txt", "saved.txt", Uncompressed=5)
                    (if (i32.eq (local.get $tag) (i32.const 100))
                        (then
                            (call $dl (i32.const 1050) (i32.const 31) (i32.const 1100) (i32.const 9) (i32.const 5) (i32.const 400))
                            (return (call $ret_res (i32.const 400)))))

                    ;; 'b' -> "badpkg:<pkg>": verify latest, installed, and install all reject unsafe npm identifiers
                    (if (i32.eq (local.get $tag) (i32.const 98))
                        (then
                            (call $npm_latest (i32.add (local.get $id_ptr) (i32.const 7)) (i32.sub (local.get $id_len) (i32.const 7)) (i32.const 400))
                            (if (i32.eq (i32.load (i32.const 400)) (i32.const 0))
                                (then unreachable))
                            (call $npm_has (i32.add (local.get $id_ptr) (i32.const 7)) (i32.sub (local.get $id_len) (i32.const 7)) (i32.const 400))
                            (if (i32.eq (i32.load (i32.const 400)) (i32.const 0))
                                (then unreachable))
                            (call $npm_inst (i32.add (local.get $id_ptr) (i32.const 7)) (i32.sub (local.get $id_len) (i32.const 7)) (i32.const 1180) (i32.const 5) (i32.const 400))
                            (return (call $ret_res (i32.const 400)))))

                    ;; 'n' -> "npm-install" vs "npm-has"
                    (if (i32.eq (local.get $tag) (i32.const 110))
                        (then
                            (if (i32.eq (local.get $id_len) (i32.const 7)) ;; "npm-has"
                                (then
                                    (call $npm_has (i32.const 1160) (i32.const 7) (i32.const 400))
                                    (if (i32.ne (i32.load (i32.const 400)) (i32.const 0))
                                        (then unreachable))
                                    ;; +4 some, +8 ptr, +12 len
                                    (if (i32.eq (i32.load (i32.const 404)) (i32.const 0))
                                        (then (return (call $ok_cmd (i32.const 1180) (i32.const 0)))))
                                    (return (call $ok_cmd (i32.load (i32.const 408)) (i32.load (i32.const 412)))))
                                (else
                                    (call $npm_inst (i32.const 1160) (i32.const 7) (i32.const 1180) (i32.const 5) (i32.const 400))
                                    (return (call $ret_res (i32.const 400)))))))

                    ;; 'p' -> process::run-command(CARGO, ["--version"], [])
                    ;; 1 arg at 340: (ptr=1400, len=9)
                    (i32.store (i32.const 340) (i32.const 1400))
                    (i32.store (i32.const 344) (i32.const 9))
                    (call $proc (i32.const 1200) (i32.const {cargo_hex_len}) (i32.const 340) (i32.const 1) (i32.const 0) (i32.const 0) (i32.const 400))
                    (if (i32.ne (i32.load (i32.const 400)) (i32.const 0))
                        (then
                            (i32.store (i32.const 2000) (i32.const 1))
                            (i32.store (i32.const 2004) (i32.load (i32.const 404)))
                            (i32.store (i32.const 2008) (i32.load (i32.const 408)))
                            (return (i32.const 2000))))
                    ;; output: +0 disc, +4 status_some, +8 status_val, +12 stdout_ptr, +16 stdout_len, +20 stderr_ptr, +24 stderr_len
                    (call $ok_cmd (i32.load (i32.const 412)) (i32.load (i32.const 416))))
            )
            (core instance $i (instantiate $m
                (with "mem" (instance $mem))
                (with "host" (instance
                    (export "fetch" (func $c-fetch))
                    (export "stream" (func $c-stream))
                    (export "chunk" (func $c-chunk))
                    (export "gh_latest" (func $c-gh-latest))
                    (export "gh_tag" (func $c-gh-tag))
                    (export "npm_latest" (func $c-npm-latest))
                    (export "npm_inst" (func $c-npm-inst))
                    (export "npm_has" (func $c-npm-has))
                    (export "proc" (func $c-proc))
                    (export "dl" (func $c-dl))
                    (export "status" (func $c-status))
                    (export "drop_wt" (func $drop-wt))))))
            (func (export "init-extension") (canon lift (core func $i "init")))
            (func (export "language-server-command") (param "language-server-id" string) (param "worktree" (borrow $wt))
                (result (result $cmd (error string)))
                (canon lift (core func $i "ls_cmd") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap();

    host.set_zed_host_callbacks(ZedHostCallbacks {
        http: mock_http.clone(),
        ..Default::default()
    });
    let id = install_zed(&host, "zed-caps-test", &wasm);
    let ws = tempfile::tempdir().unwrap();
    let wt = ZedWorktreeSnapshot::new(1, ws.path());

    // 1. Fail-closed with no approval callback configured.
    for ls in ["fetch", "stream", "gh-latest", "dl", "npm-inst", "proc"] {
        let err = host
            .zed_language_server_command(&id, ls, &wt)
            .expect_err("sensitive capability must deny by default");
        assert!(err.contains("denied"), "unexpected error for {ls}: {err}");
    }
    assert!(mock_http.seen_urls().is_empty());

    // Check recorded LS installation status transitions from init-extension.
    let status = host.zed_extension_status(&id).unwrap();
    assert_eq!(
        status.ls_statuses,
        vec![("ls-main".to_owned(), ZedLsInstallationStatus::None)]
    );

    // 2. Selective policy allowing network/github/download while denying process/npm install.
    let recorded_reqs = Arc::new(Mutex::new(Vec::new()));
    let recorded_copy = recorded_reqs.clone();
    host.set_zed_approval_callback(Arc::new(move |req| {
        recorded_copy.lock().unwrap().push(req.kind);
        matches!(
            req.kind,
            ZedCapabilityKind::HttpRequest
                | ZedCapabilityKind::GithubApi
                | ZedCapabilityKind::DownloadFile
        )
    }));

    assert_eq!(
        host.zed_language_server_command(&id, "fetch", &wt)
            .unwrap()
            .command,
        "pong-body"
    );
    assert_eq!(
        host.zed_language_server_command(&id, "stream", &wt)
            .unwrap()
            .command,
        "9"
    );
    assert_eq!(
        host.zed_language_server_command(&id, "gh-latest", &wt)
            .unwrap()
            .command,
        "v1.2.3"
    );
    assert_eq!(
        host.zed_language_server_command(&id, "gh-tag", &wt)
            .unwrap()
            .command,
        "v1.0.0"
    );
    host.zed_language_server_command(&id, "dl", &wt).unwrap();
    assert_eq!(
        fs::read_to_string(workdir_path(profile.path(), &id).unwrap().join("saved.txt")).unwrap(),
        "hello-dl"
    );

    let err_npm = host
        .zed_language_server_command(&id, "npm-inst", &wt)
        .err()
        .unwrap();
    assert!(err_npm.contains("rejected"));
    let err_proc = host
        .zed_language_server_command(&id, "proc", &wt)
        .err()
        .unwrap();
    assert!(err_proc.contains("rejected"));

    // Pre-seeded node_modules package version works safely inside sandbox.
    let pkg_dir = workdir_path(profile.path(), &id)
        .unwrap()
        .join("node_modules/ark-lsp");
    fs::create_dir_all(&pkg_dir).unwrap();
    fs::write(
        pkg_dir.join("package.json"),
        r#"{"name":"ark-lsp","version":"2.4.1"}"#,
    )
    .unwrap();
    assert_eq!(
        host.zed_language_server_command(&id, "npm-has", &wt)
            .unwrap()
            .command,
        "2.4.1"
    );

    // 3. Approve process::run-command and execute `cargo --version`.
    host.set_zed_approval_callback(Arc::new(|_| true));
    let proc_out = host.zed_language_server_command(&id, "proc", &wt).unwrap();
    assert!(proc_out.command.contains("cargo"));

    // 4. Reject non-package protocols and specifiers across npm host functions even when approved.
    for bad in [
        "file:local",
        "foo@bar",
        "foo?x=1",
        "foo#frag",
        ".hidden",
        "-flag",
        "a..b",
        "@scope/a/b",
        "@/pkg",
    ] {
        let err = host
            .zed_language_server_command(&id, &format!("badpkg:{bad}"), &wt)
            .expect_err("unsafe npm package identifier must be rejected");
        assert!(err.contains("Invalid npm package"), "unexpected err: {err}");
    }
    assert!(
        !mock_http
            .seen_urls()
            .iter()
            .any(|u| u.contains("npmjs.org")),
        "invalid npm package name must not hit HTTP client"
    );
}

#[test]
fn download_file_extracts_archives_safely_and_blocks_traversal() {
    let profile = tempfile::tempdir().unwrap();
    let rt = ZedRuntime::new().unwrap();
    let mock_http = Arc::new(MockHttpServer::default());
    mock_http.register(
        "https://example.invalid/file.gz",
        gzip_bytes(b"gz-payload"),
        None,
    );
    mock_http.register(
        "https://example.invalid/bundle.tar.gz",
        tar_gz_bytes(&[("bin/lsp-server", b"#!/bin/sh\necho hi\n", 0o644)]),
        None,
    );
    mock_http.register(
        "https://example.invalid/bundle.zip",
        zip_bytes(&[("sub/tool.txt", b"zip-ok")]),
        None,
    );
    mock_http.register(
        "https://example.invalid/evil-dotdot.tar.gz",
        tar_gz_with_raw_header_path("../outside.txt", false),
        None,
    );
    mock_http.register(
        "https://example.invalid/evil-symlink.tar.gz",
        tar_gz_with_raw_header_path("bin/link", true),
        None,
    );
    mock_http.register(
        "https://example.invalid/evil.zip",
        zip_bytes(&[("../../outside.txt", b"boom")]),
        None,
    );

    let esc = api_version_custom(0, 8, 0);
    // Uses ls_id as "<mode><url>|<target_path>":
    // mode '1'=gzip(2), '2'=gzip-tar(3), '3'=zip(4), 'x'=make-file-executable
    let wasm = wat::parse_str(format!(
        r#"(component
            (type $dl-t (enum "bzip2" "bzip2-tar" "gzip" "gzip-tar" "zip" "uncompressed"))
            (import "downloaded-file-type" (type $dl-type (eq $dl-t)))
            (type $env-vars (list (tuple string string)))
            (type $cmd-t (record (field "command" string) (field "args" (list string)) (field "env" $env-vars)))
            (export $cmd "command" (type $cmd-t))
            (import "worktree" (type $wt (sub resource)))
            (import "download-file" (func $dl-file (param "url" string) (param "file-path" string) (param "file-type" $dl-type) (result (result (error string)))))
            (import "make-file-executable" (func $chmod-x (param "filepath" string) (result (result (error string)))))

            {SHIM_MEM_WAT}
            (core func $drop-wt (canon resource.drop $wt))
            (core func $c-dl (canon lower (func $dl-file) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-chmod (canon lower (func $chmod-x) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))

            (core module $m
                (@custom "zed:api-version" "{esc}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "host" "dl" (func $dl (param i32 i32 i32 i32 i32 i32)))
                (import "host" "chmod" (func $chmod (param i32 i32 i32)))
                (import "host" "drop_wt" (func $drop_wt (param i32)))
                (export "realloc" (func $realloc))
                (data (i32.const 100) "ok")
                (func (export "init"))
                (func (export "ls_cmd") (param $p i32) (param $len i32) (param $wt i32) (result i32)
                    (local $mode i32)
                    (local $sep i32)
                    (local $idx i32)
                    (call $drop_wt (local.get $wt))
                    (local.set $mode (i32.load8_u (local.get $p)))
                    (if (i32.eq (local.get $mode) (i32.const 120)) ;; 'x'
                        (then
                            (call $chmod (i32.add (local.get $p) (i32.const 1)) (i32.sub (local.get $len) (i32.const 1)) (i32.const 400)))
                        (else
                            (local.set $idx (i32.const 1))
                            (block $found
                                (loop $scan
                                    (if (i32.ge_u (local.get $idx) (local.get $len)) (then unreachable))
                                    (if (i32.eq (i32.load8_u (i32.add (local.get $p) (local.get $idx))) (i32.const 124)) ;; '|'
                                        (then (local.set $sep (local.get $idx)) (br $found)))
                                    (local.set $idx (i32.add (local.get $idx) (i32.const 1)))
                                    (br $scan)))
                            (call $dl
                                (i32.add (local.get $p) (i32.const 1))
                                (i32.sub (local.get $sep) (i32.const 1))
                                (i32.add (local.get $p) (i32.add (local.get $sep) (i32.const 1)))
                                (i32.sub (i32.sub (local.get $len) (local.get $sep)) (i32.const 1))
                                (i32.sub (local.get $mode) (i32.const 47)) ;; '1'->2(Gzip), '2'->3(GzipTar), '3'->4(Zip)
                                (i32.const 400))))
                    (if (i32.eq (i32.load (i32.const 400)) (i32.const 0))
                        (then
                            (i32.store (i32.const 500) (i32.const 0))
                            (i32.store (i32.const 504) (i32.const 100))
                            (i32.store (i32.const 508) (i32.const 2))
                            (i32.store (i32.const 512) (i32.const 0))
                            (i32.store (i32.const 516) (i32.const 0))
                            (i32.store (i32.const 520) (i32.const 0))
                            (i32.store (i32.const 524) (i32.const 0))
                            (return (i32.const 500))))
                    (i32.store (i32.const 500) (i32.const 1))
                    (i32.store (i32.const 504) (i32.load (i32.const 404)))
                    (i32.store (i32.const 508) (i32.load (i32.const 408)))
                    (i32.const 500))
            )
            (core instance $i (instantiate $m
                (with "mem" (instance $mem))
                (with "host" (instance (export "dl" (func $c-dl)) (export "chmod" (func $c-chmod)) (export "drop_wt" (func $drop-wt))))))
            (func (export "init-extension") (canon lift (core func $i "init")))
            (func (export "language-server-command") (param "language-server-id" string) (param "worktree" (borrow $wt))
                (result (result $cmd (error string)))
                (canon lift (core func $i "ls_cmd") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap();

    let inst = rt
        .compile(
            profile.path(),
            "dl-ext",
            &wasm,
            ZedHostCallbacks {
                approval: Some(Arc::new(|_| true)),
                http: mock_http,
                ..Default::default()
            },
        )
        .unwrap();
    let ws = tempfile::tempdir().unwrap();
    let wt = ZedWorktreeSnapshot::new(1, ws.path());

    // Valid Gzip, GzipTar, Zip + make-file-executable inside sandbox.
    inst.language_server_command(
        "1https://example.invalid/file.gz|plain.txt",
        &wt,
        ZedCallKind::Background,
    )
    .unwrap();
    inst.language_server_command(
        "2https://example.invalid/bundle.tar.gz|tar-out",
        &wt,
        ZedCallKind::Background,
    )
    .unwrap();
    inst.language_server_command(
        "3https://example.invalid/bundle.zip|zip-out",
        &wt,
        ZedCallKind::Background,
    )
    .unwrap();
    inst.language_server_command("xtar-out/bin/lsp-server", &wt, ZedCallKind::Interactive)
        .unwrap();

    assert_eq!(
        fs::read_to_string(inst.workdir().join("plain.txt")).unwrap(),
        "gz-payload"
    );
    assert_eq!(
        fs::read_to_string(inst.workdir().join("tar-out/bin/lsp-server")).unwrap(),
        "#!/bin/sh\necho hi\n"
    );
    assert_eq!(
        fs::read_to_string(inst.workdir().join("zip-out/sub/tool.txt")).unwrap(),
        "zip-ok"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(inst.workdir().join("tar-out/bin/lsp-server"))
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(mode & 0o111, 0);
    }

    // Path traversal, archive symlinks, and parent chmod must all fail cleanly.
    for bad in [
        "1https://example.invalid/file.gz|../escape.txt",
        "2https://example.invalid/evil-dotdot.tar.gz|.",
        "2https://example.invalid/evil-symlink.tar.gz|.",
        "3https://example.invalid/evil.zip|.",
        "x../escape.txt",
    ] {
        assert!(
            inst.language_server_command(bad, &wt, ZedCallKind::Background)
                .is_err(),
            "expected failure for {bad}"
        );
    }
    assert!(!profile.path().join("zed-work/outside.txt").exists());
    assert!(!profile.path().join("zed-work/escape.txt").exists());
}

#[test]
fn worktree_project_kv_and_settings_enforce_workspace_isolation() {
    let profile = tempfile::tempdir().unwrap();
    let rt = ZedRuntime::new().unwrap();
    let ws = tempfile::tempdir().unwrap();
    fs::create_dir_all(ws.path().join("src")).unwrap();
    fs::write(ws.path().join("src/main.ets"), "export function hi() {}").unwrap();
    fs::write(ws.path().join(".env"), "DB_PASSWORD=nope").unwrap();
    fs::write(ws.path().join("id_rsa"), "PRIVATE").unwrap();
    #[cfg(unix)]
    let _outside = {
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "OUTSIDE").unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            ws.path().join("src/escape_link.txt"),
        )
        .unwrap();
        outside
    };

    let esc = api_version_custom(0, 8, 0);
    let cargo_name = Path::new(env!("CARGO"))
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let cargo_name_len = cargo_name.len();

    let wasm = wat::parse_str(format!(
        r#"(component
            (type $env-vars (list (tuple string string)))
            (type $cmd-t (record (field "command" string) (field "args" (list string)) (field "env" $env-vars)))
            (export $cmd "command" (type $cmd-t))
            (type $settings-loc-t (record (field "worktree-id" u64) (field "path" string)))
            (import "settings-location" (type $settings-loc (eq $settings-loc-t)))

            (import "worktree" (type $wt (sub resource)))
            (import "project" (type $proj (sub resource)))
            (import "key-value-store" (type $kv (sub resource)))

            (import "[method]worktree.id" (func $wt-id (param "self" (borrow $wt)) (result u64)))
            (import "[method]worktree.root-path" (func $wt-root (param "self" (borrow $wt)) (result string)))
            (import "[method]worktree.read-text-file" (func $wt-read (param "self" (borrow $wt)) (param "path" string) (result (result string (error string)))))
            (import "[method]worktree.which" (func $wt-which (param "self" (borrow $wt)) (param "binary-name" string) (result (option string))))
            (import "[method]worktree.shell-env" (func $wt-env (param "self" (borrow $wt)) (result $env-vars)))
            (import "[method]project.worktree-ids" (func $proj-ids (param "self" (borrow $proj)) (result (list u64))))
            (import "[method]key-value-store.insert" (func $kv-ins (param "self" (borrow $kv)) (param "key" string) (param "value" string) (result (result (error string)))))
            (import "get-settings" (func $get-settings (param "path" (option $settings-loc)) (param "category" string) (param "key" (option string)) (result (result string (error string)))))

            {SHIM_MEM_WAT}
            (core func $drop-wt (canon resource.drop $wt))
            (core func $drop-proj (canon resource.drop $proj))
            (core func $drop-kv (canon resource.drop $kv))
            (core func $c-wt-id (canon lower (func $wt-id)))
            (core func $c-wt-root (canon lower (func $wt-root) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-wt-read (canon lower (func $wt-read) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-wt-which (canon lower (func $wt-which) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-wt-env (canon lower (func $wt-env) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-proj-ids (canon lower (func $proj-ids) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-kv-ins (canon lower (func $kv-ins) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-settings (canon lower (func $get-settings) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))

            (core module $m
                (@custom "zed:api-version" "{esc}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "h" "wt_id" (func $wt_id (param i32) (result i64)))
                (import "h" "wt_root" (func $wt_root (param i32 i32)))
                (import "h" "wt_read" (func $wt_read (param i32 i32 i32 i32)))
                (import "h" "wt_which" (func $wt_which (param i32 i32 i32 i32)))
                (import "h" "wt_env" (func $wt_env (param i32 i32)))
                (import "h" "proj_ids" (func $proj_ids (param i32 i32)))
                (import "h" "kv_ins" (func $kv_ins (param i32 i32 i32 i32 i32 i32)))
                (import "h" "settings" (func $settings (param i32 i64 i32 i32 i32 i32 i32 i32 i32 i32)))
                (import "h" "drop_wt" (func $drop_wt (param i32)))
                (import "h" "drop_proj" (func $drop_proj (param i32)))
                (import "h" "drop_kv" (func $drop_kv (param i32)))
                (export "realloc" (func $realloc))

                (data (i32.const 100) "{cargo_name}")
                (data (i32.const 160) "language")
                (data (i32.const 180) "doc-key")
                (data (i32.const 200) "doc-val")
                (data (i32.const 220) "mcp-bin")

                (func (export "init"))

                ;; ls_id is the relative file path to read inside worktree, or "check-meta"
                (func (export "ls_cmd") (param $p i32) (param $len i32) (param $wt i32) (result i32)
                    ;; If starts with "check-meta" ('c' = 99 and len 10): check id, which, env, settings
                    (if (i32.and (i32.eq (local.get $len) (i32.const 10)) (i32.eq (i32.load8_u (local.get $p)) (i32.const 99)))
                        (then
                            (if (i64.ne (call $wt_id (local.get $wt)) (i64.const 77))
                                (then unreachable))
                            (call $wt_root (local.get $wt) (i32.const 400))
                            (if (i32.eq (i32.load (i32.const 404)) (i32.const 0))
                                (then unreachable))
                            (call $wt_which (local.get $wt) (i32.const 100) (i32.const {cargo_name_len}) (i32.const 420))
                            (if (i32.ne (i32.load (i32.const 420)) (i32.const 1))
                                (then unreachable))
                            ;; shell_env returns list of (ptr,len, ptr,len); ensure sanitized count == 1 (only SAFE_VAR)
                            (call $wt_env (local.get $wt) (i32.const 440))
                            (if (i32.ne (i32.load (i32.const 444)) (i32.const 1))
                                (then unreachable))
                            ;; get-settings("language", None) -> Ok JSON
                            (call $settings (i32.const 0) (i64.const 0) (i32.const 0) (i32.const 0) (i32.const 160) (i32.const 8) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 460))
                            (if (i32.ne (i32.load (i32.const 460)) (i32.const 0))
                                (then unreachable))
                            (i32.store (i32.const 600) (i32.const 0))
                            (i32.store (i32.const 604) (i32.load (i32.const 464)))
                            (i32.store (i32.const 608) (i32.load (i32.const 468)))
                            (i32.store (i32.const 612) (i32.const 0))
                            (i32.store (i32.const 616) (i32.const 0))
                            (i32.store (i32.const 620) (i32.const 0))
                            (i32.store (i32.const 624) (i32.const 0))
                            (call $drop_wt (local.get $wt))
                            (return (i32.const 600))))
                    (call $wt_read (local.get $wt) (local.get $p) (local.get $len) (i32.const 500))
                    (call $drop_wt (local.get $wt))
                    (if (i32.eq (i32.load (i32.const 500)) (i32.const 0))
                        (then
                            (i32.store (i32.const 600) (i32.const 0))
                            (i32.store (i32.const 604) (i32.load (i32.const 504)))
                            (i32.store (i32.const 608) (i32.load (i32.const 508)))
                            (i32.store (i32.const 612) (i32.const 0))
                            (i32.store (i32.const 616) (i32.const 0))
                            (i32.store (i32.const 620) (i32.const 0))
                            (i32.store (i32.const 624) (i32.const 0))
                            (return (i32.const 600))))
                    (i32.store (i32.const 600) (i32.const 1))
                    (i32.store (i32.const 604) (i32.load (i32.const 504)))
                    (i32.store (i32.const 608) (i32.load (i32.const 508)))
                    (i32.const 600))

                (func (export "ctx_cmd") (param i32 i32) (param $proj i32) (result i32)
                    (call $proj_ids (local.get $proj) (i32.const 560))
                    (call $drop_proj (local.get $proj))
                    ;; project.worktree_ids must have len == 2 ([77, 88])
                    (if (i32.ne (i32.load (i32.const 564)) (i32.const 2))
                        (then unreachable))
                    (i32.store (i32.const 600) (i32.const 0))
                    (i32.store (i32.const 604) (i32.const 220))
                    (i32.store (i32.const 608) (i32.const 7))
                    (i32.store (i32.const 612) (i32.const 0))
                    (i32.store (i32.const 616) (i32.const 0))
                    (i32.store (i32.const 620) (i32.const 0))
                    (i32.store (i32.const 624) (i32.const 0))
                    (i32.const 600))

                (func (export "idx_docs") (param i32 i32 i32 i32) (param $kv i32) (result i32)
                    (call $kv_ins (local.get $kv) (i32.const 180) (i32.const 7) (i32.const 200) (i32.const 7) (i32.const 580))
                    (call $drop_kv (local.get $kv))
                    (i32.const 580))
            )
            (core instance $i (instantiate $m
                (with "mem" (instance $mem))
                (with "h" (instance
                    (export "wt_id" (func $c-wt-id))
                    (export "wt_root" (func $c-wt-root))
                    (export "wt_read" (func $c-wt-read))
                    (export "wt_which" (func $c-wt-which))
                    (export "wt_env" (func $c-wt-env))
                    (export "proj_ids" (func $c-proj-ids))
                    (export "kv_ins" (func $c-kv-ins))
                    (export "settings" (func $c-settings))
                    (export "drop_wt" (func $drop-wt))
                    (export "drop_proj" (func $drop-proj))
                    (export "drop_kv" (func $drop-kv))))))
            (func (export "init-extension") (canon lift (core func $i "init")))
            (func (export "language-server-command") (param "language-server-id" string) (param "worktree" (borrow $wt))
                (result (result $cmd (error string)))
                (canon lift (core func $i "ls_cmd") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "context-server-command") (param "context-server-id" string) (param "project" (borrow $proj))
                (result (result $cmd (error string)))
                (canon lift (core func $i "ctx_cmd") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "index-docs") (param "provider-name" string) (param "package-name" string) (param "database" (borrow $kv))
                (result (result (error string)))
                (canon lift (core func $i "idx_docs") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap();

    let inst = rt
        .compile(profile.path(), "wt-ext", &wasm, ZedHostCallbacks::default())
        .unwrap();
    let wt = ZedWorktreeSnapshot {
        id: 77,
        root_path: ws.path().to_path_buf(),
        shell_env: vec![
            ("SAFE_VAR".into(), "ok".into()),
            ("MY_API_KEY".into(), "secret".into()),
            ("GITHUB_TOKEN".into(), "secret2".into()),
        ],
    };

    assert_eq!(
        inst.language_server_command("src/main.ets", &wt, ZedCallKind::Interactive)
            .unwrap()
            .command,
        "export function hi() {}"
    );
    let settings_cmd = inst
        .language_server_command("check-meta", &wt, ZedCallKind::Interactive)
        .unwrap();
    assert!(settings_cmd.command.contains("tab_size"));

    // Escape/protected files must be rejected cleanly.
    for blocked in [
        "../secret.txt",
        "/etc/passwd",
        ".env",
        "id_rsa",
        #[cfg(unix)]
        "src/escape_link.txt",
    ] {
        assert!(
            inst.language_server_command(blocked, &wt, ZedCallKind::Interactive)
                .is_err(),
            "expected read-text-file rejection for {blocked}"
        );
    }

    let proj = ZedProjectSnapshot {
        worktree_ids: vec![77, 88],
    };
    let ctx_cmd = inst
        .context_server_command("mcp", &proj, ZedCallKind::Interactive)
        .unwrap();
    assert_eq!(ctx_cmd.command, "mcp-bin");

    let kv = inst
        .index_docs("docs-rs", "serde", ZedCallKind::Background)
        .unwrap();
    assert_eq!(kv.get("doc-key").map(String::as_str), Some("doc-val"));
}

#[test]
fn multi_version_exports_and_platform_work_across_v0_0_1_v0_0_6_v0_1_0_v0_6_0_and_v0_8_0() {
    let profile = tempfile::tempdir().unwrap();
    let rt = ZedRuntime::new().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let wt = ZedWorktreeSnapshot::new(1, ws.path());

    // 1. v0.0.1 legacy ABI (`language-server-config`, `platform` import -> returns os/arch tag).
    let esc_001 = api_version_custom(0, 0, 1);
    let wasm_001 = wat::parse_str(format!(
        r#"(component
            (import "zed:extension/platform" (instance $plat
                (type $os-t (enum "mac" "linux" "windows"))
                (type $arch-t (enum "aarch64" "x86" "x8664"))
                (export "os" (type $os (eq $os-t)))
                (export "architecture" (type $arch (eq $arch-t)))
            ))
            (alias export $plat "os" (type $os))
            (alias export $plat "architecture" (type $arch))
            (type $env-vars (list (tuple string string)))
            (type $cmd-t (record (field "command" string) (field "args" (list string)) (field "env" $env-vars)))
            (export $cmd "command" (type $cmd-t))
            (type $ls-cfg-t (record (field "name" string) (field "language-name" string)))
            (export $ls-cfg "language-server-config" (type $ls-cfg-t))
            (import "worktree" (type $wt (sub resource)))
            (import "current-platform" (func $cur-plat (result (tuple $os $arch))))

            {SHIM_MEM_WAT}
            (core func $drop-wt (canon resource.drop $wt))
            (core func $c-plat (canon lower (func $cur-plat) (memory (core memory $mem "memory"))))

            (core module $m
                (@custom "zed:api-version" "{esc_001}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "h" "plat" (func $plat (param i32)))
                (import "h" "drop_wt" (func $drop_wt (param i32)))
                (export "realloc" (func $realloc))
                (data (i32.const 100) "v001-win-x86")
                (func (export "init"))
                (func (export "ls_cmd") (param i32 i32 i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    ;; Windows=2, X86=1 (u8 packed in tuple<os, architecture>)
                    (call $plat (i32.const 300))
                    (if (i32.ne (i32.load8_u (i32.const 300)) (i32.const 2)) (then unreachable))
                    (if (i32.ne (i32.load8_u (i32.const 301)) (i32.const 1)) (then unreachable))
                    (i32.store (i32.const 400) (i32.const 0))
                    (i32.store (i32.const 404) (i32.const 100))
                    (i32.store (i32.const 408) (i32.const 12))
                    (i32.store (i32.const 412) (i32.const 0))
                    (i32.store (i32.const 416) (i32.const 0))
                    (i32.store (i32.const 420) (i32.const 0))
                    (i32.store (i32.const 424) (i32.const 0))
                    (i32.const 400))
            )
            (core instance $i (instantiate $m
                (with "mem" (instance $mem))
                (with "h" (instance (export "plat" (func $c-plat)) (export "drop_wt" (func $drop-wt))))))
            (func (export "init-extension") (canon lift (core func $i "init")))
            (func (export "language-server-command") (param "config" $ls-cfg) (param "worktree" (borrow $wt))
                (result (result $cmd (error string)))
                (canon lift (core func $i "ls_cmd") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap();
    let inst_001 = rt
        .compile(
            profile.path(),
            "legacy-001",
            &wasm_001,
            ZedHostCallbacks {
                platform: Some((ZedOs::Windows, ZedArchitecture::X86)),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        inst_001
            .language_server_command("ark", &wt, ZedCallKind::Interactive)
            .unwrap()
            .command,
        "v001-win-x86"
    );

    // 2. v0.6.0 DAP ABI (also covers v0.7.0): `get-dap-binary`, `dap-request-kind`, `dap-locator-create-scenario`, `resolve-tcp-template` (u32 host).
    for (min, expected_track) in [(6, ZedApiVersion::V0_6_0), (7, ZedApiVersion::V0_6_0)] {
        let esc_060 = api_version_custom(0, min, 0);
        let wasm_dap = wat::parse_str(format!(
            r#"(component
                (import "worktree" (type $wt (sub resource)))
                (import "zed:extension/dap" (instance $dap
                    (type $tt-t (record (field "port" (option u16)) (field "host" (option u32)) (field "timeout" (option u64))))
                    (export "tcp-arguments-template" (type $tt (eq $tt-t)))
                    (type $ta-t (record (field "port" u16) (field "host" u32) (field "timeout" (option u64))))
                    (export "tcp-arguments" (type $ta (eq $ta-t)))
                    (type $sr-t (enum "launch" "attach"))
                    (export "start-debugging-request-arguments-request" (type $sr (eq $sr-t)))
                    (type $sa-t (record (field "configuration" string) (field "request" $sr)))
                    (export "start-debugging-request-arguments" (type $sa (eq $sa-t)))
                    (type $ev-t (list (tuple string string)))
                    (type $dt-t (record (field "label" string) (field "adapter" string) (field "config" string) (field "tcp-connection" (option $tt))))
                    (export "debug-task-definition" (type $dt (eq $dt-t)))
                    (type $db-t (record (field "command" (option string)) (field "arguments" (list string)) (field "envs" $ev-t) (field "cwd" (option string)) (field "connection" (option $ta)) (field "request-args" $sa)))
                    (export "debug-adapter-binary" (type $db (eq $db-t)))
                    (export "resolve-tcp-template" (func (param "template" $tt) (result (result $ta (error string)))))
                ))
                (alias export $dap "start-debugging-request-arguments-request" (type $start-req))
                (alias export $dap "debug-task-definition" (type $dbg-task))
                (alias export $dap "debug-adapter-binary" (type $dap-bin))

                {SHIM_MEM_WAT}
                (core func $drop-wt (canon resource.drop $wt))
                (core func $c-tcp (canon lower (func $dap "resolve-tcp-template") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))

                (core module $m
                    (@custom "zed:api-version" "{esc_060}")
                    (import "mem" "memory" (memory 2))
                    (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                    (import "h" "tcp" (func $tcp (param i32 i32 i32 i32 i32 i64 i32)))
                    (import "h" "drop_wt" (func $drop_wt (param i32)))
                    (export "realloc" (func $realloc))
                    (data (i32.const 100) "lldb-dap")
                    (data (i32.const 120) "{{\"program\":\"a\"}}")
                    (func (export "init"))
                    (func (export "get_dap") (param $in i32) (result i32)
                        ;; adapter(8) + config(label 8 + adapter 8 + cfg 8 + tcp_opt 40 = 64) + user_path(12) -> wt at offset 84
                        (call $drop_wt (i32.load (i32.add (local.get $in) (i32.const 84))))
                        ;; Ask host to resolve ephemeral localhost TCP port (port=None, host=None, timeout=None)
                        (call $tcp (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i64.const 0) (i32.const 400))
                        (if (i32.ne (i32.load (i32.const 400)) (i32.const 0)) (then unreachable))
                        ;; Result<tcp-arguments, string> (align 8): +0 disc, +8 port(u16), +12 host(u32), +16 to_some, +24 to_val
                        ;; Result<DebugAdapterBinary, string> at 512 (align 8):
                        ;; +0 disc(Ok=0), +8 cmd_some(1), +12 cmd_ptr(100), +16 cmd_len(8),
                        ;; +20 args(0,0), +28 env(0,0), +36 cwd_some(0),
                        ;; +48 conn_some(1), +56 port(u16), +60 host(u32), +64 to_some(0),
                        ;; +80 req_cfg_ptr(120), +84 req_cfg_len(15), +88 req_kind(Launch=0)
                        (i32.store (i32.const 512) (i32.const 0))
                        (i32.store (i32.const 520) (i32.const 1))
                        (i32.store (i32.const 524) (i32.const 100))
                        (i32.store (i32.const 528) (i32.const 8))
                        (i32.store (i32.const 560) (i32.const 1))
                        (i32.store16 (i32.const 568) (i32.load16_u (i32.const 408)))
                        (i32.store (i32.const 572) (i32.load (i32.const 412)))
                        (i32.store (i32.const 592) (i32.const 120))
                        (i32.store (i32.const 596) (i32.const 15))
                        (i32.store (i32.const 600) (i32.const 0))
                        (i32.const 512))
                    (func (export "req_kind") (param i32 i32 i32 i32) (result i32)
                        ;; Return Ok(Attach = 1)
                        (i32.store (i32.const 600) (i32.const 0))
                        (i32.store (i32.const 604) (i32.const 1))
                        (i32.const 600))
                )
                (core instance $i (instantiate $m
                    (with "mem" (instance $mem))
                    (with "h" (instance (export "tcp" (func $c-tcp)) (export "drop_wt" (func $drop-wt))))))
                (func (export "init-extension") (canon lift (core func $i "init")))
                (func (export "get-dap-binary")
                    (param "adapter-name" string)
                    (param "config" $dbg-task)
                    (param "user-installed-path" (option string))
                    (param "worktree" (borrow $wt))
                    (result (result $dap-bin (error string)))
                    (canon lift (core func $i "get_dap") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
                (func (export "dap-request-kind")
                    (param "adapter-name" string)
                    (param "config" string)
                    (result (result $start-req (error string)))
                    (canon lift (core func $i "req_kind") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
        ))
        .unwrap();

        let inst = rt
            .compile(
                profile.path(),
                &format!("dap-v0-{min}"),
                &wasm_dap,
                ZedHostCallbacks::default(),
            )
            .unwrap();
        assert_eq!(inst.api_version(), expected_track);
        let task_def = ZedDebugTaskDefinition {
            label: "dbg".into(),
            adapter: "lldb".into(),
            config: "{}".into(),
            tcp_connection: None,
        };
        let bin = inst
            .get_dap_binary("lldb", &task_def, None, &wt, ZedCallKind::Background)
            .unwrap();
        assert_eq!(bin.command.as_deref(), Some("lldb-dap"));
        let conn = bin.connection.expect("resolved tcp port expected");
        assert_ne!(conn.port, 0);
        assert_eq!(conn.host, ZedIpAddress::V4([127, 0, 0, 1]));
        assert_eq!(
            inst.dap_request_kind("lldb", "{}", ZedCallKind::Interactive)
                .unwrap(),
            ZedDebugStartRequest::Attach
        );
    }

    // 3. v0.8.0 schema + completions/symbols + slash-command + context-server-configuration + DAP scenario/locator.
    let esc_080 = api_version_custom(0, 8, 0);
    let wasm_080 = wat::parse_str(format!(
        r#"(component
            (type $range-t (record (field "start" u32) (field "end" u32)))
            (export $range "range" (type $range-t))
            (type $env-vars (list (tuple string string)))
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
            (type $ipv4 (tuple u8 u8 u8 u8))
            (type $ipv6 (tuple u16 u16 u16 u16 u16 u16 u16 u16))
            (type $ip-addr-t (variant (case "ipv4" $ipv4) (case "ipv6" $ipv6)))
            (export $ip-addr "ip-address" (type $ip-addr-t))
            (type $tcp-tpl-t (record (field "port" (option u16)) (field "host" (option $ip-addr)) (field "timeout" (option u64))))
            (export $tcp-tpl "tcp-arguments-template" (type $tcp-tpl-t))
            (type $dbg-scenario-t (record (field "label" string) (field "adapter" string) (field "build" (option $build-def)) (field "config" string) (field "tcp-connection" (option $tcp-tpl))))
            (export $dbg-scenario "debug-scenario" (type $dbg-scenario-t))

            (import "worktree" (type $wt (sub resource)))
            (import "project" (type $proj (sub resource)))

            {SHIM_MEM_WAT}
            (core func $drop-wt (canon resource.drop $wt))
            (core func $drop-proj (canon resource.drop $proj))
            (core module $m
                (@custom "zed:api-version" "{esc_080}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "h" "drop_wt" (func $drop_wt (param i32)))
                (import "h" "drop_proj" (func $drop_proj (param i32)))
                (export "realloc" (func $realloc))
                (data (i32.const 100) "{{\"type\":\"object\"}}") ;; len 17
                (data (i32.const 140) "fn demo()")              ;; len 9
                (data (i32.const 160) "arg1")                   ;; len 4
                (data (i32.const 180) "slash-ok")               ;; len 8
                (data (i32.const 200) "Install readme")         ;; len 14
                (data (i32.const 220) "scen-label")             ;; len 10
                (data (i32.const 240) "lldb")                   ;; len 4
                (data (i32.const 260) "./out/bin")              ;; len 9

                (func (export "init"))
                (func (export "init_schema") (param i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 300) (i32.const 1))
                    (i32.store (i32.const 304) (i32.const 100))
                    (i32.store (i32.const 308) (i32.const 17))
                    (i32.const 300))
                (func (export "add_opts") (param i32 i32 i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 320) (i32.const 0))
                    (i32.store (i32.const 324) (i32.const 1))
                    (i32.store (i32.const 328) (i32.const 100))
                    (i32.store (i32.const 332) (i32.const 17))
                    (i32.const 320))
                ;; labels-for-completions/symbols -> Ok([Some(CodeLabel("fn demo()", [CodeRange(0..7)], 0..7))])
                (func (export "labels") (param i32 i32 i32 i32) (result i32)
                    ;; Span item at 400 (size 16: disc=0 CodeRange, start=0, end=7, unused)
                    (i32.store (i32.const 400) (i32.const 0))
                    (i32.store (i32.const 404) (i32.const 0))
                    (i32.store (i32.const 408) (i32.const 7))
                    ;; option<CodeLabel> item at 432: +0 some(1), +4 code_ptr(140), +8 code_len(9), +12 spans_ptr(400), +16 spans_len(1), +20 filter_start(0), +24 filter_end(7)
                    (i32.store (i32.const 432) (i32.const 1))
                    (i32.store (i32.const 436) (i32.const 140))
                    (i32.store (i32.const 440) (i32.const 9))
                    (i32.store (i32.const 444) (i32.const 400))
                    (i32.store (i32.const 448) (i32.const 1))
                    (i32.store (i32.const 452) (i32.const 0))
                    (i32.store (i32.const 456) (i32.const 7))
                    ;; Result<list<option<CodeLabel>>, string> at 480: disc=0, ptr=432, len=1
                    (i32.store (i32.const 480) (i32.const 0))
                    (i32.store (i32.const 484) (i32.const 432))
                    (i32.store (i32.const 488) (i32.const 1))
                    (i32.const 480))
                (func (export "comp_slash") (param i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)
                    ;; item at 500: label(160,4), new_text(160,4), run_command(true=1)
                    (i32.store (i32.const 500) (i32.const 160))
                    (i32.store (i32.const 504) (i32.const 4))
                    (i32.store (i32.const 508) (i32.const 160))
                    (i32.store (i32.const 512) (i32.const 4))
                    (i32.store8 (i32.const 516) (i32.const 1))
                    (i32.store (i32.const 520) (i32.const 0))
                    (i32.store (i32.const 524) (i32.const 500))
                    (i32.store (i32.const 528) (i32.const 1))
                    (i32.const 520))
                (func (export "run_slash") (param i32 i32 i32 i32 i32 i32 i32 i32 i32) (param $wt_some i32) (param $wt i32) (result i32)
                    (if (local.get $wt_some) (then (call $drop_wt (local.get $wt))))
                    (i32.store (i32.const 540) (i32.const 0))
                    (i32.store (i32.const 544) (i32.const 180))
                    (i32.store (i32.const 548) (i32.const 8))
                    (i32.store (i32.const 552) (i32.const 0))
                    (i32.store (i32.const 556) (i32.const 0))
                    (i32.const 540))
                (func (export "ctx_cfg") (param i32 i32) (param $proj i32) (result i32)
                    (call $drop_proj (local.get $proj))
                    ;; Ok(Some(ContextServerConfiguration)): +0 Ok, +4 Some, +8 inst(200,14), +16 schema(100,17), +24 default(100,17)
                    (i32.store (i32.const 560) (i32.const 0))
                    (i32.store (i32.const 564) (i32.const 1))
                    (i32.store (i32.const 568) (i32.const 200))
                    (i32.store (i32.const 572) (i32.const 14))
                    (i32.store (i32.const 576) (i32.const 100))
                    (i32.store (i32.const 580) (i32.const 17))
                    (i32.store (i32.const 584) (i32.const 100))
                    (i32.store (i32.const 588) (i32.const 17))
                    (i32.const 560))
                (func (export "suggest_docs") (param i32 i32) (result i32)
                    (i32.store (i32.const 600) (i32.const 160))
                    (i32.store (i32.const 604) (i32.const 4))
                    (i32.store (i32.const 624) (i32.const 0))
                    (i32.store (i32.const 628) (i32.const 600))
                    (i32.store (i32.const 632) (i32.const 1))
                    (i32.const 624))
                (func (export "cfg_to_scen") (param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)
                    ;; Result<DebugScenario, string> (align 8) at 704:
                    ;; +0 disc(0), +8 label(220,10), +16 adapter(240,4), +24 build(None=0), +84 cfg(100,17), +96 tcp(None=0)
                    (i32.store (i32.const 704) (i32.const 0))
                    (i32.store (i32.const 712) (i32.const 220))
                    (i32.store (i32.const 716) (i32.const 10))
                    (i32.store (i32.const 720) (i32.const 240))
                    (i32.store (i32.const 724) (i32.const 4))
                    (i32.store (i32.const 728) (i32.const 0))
                    (i32.store (i32.const 788) (i32.const 100))
                    (i32.store (i32.const 792) (i32.const 17))
                    (i32.store (i32.const 800) (i32.const 0))
                    (i32.const 704))
                (func (export "loc_create") (param i32) (result i32)
                    ;; return None (align 8 -> 840)
                    (i32.store (i32.const 840) (i32.const 0))
                    (i32.const 840))
                (func (export "run_loc") (param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)
                    ;; Ok(Attach(Some(42))): +0 Ok(0), +4 Attach(1), +8 some(1), +12 pid(42)
                    (i32.store (i32.const 880) (i32.const 0))
                    (i32.store (i32.const 884) (i32.const 1))
                    (i32.store (i32.const 888) (i32.const 1))
                    (i32.store (i32.const 892) (i32.const 42))
                    (i32.const 880))
            )
            (core instance $i (instantiate $m (with "mem" (instance $mem)) (with "h" (instance (export "drop_wt" (func $drop-wt)) (export "drop_proj" (func $drop-proj))))))
            (func (export "init-extension") (canon lift (core func $i "init")))
            (func (export "language-server-initialization-options-schema") (param "language-server-id" string) (param "worktree" (borrow $wt))
                (result (option string))
                (canon lift (core func $i "init_schema") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "language-server-additional-initialization-options") (param "language-server-id" string) (param "target-language-server-id" string) (param "worktree" (borrow $wt))
                (result (result (option string) (error string)))
                (canon lift (core func $i "add_opts") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "labels-for-completions") (param "language-server-id" string) (param "completions" (list $completion))
                (result (result (list (option $code-label)) (error string)))
                (canon lift (core func $i "labels") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "labels-for-symbols") (param "language-server-id" string) (param "symbols" (list $symbol))
                (result (result (list (option $code-label)) (error string)))
                (canon lift (core func $i "labels") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "complete-slash-command-argument") (param "command" $slash-cmd) (param "args" (list string))
                (result (result (list $slash-comp) (error string)))
                (canon lift (core func $i "comp_slash") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "run-slash-command") (param "command" $slash-cmd) (param "args" (list string)) (param "worktree" (option (borrow $wt)))
                (result (result $slash-out (error string)))
                (canon lift (core func $i "run_slash") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "context-server-configuration") (param "context-server-id" string) (param "project" (borrow $proj))
                (result (result (option $ctx-cfg) (error string)))
                (canon lift (core func $i "ctx_cfg") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "suggest-docs-packages") (param "provider-name" string)
                (result (result (list string) (error string)))
                (canon lift (core func $i "suggest_docs") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "dap-config-to-scenario") (param "config" $dbg-cfg)
                (result (result $dbg-scenario (error string)))
                (canon lift (core func $i "cfg_to_scen") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "dap-locator-create-scenario") (param "locator-name" string) (param "build-config-template" $task-tpl) (param "resolved-label" string) (param "debug-adapter-name" string)
                (result (option $dbg-scenario))
                (canon lift (core func $i "loc_create") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "run-dap-locator") (param "locator-name" string) (param "config" $task-tpl)
                (result (result $dbg-req (error string)))
                (canon lift (core func $i "run_loc") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap();

    let inst = rt
        .compile(
            profile.path(),
            "v080-all",
            &wasm_080,
            ZedHostCallbacks::default(),
        )
        .unwrap();
    assert_eq!(inst.api_version(), ZedApiVersion::V0_8_0);
    assert_eq!(
        inst.language_server_initialization_options_schema("ls", &wt, ZedCallKind::Interactive)
            .unwrap()
            .as_deref(),
        Some(r#"{"type":"object"}"#)
    );
    assert_eq!(
        inst.language_server_additional_initialization_options(
            "ls",
            "other-ls",
            &wt,
            ZedCallKind::Interactive,
        )
        .unwrap()
        .as_deref(),
        Some(r#"{"type":"object"}"#)
    );

    let labels = inst
        .labels_for_completions(
            "ls",
            &[ZedCompletion {
                label: "demo".into(),
                label_details: None,
                detail: Some("fn".into()),
                kind: Some(ZedCompletionKind::Function),
                insert_text_format: Some(ZedInsertTextFormat::PlainText),
            }],
            ZedCallKind::Interactive,
        )
        .unwrap();
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].as_ref().unwrap().code, "fn demo()");

    let syms = inst
        .labels_for_symbols(
            "ls",
            &[ZedSymbol {
                kind: ZedSymbolKind::Function,
                name: "demo".into(),
                container_name: Some("mod".into()),
            }],
            ZedCallKind::Interactive,
        )
        .unwrap();
    assert_eq!(syms[0].as_ref().unwrap().code, "fn demo()");

    let sc = ZedSlashCommand {
        name: "ask".into(),
        description: "Ask".into(),
        tooltip_text: "Ask".into(),
        requires_argument: true,
    };
    let arg_comps = inst
        .complete_slash_command_argument(&sc, &["a".into()], ZedCallKind::Interactive)
        .unwrap();
    assert_eq!(arg_comps[0].label, "arg1");
    let slash_out = inst
        .run_slash_command(&sc, &[], Some(&wt), ZedCallKind::Background)
        .unwrap();
    assert_eq!(slash_out.text, "slash-ok");

    let ctx_cfg: ZedContextServerConfig = inst
        .context_server_configuration(
            "mcp",
            &ZedProjectSnapshot {
                worktree_ids: vec![1],
            },
            ZedCallKind::Interactive,
        )
        .unwrap()
        .unwrap();
    assert_eq!(ctx_cfg.installation_instructions, "Install readme");
    assert_eq!(
        inst.suggest_docs_packages("docs", ZedCallKind::Interactive)
            .unwrap(),
        vec!["arg1".to_owned()]
    );

    let scenario = inst
        .dap_config_to_scenario(
            &ZedDebugConfig {
                label: "dbg".into(),
                adapter: "lldb".into(),
                request: ZedDebugRequest::Attach {
                    process_id: Some(99),
                },
                stop_on_entry: Some(false),
            },
            ZedCallKind::Interactive,
        )
        .unwrap();
    assert_eq!(scenario.label, "scen-label");

    let tpl = ZedTaskTemplate {
        label: "build".into(),
        command: "cargo".into(),
        args: vec!["build".into()],
        env: Vec::new(),
        cwd: None,
    };
    assert!(
        inst.dap_locator_create_scenario("cargo", &tpl, "build", "lldb", ZedCallKind::Interactive)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        inst.run_dap_locator("cargo", &tpl, ZedCallKind::Interactive)
            .unwrap(),
        ZedDebugRequest::Attach {
            process_id: Some(42)
        }
    );
}

#[test]
fn budget_limits_trap_recovery_uninstall_cleanup_and_native_isolation() {
    let profile = tempfile::tempdir().unwrap();
    let host = Arc::new(PluginHost::open(profile.path().to_owned()).unwrap());
    let esc = api_version_custom(0, 8, 0);

    // Language-server-id "loop" executes infinite loop; "healthy" increments state and returns "ok-1".
    let zed_wasm = wat::parse_str(format!(
        r#"(component
            (type $env-vars (list (tuple string string)))
            (type $cmd-t (record (field "command" string) (field "args" (list string)) (field "env" $env-vars)))
            (export $cmd "command" (type $cmd-t))
            (import "worktree" (type $wt (sub resource)))

            {SHIM_MEM_WAT}
            (core func $drop-wt (canon resource.drop $wt))
            (core module $m
                (@custom "zed:api-version" "{esc}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "h" "drop_wt" (func $drop_wt (param i32)))
                (export "realloc" (func $realloc))
                (data (i32.const 100) "ok-0")
                (func (export "init")
                    (i32.store (i32.const 0) (i32.const 1)))
                (func (export "ls_cmd") (param $p i32) (param $len i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    ;; 'g' -> dirty memory byte 0 to 7, then exceed 256 MiB via single memory.grow
                    (if (i32.eq (i32.load8_u (local.get $p)) (i32.const 103))
                        (then
                            (i32.store (i32.const 0) (i32.const 7))
                            (drop (memory.grow (i32.const 4100)))))
                    ;; 'l' -> infinite loop until fuel or epoch deadline traps
                    (if (i32.eq (i32.load8_u (local.get $p)) (i32.const 108))
                        (then (loop $spin (br $spin))))
                    (i32.store8 (i32.const 103) (i32.add (i32.const 48) (i32.load (i32.const 0))))
                    (i32.store (i32.const 400) (i32.const 0))
                    (i32.store (i32.const 404) (i32.const 100))
                    (i32.store (i32.const 408) (i32.const 4))
                    (i32.store (i32.const 412) (i32.const 0))
                    (i32.store (i32.const 416) (i32.const 0))
                    (i32.store (i32.const 420) (i32.const 0))
                    (i32.store (i32.const 424) (i32.const 0))
                    (i32.const 400))
            )
            (core instance $i (instantiate $m (with "mem" (instance $mem)) (with "h" (instance (export "drop_wt" (func $drop-wt))))))
            (func (export "init-extension") (canon lift (core func $i "init")))
            (func (export "language-server-command") (param "language-server-id" string) (param "worktree" (borrow $wt))
                (result (result $cmd (error string)))
                (canon lift (core func $i "ls_cmd") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap();

    let id = install_zed(&host, "zed-budget", &zed_wasm);
    let ws = tempfile::tempdir().unwrap();
    let wt = ZedWorktreeSnapshot::new(1, ws.path());

    // Tight interactive fuel budget terminates runaway loop swiftly and discards poisoned singleton.
    let ext = host.zed_extension(&id).unwrap();
    let err = ext
        .language_server_command(
            "loop",
            &wt,
            ZedCallBudget::custom(ZedCallKind::Interactive, Duration::from_millis(80), 50_000),
        )
        .err()
        .unwrap();
    assert!(
        err.contains("execution failed") || err.contains("fuel") || err.contains("timed out"),
        "unexpected budget trap error: {err}"
    );
    // Healthy call re-initializes fresh singleton cleanly.
    assert_eq!(
        host.zed_language_server_command(&id, "healthy", &wt)
            .unwrap()
            .command,
        "ok-1"
    );

    // Excessive memory.grow triggers StoreLimits trap and tears down poisoned singleton.
    let mem_err = host
        .zed_language_server_command(&id, "grow-bomb", &wt)
        .expect_err("excessive memory.grow must fail StoreLimits");
    assert!(
        mem_err.contains("execution failed"),
        "unexpected memory limit error: {mem_err}"
    );
    assert_eq!(
        host.zed_language_server_command(&id, "healthy", &wt)
            .unwrap()
            .command,
        "ok-1"
    );

    // Mid-flight background loop cancelled cleanly when host disables plugin.
    let host_bg = host.clone();
    let id_bg = id.clone();
    let wt_bg = wt.clone();
    let started = Arc::new(AtomicBool::new(false));
    let started_bg = started.clone();
    let handle = std::thread::spawn(move || {
        started_bg.store(true, Ordering::Release);
        host_bg.zed_language_server_command(&id_bg, "loop", &wt_bg)
    });
    while !started.load(Ordering::Acquire) {
        std::thread::yield_now();
    }
    std::thread::sleep(Duration::from_millis(30));
    host.set_enabled(&id, false).unwrap();
    let bg_res = handle.join().unwrap();
    assert!(bg_res.is_err());

    // Calling disabled extension is refused.
    assert!(
        host.zed_language_server_command(&id, "healthy", &wt)
            .is_err()
    );

    // Re-enable, use sandbox, then uninstall and verify zed-work/<id>/ is removed.
    host.set_enabled(&id, true).unwrap();
    assert_eq!(
        host.zed_language_server_command(&id, "healthy", &wt)
            .unwrap()
            .command,
        "ok-1"
    );
    let sandbox_dir = workdir_path(profile.path(), &id).unwrap();
    assert!(sandbox_dir.exists());
    host.uninstall(&id).unwrap();
    assert!(!sandbox_dir.exists());
}

#[test]
fn plugin_lsp_provider_resolves_merges_and_bridges_live_status() {
    use open_deveco_core::{
        PluginLspCompletion, PluginLspCompletionKind, PluginLspInstallationStatus,
        PluginLspProvider, PluginLspSymbol, PluginLspSymbolKind, plugin::host::PluginUiEvent,
    };

    let profile = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let host = Arc::new(PluginHost::open(profile.path().to_path_buf()).unwrap());

    let esc = api_version_custom(0, 8, 0);
    let primary_wasm = wat::parse_str(format!(
        r#"(component
            (type $dl-t (enum "bzip2" "bzip2-tar" "gzip" "gzip-tar" "zip" "uncompressed"))
            (import "downloaded-file-type" (type $dl-type (eq $dl-t)))
            (type $ls-t (variant (case "none") (case "downloading") (case "checking-for-update") (case "failed" string)))
            (import "language-server-installation-status" (type $ls-status (eq $ls-t)))
            (import "worktree" (type $wt (sub resource)))
            (import "download-file" (func $dl-file (param "url" string) (param "file-path" string) (param "file-type" $dl-type) (result (result (error string)))))
            (import "make-file-executable" (func $chmod (param "filepath" string) (result (result (error string)))))
            (import "set-language-server-installation-status" (func $set-status (param "language-server-name" string) (param "status" $ls-status)))

            (type $env-vars (list (tuple string string)))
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
            (core func $c-chmod (canon lower (func $chmod) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (core func $c-status (canon lower (func $set-status) (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))

            (core module $m
                (@custom "zed:api-version" "{esc}")
                (import "mem" "memory" (memory 2))
                (import "mem" "realloc" (func $realloc (param i32 i32 i32 i32) (result i32)))
                (import "h" "drop_wt" (func $drop_wt (param i32)))
                (import "h" "dl" (func $dl (param i32 i32 i32 i32 i32 i32)))
                (import "h" "chmod" (func $chmod (param i32 i32 i32)))
                (import "h" "status" (func $status (param i32 i32 i32 i32 i32)))
                (export "realloc" (func $realloc))

                (data (i32.const 100) "custom-lsp") ;; len 10
                (data (i32.const 120) "https://example.invalid/custom-lsp.bin") ;; len 38
                (data (i32.const 170) "bin/server") ;; len 10
                (data (i32.const 190) "--stdio") ;; len 7
                (data (i32.const 200) "LSP_ENV_KEY") ;; len 11
                (data (i32.const 220) "lsp-env-val") ;; len 11
                (data (i32.const 240) "{{\"base\":true,\"nested\":{{\"a\":1,\"keep\":1}}}}") ;; len 39
                (data (i32.const 300) "{{\"settings\":{{\"base\":true,\"override\":1}}}}") ;; len 39
                (data (i32.const 360) "{{\"type\":\"object\"}}") ;; len 17
                (data (i32.const 400) "fn greet(x: u32)") ;; len 16
                (data (i32.const 420) "fn ") ;; len 3
                (data (i32.const 430) "keyword") ;; len 7
                (data (i32.const 440) "greet") ;; len 5
                (data (i32.const 450) "title") ;; len 5

                (func (export "init"))
                (func (export "ls_cmd") (param i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (call $status (i32.const 100) (i32.const 10) (i32.const 2) (i32.const 0) (i32.const 0))
                    (call $status (i32.const 100) (i32.const 10) (i32.const 1) (i32.const 0) (i32.const 0))
                    (call $dl (i32.const 120) (i32.const 38) (i32.const 170) (i32.const 10) (i32.const 5) (i32.const 600))
                    (if (i32.ne (i32.load (i32.const 600)) (i32.const 0))
                        (then
                            (i32.store (i32.const 700) (i32.const 1))
                            (i32.store (i32.const 704) (i32.load (i32.const 604)))
                            (i32.store (i32.const 708) (i32.load (i32.const 608)))
                            (return (i32.const 700))))
                    (call $chmod (i32.const 170) (i32.const 10) (i32.const 600))
                    (call $status (i32.const 100) (i32.const 10) (i32.const 0) (i32.const 0) (i32.const 0))
                    ;; args[0] at 620, env[0] at 640
                    (i32.store (i32.const 620) (i32.const 190))
                    (i32.store (i32.const 624) (i32.const 7))
                    (i32.store (i32.const 640) (i32.const 200))
                    (i32.store (i32.const 644) (i32.const 11))
                    (i32.store (i32.const 648) (i32.const 220))
                    (i32.store (i32.const 652) (i32.const 11))
                    (i32.store (i32.const 700) (i32.const 0))
                    (i32.store (i32.const 704) (i32.const 170))
                    (i32.store (i32.const 708) (i32.const 10))
                    (i32.store (i32.const 712) (i32.const 620))
                    (i32.store (i32.const 716) (i32.const 1))
                    (i32.store (i32.const 720) (i32.const 640))
                    (i32.store (i32.const 724) (i32.const 1))
                    (i32.const 700))

                (func (export "init_opts") (param i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 752) (i32.const 0))
                    (i32.store (i32.const 756) (i32.const 1))
                    (i32.store (i32.const 760) (i32.const 240))
                    (i32.store (i32.const 764) (i32.const 39))
                    (i32.const 752))

                (func (export "ws_cfg") (param i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 780) (i32.const 0))
                    (i32.store (i32.const 784) (i32.const 1))
                    (i32.store (i32.const 788) (i32.const 300))
                    (i32.store (i32.const 792) (i32.const 39))
                    (i32.const 780))

                (func (export "schema") (param i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 816) (i32.const 1))
                    (i32.store (i32.const 820) (i32.const 360))
                    (i32.store (i32.const 824) (i32.const 17))
                    (i32.const 816))

                (func (export "labels") (param i32 i32 i32 i32) (result i32)
                    ;; Span 0 at 900 (24B): literal("fn ", Some("keyword"))
                    (i32.store (i32.const 900) (i32.const 1))
                    (i32.store (i32.const 904) (i32.const 420))
                    (i32.store (i32.const 908) (i32.const 3))
                    (i32.store (i32.const 912) (i32.const 1))
                    (i32.store (i32.const 916) (i32.const 430))
                    (i32.store (i32.const 920) (i32.const 7))
                    ;; Span 1 at 924 (24B): literal("greet", Some("title"))
                    (i32.store (i32.const 924) (i32.const 1))
                    (i32.store (i32.const 928) (i32.const 440))
                    (i32.store (i32.const 932) (i32.const 5))
                    (i32.store (i32.const 936) (i32.const 1))
                    (i32.store (i32.const 940) (i32.const 450))
                    (i32.store (i32.const 944) (i32.const 5))
                    ;; Span 2 at 948 (24B): code-range(8..16) -> "(x: u32)"
                    (i32.store (i32.const 948) (i32.const 0))
                    (i32.store (i32.const 952) (i32.const 8))
                    (i32.store (i32.const 956) (i32.const 16))
                    ;; option<CodeLabel> at 980
                    (i32.store (i32.const 980) (i32.const 1))
                    (i32.store (i32.const 984) (i32.const 400))
                    (i32.store (i32.const 988) (i32.const 16))
                    (i32.store (i32.const 992) (i32.const 900))
                    (i32.store (i32.const 996) (i32.const 3))
                    (i32.store (i32.const 1000) (i32.const 3))
                    (i32.store (i32.const 1004) (i32.const 8))
                    ;; Result at 1020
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
                    (export "chmod" (func $c-chmod))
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
            (func (export "language-server-initialization-options-schema") (param "language-server-id" string) (param "worktree" (borrow $wt))
                (result (option string))
                (canon lift (core func $i "schema") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "language-server-workspace-configuration-schema") (param "language-server-id" string) (param "worktree" (borrow $wt))
                (result (option string))
                (canon lift (core func $i "schema") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "labels-for-completions") (param "language-server-id" string) (param "completions" (list $completion))
                (result (result (list (option $code-label)) (error string)))
                (canon lift (core func $i "labels") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc"))))
            (func (export "labels-for-symbols") (param "language-server-id" string) (param "symbols" (list $symbol))
                (result (result (list (option $code-label)) (error string)))
                (canon lift (core func $i "labels") (memory (core memory $mem "memory")) (realloc (core func $mem "realloc")))))"#
    ))
    .unwrap();

    let extra_wasm = wat::parse_str(format!(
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
                (data (i32.const 100) "{{\"nested\":{{\"a\":2,\"extra\":true}}}}") ;; len 31
                (data (i32.const 160) "{{\"settings\":{{\"override\":2,\"extra\":true}}}}") ;; len 40
                (func (export "init"))
                (func (export "add_init") (param i32 i32 i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 300) (i32.const 0))
                    (i32.store (i32.const 304) (i32.const 1))
                    (i32.store (i32.const 308) (i32.const 100))
                    (i32.store (i32.const 312) (i32.const 31))
                    (i32.const 300))
                (func (export "add_ws") (param i32 i32 i32 i32) (param $wt i32) (result i32)
                    (call $drop_wt (local.get $wt))
                    (i32.store (i32.const 340) (i32.const 0))
                    (i32.store (i32.const 344) (i32.const 1))
                    (i32.store (i32.const 348) (i32.const 160))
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
    .unwrap();

    let pkg_primary = tempfile::tempdir().unwrap();
    fs::create_dir_all(pkg_primary.path()).unwrap();
    fs::write(
        pkg_primary.path().join("extension.toml"),
        "id = \"zed.lsp-primary\"\nname = \"Primary LSP\"\nversion = \"0.1.0\"\nschema_version = 1\n\
         [language_servers.custom-lsp]\nname = \"Custom LSP\"\nlanguages = [\"Alpha\", \"Beta\"]\n\
         language_ids = { \"Alpha\" = \"alpha-wire\", \"Beta\" = \"beta-wire\" }\n\
         code_action_kinds = [\"quickfix\"]\n",
    )
    .unwrap();
    fs::write(pkg_primary.path().join("extension.wasm"), &primary_wasm).unwrap();
    let id = host.install(pkg_primary.path()).unwrap();

    let pkg_extra = tempfile::tempdir().unwrap();
    write_zed_package(pkg_extra.path(), "zed.lsp-extra", &extra_wasm);
    host.install(pkg_extra.path()).unwrap();

    let provider: &dyn PluginLspProvider = host.as_ref();
    let specs = provider.language_servers(&host.catalog());
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].server_name, "custom-lsp");
    assert_eq!(specs[0].languages, vec!["Alpha", "Beta"]);
    assert_eq!(specs[0].language_ids["Alpha"], "alpha-wire");
    assert_eq!(
        specs[0].code_action_kinds,
        Some(vec!["quickfix".to_owned()])
    );

    // Fail-closed before host approval policy is granted.
    let denied = provider.resolve_command(&id, "custom-lsp", workspace.path());
    assert!(denied.is_err());

    let http = Arc::new(MockHttpServer::default());
    http.register(
        "https://example.invalid/custom-lsp.bin",
        b"#!/bin/sh\necho ok\n".to_vec(),
        None,
    );
    let observed_statuses = Arc::new(Mutex::new(Vec::new()));
    let status_sink = Arc::clone(&observed_statuses);
    provider.subscribe_status(Arc::new(move |pid, srv, st| {
        status_sink
            .lock()
            .unwrap()
            .push((pid.to_owned(), srv.to_owned(), st.clone()));
    }));

    let callbacks = ZedHostCallbacks {
        http,
        approval: Some(Arc::new(|_| true)),
        ..Default::default()
    };
    host.set_zed_host_callbacks(callbacks);
    let _ = host.drain_ui_events();

    let cmd = provider
        .resolve_command(&id, "custom-lsp", workspace.path())
        .unwrap();
    assert!(Path::new(&cmd.command).is_file());
    assert_eq!(cmd.args, vec!["--stdio"]);
    assert_eq!(
        cmd.env.get("LSP_ENV_KEY").map(String::as_str),
        Some("lsp-env-val")
    );

    assert_eq!(
        *observed_statuses.lock().unwrap(),
        vec![
            (
                id.clone(),
                "custom-lsp".into(),
                PluginLspInstallationStatus::CheckingForUpdate
            ),
            (
                id.clone(),
                "custom-lsp".into(),
                PluginLspInstallationStatus::Downloading
            ),
            (
                id.clone(),
                "custom-lsp".into(),
                PluginLspInstallationStatus::None
            ),
        ]
    );
    let ui_events = host.drain_ui_events();
    assert!(ui_events.iter().any(|ev| {
        matches!(
            ev,
            PluginUiEvent::Task(t)
                if t.plugin_id == id && t.active && t.message.contains("Checking custom-lsp")
        )
    }));
    assert!(ui_events.iter().any(|ev| {
        matches!(
            ev,
            PluginUiEvent::Task(t)
                if t.plugin_id == id && t.active && t.message.contains("Downloading custom-lsp")
        )
    }));
    assert!(
        ui_events
            .iter()
            .any(|ev| { matches!(ev, PluginUiEvent::Task(t) if t.plugin_id == id && !t.active) })
    );

    let init_opts = provider
        .initialization_options(&id, "custom-lsp", workspace.path())
        .unwrap()
        .unwrap();
    assert_eq!(
        init_opts,
        serde_json::json!({
            "base": true,
            "nested": { "a": 2, "keep": 1, "extra": true }
        })
    );
    let ws_cfg = provider
        .workspace_configuration(&id, "custom-lsp", workspace.path())
        .unwrap()
        .unwrap();
    assert_eq!(
        ws_cfg,
        serde_json::json!({
            "settings": { "base": true, "override": 2, "extra": true }
        })
    );
    assert_eq!(
        provider
            .initialization_options_schema(&id, "custom-lsp", workspace.path())
            .unwrap(),
        Some(serde_json::json!({ "type": "object" }))
    );
    assert_eq!(
        provider
            .workspace_configuration_schema(&id, "custom-lsp", workspace.path())
            .unwrap(),
        Some(serde_json::json!({ "type": "object" }))
    );

    let comp_labels = provider
        .labels_for_completions(
            &id,
            "custom-lsp",
            &[PluginLspCompletion {
                label: "greet".into(),
                label_details: None,
                detail: Some("(x: u32)".into()),
                kind: Some(PluginLspCompletionKind::Function),
                insert_text_format: None,
            }],
        )
        .unwrap();
    let label = comp_labels[0].as_ref().unwrap();
    assert_eq!(label.text(), "fn greet(x: u32)");
    assert_eq!(label.filter_text().as_deref(), Some("greet"));
    assert_eq!(
        label.rendered_spans(),
        vec![
            ("fn ".to_owned(), Some("keyword".to_owned())),
            ("greet".to_owned(), Some("title".to_owned())),
            ("(x: u32)".to_owned(), None),
        ]
    );

    let sym_labels = provider
        .labels_for_symbols(
            &id,
            "custom-lsp",
            &[PluginLspSymbol {
                kind: PluginLspSymbolKind::Function,
                name: "greet".into(),
                container_name: None,
            }],
        )
        .unwrap();
    assert_eq!(sym_labels[0].as_ref().unwrap().text(), "fn greet(x: u32)");
}
