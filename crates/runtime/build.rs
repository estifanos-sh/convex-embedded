//! docs/spec/runtime/engine.yaml, Patched; docs/engineering/size.yaml, Interpreter

include!("../sources.rs");

fn main() -> Result<(), String> {
    let quickjs = source("quickjs-ng-0.17.0")?;
    let mut build = cc::Build::new();
    let amalgam = if std::env::var_os("CARGO_FEATURE_TALLY").is_some() {
        tallied(&quickjs)?
    } else {
        quickjs.join("quickjs-amalgam.c")
    };
    build
        .file(amalgam)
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

/// The bench's tally build (`src/tally.rs`): the amalgam with every bytecode dispatch reporting the
/// file of the function it runs, written beside the build's output, never shipped.
fn tallied(quickjs: &std::path::Path) -> Result<std::path::PathBuf, String> {
    const EMPTY: &str = "#else\n#define DUMP_BYTECODE_OR_DONT(pc)\n#endif";
    let source = std::fs::read_to_string(quickjs.join("quickjs-amalgam.c"))
        .map_err(|error| error.to_string())?;
    if source.matches(EMPTY).count() != 1 {
        return Err("the amalgam's dispatch hook moved".to_owned());
    }
    let hooked = source.replace(
        EMPTY,
        "#else\n#define DUMP_BYTECODE_OR_DONT(pc) convex_embedded_tally(caller_ctx, b->filename, b->func_name, b->line_num, b->col_num);\n#endif",
    );
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").map_err(|e| e.to_string())?)
        .join("quickjs-tally.c");
    std::fs::write(
        &out,
        format!("void convex_embedded_tally(void *ctx, unsigned int filename, unsigned int name, int line, int column);\n{hooked}"),
    )
    .map_err(|error| error.to_string())?;
    Ok(out)
}
