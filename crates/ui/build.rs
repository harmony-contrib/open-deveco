//! 从锁定的 Lucide 资源生成独立常量，避免在应用中保留整张图标表。

use std::env;
use std::fs;
use std::path::PathBuf;

use base64::prelude::{BASE64_STANDARD, Engine};
use lucide_static_svg::Icon;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // tree-sitter's C Wasm runtime declares wasmtime_c_api symbols as
    // dllimport while libwasmtime_c_api is statically linked on MSVC.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/ignore:4217");
    }
    let mut code = String::from("#[allow(dead_code, non_upper_case_globals)]\nimpl Lucide {\n");
    let mut tests = String::from("#[cfg(test)]\nconst CATALOG: &[(&str, Lucide)] = &[\n");
    for icon in Icon::all() {
        let name = icon.name();
        let mut ident = String::new();
        for word in name.split('-') {
            let (initial, rest) = word.split_at(1);
            ident.push_str(&initial.to_ascii_uppercase());
            ident.push_str(rest);
        }
        let svg = BASE64_STANDARD.encode(icon.svg_bytes());
        code.push_str(&format!(
            "/// Lucide `{name}`\npub(crate) const {ident}: Self = Self(\"data:image/svg+xml;base64,{svg}\");\n"
        ));
        tests.push_str(&format!("({name:?}, Lucide::{ident}),\n"));
    }
    code.push_str("}\n");
    code.push_str(&tests);
    code.push_str("];\n");
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    fs::write(output.join("lucide.rs"), code).expect("write generated Lucide icons");
}
