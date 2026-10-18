use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    let root = directory("CARGO_MANIFEST_DIR")?;
    let output = directory("OUT_DIR")?;
    let bindings = cbindgen::generate(root).map_err(io::Error::other)?;
    let mut header = Vec::new();
    bindings.write(&mut header);
    fs::write(output.join("convex_embedded_mobile.h"), header)?;
    println!("cargo:rerun-if-changed=cbindgen.toml");
    println!("cargo:rerun-if-changed=src");
    Ok(())
}

fn directory(name: &str) -> io::Result<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .ok_or_else(|| missing(name))
}

#[cold]
#[inline(never)]
fn missing(name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("Cargo did not set {name}"),
    )
}
