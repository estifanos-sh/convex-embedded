include!("../remote/src/stack.rs");

fn main() {
    // docs/spec/runtime/addon.yaml, Native, Module
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        reactor();
    } else {
        napi_build::setup();
    }
}

/// docs/spec/runtime/addon.yaml, Module
fn reactor() {
    println!("cargo:rustc-cdylib-link-arg=--import-undefined");
    println!("cargo:rustc-cdylib-link-arg=--import-memory");
    println!("cargo:rustc-cdylib-link-arg=-zstack-size={STACK_BYTES}");
}
