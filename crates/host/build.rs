#[cfg(not(feature = "abi-c"))]
fn main() {
    println!("cargo::rustc-check-cfg=cfg(regions)");
}

#[cfg(feature = "abi-c")]
fn main() -> std::io::Result<()> {
    println!("cargo::rustc-check-cfg=cfg(regions)");
    header::write()
}

/// The C ABI's header, which cbindgen writes to the build output; `tools/generate.ts` owns the
/// tracked copy.
#[cfg(feature = "abi-c")]
mod header {
    use std::{env, fs, io, path::PathBuf};

    pub(crate) fn write() -> io::Result<()> {
        let root = directory("CARGO_MANIFEST_DIR")?;
        let output = directory("OUT_DIR")?;
        let bindings = cbindgen::generate(root).map_err(io::Error::other)?;
        let mut header = Vec::new();
        bindings.write(&mut header);
        fs::write(output.join("convex_embedded_host.h"), header)?;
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
    #[optimize(size)]
    #[inline(never)]
    fn missing(name: &str) -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Cargo did not set {name}"),
        )
    }
}
