fn main() {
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
