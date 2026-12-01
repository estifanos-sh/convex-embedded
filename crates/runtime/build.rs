//! Compiles the QuickJS-ng amalgamation (the v0.17.0 release with `quickjs/convex-embedded.patch`
//! applied, fetched by `tools/build.ts sources`: V8's error texts and callee names, UTC, code generation
//! refused, dynamic import refused, the interrupt counter, continuation data, the await path,
//! resolving functions' shape, the shape handles `walk.rs` builds and encodes objects through,
//! each size class keeping its last emptied arena, an embedder's lazy property, and a pack's
//! modules written against one atom table and read in place, each function's body at its first
//! call; then Bellard's `set_loc_check` and `slice`/`splice` ports, `set-loc-check.patch` and
//! `array-slice-splice.patch`; `specialise.patch`: the pack compiler's temporal-dead-zone
//! elision and superinstructions, Math's number functions called in place, and a cached global
//! read; `json.patch`: `JSON.stringify` writing straight into its
//! output, `JSON.parse` building an object from the shape its predecessor took, and Schubfach's
//! shortest digits for a number's string; `interpreter.patch`: the helpers the interpreter
//! loop calls for a cold opcode, a throw or a collector phase kept out of line; and
//! `lazy-atoms.patch`: a pack's atom interned the first time it is named) with `JSValue` the
//! 16-byte struct on every
//! target (`sys.rs` declares that one layout) at the profile's own optimization level, but never
//! for size: a profile built for size (the browser module's) compiles it at 2
//! (docs/engineering/size.yaml, Interpreter). Without the
//! `compile` feature it is built without its parser: a shipped engine only reads the bytecode the
//! pack compiler wrote.

include!("../sources.rs");

fn main() -> Result<(), String> {
    let quickjs = source("quickjs-ng-0.17.0")?;
    let mut build = cc::Build::new();
    build
        .file(quickjs.join("quickjs-amalgam.c"))
        .include(&quickjs)
        .define("_GNU_SOURCE", None)
        .define("NDEBUG", None)
        .define("JS_NAN_BOXING", "0")
        .warnings(false)
        .extra_warnings(false)
        .flag_if_supported("-Wno-implicit-const-int-float-conversion")
        .flag_if_supported("-fvisibility=hidden");
    if matches!(std::env::var("OPT_LEVEL").as_deref(), Ok("s" | "z")) {
        build.opt_level(2);
    }
    if std::env::var_os("CARGO_FEATURE_COMPILE").is_none() {
        build.define("QJS_DISABLE_PARSER", None);
    }
    build.compile("quickjs");
    Ok(())
}
