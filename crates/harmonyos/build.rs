fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("ohos") {
        napi_build_ohos::setup();
    }
    // tree-sitter's C Wasm runtime declares wasmtime_c_api symbols as
    // dllimport while libwasmtime_c_api is statically linked on MSVC.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/ignore:4217");
    }
}
