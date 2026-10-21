//! What opening an application's pack costs as its modules grow: `bench modules <js> <icu>`
//! packs an application of `m` and `10m` function modules over the shim the device output `js`
//! holds (`target/runtime/gate/js`, which the compatibility gate writes), with the ICU data file
//! `icu`, opens each and runs one function, and holds the engine's heap and the modules evaluated
//! by then flat: a device evaluates the module of a function it calls, as Convex loads only the
//! called function's module (`docs/laws/engine.md`, "Modules"). `bench modules heap <manifest>`
//! prints the heap of an installed pack opened.

use std::fmt::Write as _;
use std::path::Path;
use std::rc::Rc;

use pack::{Digest, Folder, Installed, Manifest, Section};
use runtime::ENGINE;
use runtime::{Answer, Compiler, Effect, Engine, Kind, Now, Outcome, Port, Rejected, Run, RunId};
use value::{Object, Value};

/// Function modules of the smaller application.
const MODULES: u64 = 40;
/// Rows each module builds as it evaluates: module state an application's top level keeps.
const ROWS: u64 = 200;
const NOW: Now = Now {
    wall_ms: 1_792_238_400_000.0,
    mono_ms: 0.0,
};
const SEED: [u8; 16] = *b"sixteen seed bit";

/// A port that answers each read and write with an empty object, and keeps the run's outcome.
struct Answered {
    empty: Vec<u8>,
    returned: Result<Value, String>,
}

impl Port for Answered {
    fn read(&mut self, _op: u32, _args: &[u8]) -> Answer<'_> {
        Ok(&self.empty)
    }

    fn write(&mut self, _op: u32, _args: &[u8]) -> Answer<'_> {
        Ok(&self.empty)
    }

    fn effect(&mut self, _op: u32, _args: &[u8], _effect: Effect) -> Result<(), Rejected<'_>> {
        Err(refusal())
    }

    fn finish(&mut self, _run: RunId, outcome: Outcome<'_>) {
        self.returned = match outcome {
            Outcome::Returned(bytes) => {
                Value::decode(bytes).map_err(|_| "an answer that is no value".to_owned())
            }
            Outcome::Threw(thrown) => Err(thrown.message.to_owned()),
            Outcome::Exceeded(message) => Err(message.to_owned()),
        };
    }
}

const fn refusal() -> Rejected<'static> {
    Rejected {
        code: None,
        refusal: None,
        message: "the gate's port answers nothing",
        data: None,
    }
}

/// The module `at`: a device-only query answering how many modules have evaluated, beside the
/// rows it builds as it loads.
fn module(at: u64) -> String {
    format!(
        "globalThis.evaluated = (globalThis.evaluated ?? 0) + 1;\n\
         const rows = [];\n\
         for (let at = 0; at < {ROWS}; at += 1) rows.push({{ at, name: `row ${{at}} of {at}` }});\n\
         export const get = {{ kind: \"query\", visibility: \"public\", placement: \"local\", \
         handler: async () => globalThis.evaluated + rows.length - rows.length }};\n"
    )
}

/// The entry module the bundler writes (`src/bundler/device.ts`, `Device.entry`) for `n` modules.
fn entry(n: u64) -> String {
    let mut out = String::from("import { device } from \"./shim/root.js\";\ndevice.start({\n");
    for at in 0..n {
        writeln!(out, "  \"m{at}\": \"app/m{at}.js\",").ok();
    }
    out.push_str("});\n");
    out
}

/// Every `.js` file under `dir/shim`, named by its path relative to `dir`.
fn shim(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let mut found = Vec::new();
    let read = std::fs::read_dir(dir.join("shim")).map_err(|error| error.to_string())?;
    for file in read {
        let path = file.map_err(|error| error.to_string())?.path();
        if path.extension().is_some_and(|extension| extension == "js") {
            let name = path
                .strip_prefix(dir)
                .map_err(|error| error.to_string())?
                .to_string_lossy()
                .into_owned();
            found.push((
                name,
                std::fs::read_to_string(&path).map_err(|error| error.to_string())?,
            ));
        }
    }
    Ok(found)
}

