//! Multi-version `wasmtime::component::bindgen!` contracts derived from the
//! Apache-2.0 Zed extension WIT specifications (`0.0.1` through `0.8.0`).
#![allow(clippy::too_many_arguments, dead_code)]

use std::{
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex},
};

/// Backing host data stored in `wasmtime::component::ResourceTable` for a
/// borrowed/owned Zed `worktree` resource across all WIT versions.
#[derive(Debug, Clone)]
pub struct ZedWorktreeResource {
    pub id: u64,
    pub root_path: PathBuf,
    pub shell_env: Vec<(String, String)>,
}

/// Backing host data stored in `wasmtime::component::ResourceTable` for a
/// borrowed Zed `project` resource.
#[derive(Debug, Clone)]
pub struct ZedProjectResource {
    pub worktree_ids: Vec<u64>,
}

/// Backing host data stored in `wasmtime::component::ResourceTable` for a
/// borrowed Zed `key-value-store` resource.
#[derive(Debug, Clone)]
pub struct ZedKeyValueResource {
    pub entries: Arc<Mutex<std::collections::BTreeMap<String, String>>>,
}

/// Backing host reader stored in `wasmtime::component::ResourceTable` for
/// `zed:extension/http-client.http-response-stream`.
pub struct ZedHttpStreamResource {
    pub reader: Box<dyn Read + Send>,
}

pub(crate) mod v0_8_0 {
    wasmtime::component::bindgen!({
        path: "src/zed_runtime/wit/since_v0.8.0",
        imports: {
            default: trappable,
        },
        exports: {},
        with: {
            "worktree": super::ZedWorktreeResource,
            "project": super::ZedProjectResource,
            "key-value-store": super::ZedKeyValueResource,
            "zed:extension/http-client.http-response-stream": super::ZedHttpStreamResource,
        },
    });
}

pub(crate) mod v0_6_0 {
    wasmtime::component::bindgen!({
        path: "src/zed_runtime/wit/since_v0.6.0",
        imports: {
            default: trappable,
        },
        exports: {},
        with: {
            "worktree": super::ZedWorktreeResource,
            "project": super::ZedProjectResource,
            "key-value-store": super::ZedKeyValueResource,
            "zed:extension/common": super::v0_8_0::zed::extension::common,
            "zed:extension/context-server": super::v0_8_0::zed::extension::context_server,
            "zed:extension/http-client": super::v0_8_0::zed::extension::http_client,
            "zed:extension/nodejs": super::v0_8_0::zed::extension::nodejs,
            "zed:extension/process": super::v0_8_0::zed::extension::process,
            "zed:extension/slash-command": super::v0_8_0::zed::extension::slash_command,
        },
    });
}

pub(crate) mod v0_5_0 {
    wasmtime::component::bindgen!({
        path: "src/zed_runtime/wit/since_v0.5.0",
        imports: {
            default: trappable,
        },
        exports: {},
        with: {
            "worktree": super::ZedWorktreeResource,
            "project": super::ZedProjectResource,
            "key-value-store": super::ZedKeyValueResource,
            "zed:extension/common": super::v0_8_0::zed::extension::common,
            "zed:extension/context-server": super::v0_8_0::zed::extension::context_server,
            "zed:extension/github": super::v0_6_0::zed::extension::github,
            "zed:extension/http-client": super::v0_8_0::zed::extension::http_client,
            "zed:extension/lsp": super::v0_6_0::zed::extension::lsp,
            "zed:extension/nodejs": super::v0_8_0::zed::extension::nodejs,
            "zed:extension/platform": super::v0_6_0::zed::extension::platform,
            "zed:extension/process": super::v0_8_0::zed::extension::process,
            "zed:extension/slash-command": super::v0_8_0::zed::extension::slash_command,
        },
    });
}

pub(crate) mod v0_4_0 {
    wasmtime::component::bindgen!({
        path: "src/zed_runtime/wit/since_v0.4.0",
        imports: {
            default: trappable,
        },
        exports: {},
        with: {
            "worktree": super::ZedWorktreeResource,
            "project": super::ZedProjectResource,
            "key-value-store": super::ZedKeyValueResource,
            "zed:extension/common": super::v0_8_0::zed::extension::common,
            "zed:extension/github": super::v0_6_0::zed::extension::github,
            "zed:extension/http-client": super::v0_8_0::zed::extension::http_client,
            "zed:extension/lsp": super::v0_6_0::zed::extension::lsp,
            "zed:extension/nodejs": super::v0_8_0::zed::extension::nodejs,
            "zed:extension/platform": super::v0_6_0::zed::extension::platform,
            "zed:extension/process": super::v0_8_0::zed::extension::process,
            "zed:extension/slash-command": super::v0_8_0::zed::extension::slash_command,
        },
    });
}

