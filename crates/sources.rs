/// The directory `scripts/build.ts sources` fetched `name` (`<source>-<version>`) into, whose
/// `.stamp` a changed patch rewrites. A build script never downloads.
fn source(name: &str) -> Result<std::path::PathBuf, String> {
    println!("cargo:rerun-if-env-changed=CONVEX_EMBEDDED_SOURCES");
    let root = std::env::var_os("CONVEX_EMBEDDED_SOURCES").map_or_else(
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sources"),
        std::path::PathBuf::from,
    );
    let dir = root.join(name);
    if dir.is_dir() {
        println!("cargo:rerun-if-changed={}", dir.join(".stamp").display());
        Ok(dir)
    } else {
        Err(format!(
            "{} is missing: run `node scripts/build.ts sources`",
            dir.display()
        ))
    }
}
