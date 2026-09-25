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

/// Links the browser module as a WASI reactor: `_initialize` runs its constructors once, before
/// any call, and the storage crate's OPFS functions stay the worker's imports.
fn reactor() {
    println!("cargo:rerun-if-env-changed=RUSTC");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let target = std::env::var("TARGET").unwrap_or_default();
    let sysroot = std::process::Command::new(rustc)
        .args(["--print", "sysroot"])
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|sysroot| sysroot.trim().to_owned())
        .unwrap_or_default();
    let crt = std::path::Path::new(&sysroot)
        .join("lib/rustlib")
        .join(&target)
        .join("lib/self-contained/crt1-reactor.o");
    println!("cargo:rustc-cdylib-link-arg={}", crt.display());
    println!("cargo:rustc-cdylib-link-arg=--export=_initialize");
    println!("cargo:rustc-cdylib-link-arg=--import-undefined");
    // The store's statement engine recurses deeply on the owner worker's stack.
    println!("cargo:rustc-cdylib-link-arg=-zstack-size=64000000");
}
