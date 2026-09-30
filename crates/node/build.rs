fn main() {
    // The browser artifact exports its own calls; only the N-API addon links N-API.
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        reactor();
        return;
    }
    napi_build::setup();
    // The tests link the rlib, whose napi registrations reference the N-API C ABI that only a
    // Node process provides. No test calls into it, so the test binaries leave it unresolved.
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos" | "ios") => println!("cargo:rustc-link-arg-tests=-Wl,-undefined,dynamic_lookup"),
        Ok("linux" | "android") => {
            println!("cargo:rustc-link-arg-tests=-Wl,--unresolved-symbols=ignore-all");
        }
        _ => {}
    }
}

/// Links the browser module as a WASI reactor, which rustc makes of a WASI cdylib: `_initialize`
/// runs its constructors once, before any call, and the storage crate's OPFS functions stay the
/// worker's imports.
fn reactor() {
    println!("cargo:rustc-cdylib-link-arg=--import-undefined");
    // The store's statement engine recurses deeply on the owner worker's stack.
    println!("cargo:rustc-cdylib-link-arg=-zstack-size=64000000");
}
