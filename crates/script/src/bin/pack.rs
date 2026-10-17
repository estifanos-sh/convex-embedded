#![expect(
    clippy::print_stderr,
    reason = "a command-line tool reports its failures"
)]

//! The pack compiler: `pack <out> <entry> <dir>` compiles every `.js` module under `dir`, named by
//! its path relative to `dir`, into the pack at `out`, entered at `entry`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use script::Compiler;

fn sources(dir: &Path, at: &Path, out: &mut Vec<(String, String)>) -> std::io::Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(at)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sources(dir, &path, out)?;
        } else if path.extension().is_some_and(|extension| extension == "js") {
            let name = path
                .strip_prefix(dir)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((name, std::fs::read_to_string(&path)?));
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, entry, dir] = args.as_slice() else {
        eprintln!("usage: pack <out> <entry> <dir>");
        return ExitCode::from(64);
    };
    let mut held = Vec::new();
    if let Err(error) = sources(Path::new(dir), Path::new(dir), &mut held) {
        eprintln!("pack: {dir}: {error}");
        return ExitCode::FAILURE;
    }
    match Compiler::pack(entry, &held).map(|bytes| std::fs::write(out, bytes)) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(error)) => {
            eprintln!("pack: {out}: {error}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("pack: {error}");
            ExitCode::FAILURE
        }
    }
}