pub(crate) mod v0_3_0 {
    wasmtime::component::bindgen!({
        path: "src/zed_runtime/wit/since_v0.3.0",
        imports: {
            default: trappable,
        },
        exports: {},
        with: {
            "worktree": super::ZedWorktreeResource,
            "project": super::ZedProjectResource,
            "key-value-store": super::ZedKeyValueResource,
            "zed:extension/common": super::v0_8_0::zed::extension::common,
            "zed:extension/github": super::v0_6_0::zed::extension::github,
            "zed:extension/http-client": super::v0_8_0::zed::extension::http_client,
            "zed:extension/lsp": super::v0_6_0::zed::extension::lsp,
            "zed:extension/nodejs": super::v0_8_0::zed::extension::nodejs,
            "zed:extension/platform": super::v0_6_0::zed::extension::platform,
            "zed:extension/process": super::v0_8_0::zed::extension::process,
            "zed:extension/slash-command": super::v0_8_0::zed::extension::slash_command,
        },
    });
}

pub(crate) mod v0_2_0 {
    wasmtime::component::bindgen!({
        path: "src/zed_runtime/wit/since_v0.2.0",
        imports: {
            default: trappable,
        },
        exports: {},
        with: {
            "worktree": super::ZedWorktreeResource,
            "project": super::ZedProjectResource,
            "key-value-store": super::ZedKeyValueResource,
            "zed:extension/common": super::v0_8_0::zed::extension::common,
            "zed:extension/github": super::v0_6_0::zed::extension::github,
            "zed:extension/http-client": super::v0_8_0::zed::extension::http_client,
            "zed:extension/lsp": super::v0_6_0::zed::extension::lsp,
            "zed:extension/nodejs": super::v0_8_0::zed::extension::nodejs,
            "zed:extension/platform": super::v0_6_0::zed::extension::platform,
            "zed:extension/slash-command": super::v0_8_0::zed::extension::slash_command,
        },
    });
}

pub(crate) mod v0_1_0 {
    wasmtime::component::bindgen!({
        path: "src/zed_runtime/wit/since_v0.1.0",
        imports: {
            default: trappable,
        },
        exports: {},
        with: {
            "worktree": super::ZedWorktreeResource,
            "key-value-store": super::ZedKeyValueResource,
            "zed:extension/common": super::v0_8_0::zed::extension::common,
            "zed:extension/github": super::v0_6_0::zed::extension::github,
            "zed:extension/http-client": super::v0_8_0::zed::extension::http_client,
            "zed:extension/nodejs": super::v0_8_0::zed::extension::nodejs,
            "zed:extension/platform": super::v0_6_0::zed::extension::platform,
            "zed:extension/slash-command": super::v0_8_0::zed::extension::slash_command,
        },
    });
}

pub(crate) mod v0_0_6 {
    wasmtime::component::bindgen!({
        path: "src/zed_runtime/wit/since_v0.0.6",
        imports: {
            default: trappable,
        },
        exports: {},
        with: {
            "worktree": super::ZedWorktreeResource,
            "zed:extension/github": super::v0_6_0::zed::extension::github,
            "zed:extension/lsp": super::v0_1_0::zed::extension::lsp,
            "zed:extension/nodejs": super::v0_8_0::zed::extension::nodejs,
            "zed:extension/platform": super::v0_6_0::zed::extension::platform,
        },
    });
}

pub(crate) mod v0_0_4 {
    wasmtime::component::bindgen!({
        path: "src/zed_runtime/wit/since_v0.0.4",
        imports: {
            default: trappable,
        },
        exports: {},
        with: {
            "worktree": super::ZedWorktreeResource,
            "zed:extension/github": super::v0_6_0::zed::extension::github,
            "zed:extension/platform": super::v0_6_0::zed::extension::platform,
        },
    });
}

pub(crate) mod v0_0_1 {
    wasmtime::component::bindgen!({
        path: "src/zed_runtime/wit/since_v0.0.1",
        imports: {
            default: trappable,
        },
        exports: {},
        with: {
            "worktree": super::ZedWorktreeResource,
            "zed:extension/github": super::v0_6_0::zed::extension::github,
            "zed:extension/platform": super::v0_6_0::zed::extension::platform,
        },
    });
}