/// The installed pack of `n` modules in `out`: the path of its manifest.
fn packed(js: &Path, icu: &Path, out: &Path, n: u64) -> Result<String, String> {
    let mut sources = shim(js)?;
    for at in 0..n {
        sources.push((format!("app/m{at}.js"), module(at)));
    }
    sources.push(("entry.js".to_owned(), entry(n)));
    let compiled =
        Compiler::sections("entry.js", &sources, Vec::new(), icu).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(out).map_err(|error| error.to_string())?;
    let mut sections = Vec::new();
    for (name, bytes) in &compiled {
        let size = u64::try_from(bytes.len()).map_err(|error| error.to_string())?;
        let section = Section::new(name, Digest::of(bytes), size).ok_or("a section's name")?;
        std::fs::write(out.join(section.file()), bytes).map_err(|error| error.to_string())?;
        sections.push(section);
    }
    let data = std::fs::read(icu).map_err(|error| error.to_string())?;
    let size = u64::try_from(data.len()).map_err(|error| error.to_string())?;
    let section = Section::new("icu", Digest::of(&data), size).ok_or("the icu section")?;
    let linked = out.join(section.file());
    std::fs::remove_file(&linked).ok();
    std::os::unix::fs::symlink(
        std::fs::canonicalize(icu).map_err(|e| e.to_string())?,
        &linked,
    )
    .map_err(|error| error.to_string())?;
    sections.push(section);
    let none = Digest([0; 32]);
    let manifest = Manifest::new(ENGINE, none, none, sections).map_err(|e| e.to_string())?;
    let root = out.join("manifest");
    std::fs::write(&root, manifest.encode()).map_err(|error| error.to_string())?;
    root.to_str()
        .map(str::to_owned)
        .ok_or_else(|| "a path".to_owned())
}

fn open(root: &str) -> Result<Engine, String> {
    let (folder, file) = Folder::of(root);
    let pack = Installed::open(Rc::new(folder), &file, &ENGINE).map_err(|e| e.to_string())?;
    Engine::open(pack, NOW, SEED).map_err(|error| error.to_string())
}

/// The heap after opening the pack at `root` and running `m0:get` once, and the modules evaluated
/// by then.
fn measured(root: &str) -> Result<(u64, u64), String> {
    let mut engine = open(root)?;
    let args = Value::Object(Object::new()).encode();
    let mut port = Answered {
        empty: Value::Object(Object::new()).encode(),
        returned: Err("no outcome".to_owned()),
    };
    engine
        .run(
            &mut port,
            Run {
                id: RunId(1),
                function: "m0:get",
                kind: Kind::Query,
                args: &args,
                seed: SEED,
                now: NOW,
                bounded: true,
            },
        )
        .map_err(|error| error.to_string())?;
    let evaluated = match port.returned {
        Ok(Value::Float64(count)) if count >= 0.0 && count.fract() == 0.0 => {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a whole, non-negative count of modules"
            )]
            let count = count as u64;
            count
        }
        Ok(_) => return Err("m0:get answered no count".to_owned()),
        Err(message) => return Err(format!("m0:get failed: {message}")),
    };
    engine.collect();
    Ok((engine.memory().bytes, evaluated))
}

fn gate(js: &Path, icu: &Path) -> Result<bool, String> {
    let dir = std::env::temp_dir().join(format!("bench-modules-{}", std::process::id()));
    let measure = |n: u64| measured(&packed(js, icu, &dir.join(n.to_string()), n)?);
    let result = measure(MODULES).and_then(|small| Ok((small, measure(10 * MODULES)?)));
    std::fs::remove_dir_all(&dir).ok();
    let ((bytes, evaluated), (bytes_10, evaluated_10)) = result?;
    let mut pass = crate::scale::flat(
        "E2",
        "open heap",
        "engine heap bytes after open and one call",
        MODULES,
        bytes,
        bytes_10,
    );
    pass &= crate::scale::flat(
        "E2",
        "open evaluation",
        "modules evaluated after open and one call",
        MODULES,
        evaluated,
        evaluated_10,
    );
    Ok(pass)
}

pub(crate) fn run(args: &[String]) -> std::process::ExitCode {
    let outcome = match args {
        [heap, root] if heap == "heap" => open(root).map(|mut engine| {
            engine.collect();
            let memory = engine.memory();
            println!(
                "heap {{\"bytes\":{},\"blocks\":{}}}",
                memory.bytes, memory.blocks
            );
            true
        }),
        [js, icu] => gate(Path::new(js), Path::new(icu)),
        _ => Err("usage: bench modules <js> <icu> | modules heap <manifest>".to_owned()),
    };
    match outcome {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::FAILURE,
        Err(error) => {
            eprintln!("modules: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
