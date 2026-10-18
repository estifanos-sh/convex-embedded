include!("../remote/src/stack.rs");

fn main() {
    // The browser artifact exports its own calls; only the N-API addon links N-API.
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        reactor();
    } else {
        napi_build::setup();
    }
}

/// Links the browser module as a WASI reactor, which rustc makes of a WASI cdylib: `_initialize`
/// runs its constructors once, before any call, and the storage crate's OPFS functions stay the
/// worker's imports, as its memory does, which the worker sizes from the module's own import.
fn reactor() {
    println!("cargo:rustc-cdylib-link-arg=--import-undefined");
    println!("cargo:rustc-cdylib-link-arg=--import-memory");
    println!("cargo:rustc-cdylib-link-arg=-zstack-size={STACK_BYTES}");
}
