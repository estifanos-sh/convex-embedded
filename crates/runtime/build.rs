//! docs/spec/runtime/engine.yaml, Patched; docs/engineering/size.yaml, Interpreter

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
