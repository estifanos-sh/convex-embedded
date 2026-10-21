//! What opening an application's pack costs as its modules grow: `bench modules <js> <icu>`
//! packs an application of `m` and `10m` function modules over the shim the device output `js`
//! holds (`target/runtime/gate/js`, which the compatibility gate writes), with the ICU data file
//! `icu`, opens each and runs one function, and holds the engine's heap and the modules evaluated
//! by then flat: a device evaluates the module of a function it calls, as Convex loads only the
//! called function's module (`docs/laws/engine.md`, "Modules"). Then it holds a module's import
//! to that law, one pack each (`IMPORTS`): a top level that awaits fails the pack, an action's top
//! level draws cryptographic randomness and is refused a timer, and a top level that leaves a
//! promise rejected or runs past its budget fails every call the same typed way. Each import that
//! fails at a device reads `Date.now()`, which is zero while the pack compiler evaluates it.
//! `bench modules heap <manifest>` prints the heap of an installed pack opened.
#![expect(
    clippy::use_debug,
    reason = "a harness reports the outcome a check did not expect"
)]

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

/// How a run ended, as the checks compare it.
#[derive(Debug, PartialEq)]
enum Ended {
    Returned(Value),
    Threw(String),
    Exceeded,
    None,
}

/// A port that answers each read and write with an empty object, and keeps the run's outcome.
struct Answered {
    empty: Vec<u8>,
    ended: Ended,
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
        self.ended = match outcome {
            Outcome::Returned(bytes) => Value::decode(bytes).map_or_else(
                |_| Ended::Threw("an answer that is no value".to_owned()),
                Ended::Returned,
            ),
            Outcome::Threw(thrown) => Ended::Threw(thrown.message.to_owned()),
            Outcome::Exceeded(_) => Ended::Exceeded,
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

/// The entry module the bundler writes (`src/bundler/device.ts`, `Device.entry`) for `modules`,
/// each a Convex module id and its source.
fn entry(modules: &[(String, String)]) -> String {
    let mut out = String::from("import { device } from \"./shim/root.js\";\ndevice.start({\n");
    for (id, _) in modules {
        writeln!(out, "  \"{id}\": \"app/{id}.js\",").ok();
    }
    out.push_str("});\n");
    out
}

/// Each import check: its name, its one module's source, the kind its `get` is called as, and
/// how each of two calls must end.
const IMPORTS: &[(&str, &str, Kind, &str)] = &[
    (
        "crypto at an action's import",
        "const made = Date.now() > 0 ? crypto.subtle.generateKey({ name: \"HMAC\", hash: \"SHA-256\" }, \
         true, [\"sign\"]).then(() => \"made\", (error) => error.message) : Promise.resolve(\"\");\n\
         export const get = { kind: \"action\", visibility: \"public\", placement: \"local\", \
         handler: async () => await made };\n",
        Kind::Action,
        "made",
    ),
    (
        "a timer at an action's import",
        "if (Date.now() > 0) setTimeout(() => {}, 0);\n\
         export const get = { kind: \"action\", visibility: \"public\", placement: \"local\", \
         handler: async () => \"ran\" };\n",
        Kind::Action,
        "setTimeout unsupported at import time",
    ),
    (
        "a rejection at import",
        "if (Date.now() > 0) Promise.reject(new Error(\"rejected at import\"));\n\
         export const get = { kind: \"query\", visibility: \"public\", placement: \"local\", \
         handler: async () => \"ran\" };\n",
        Kind::Query,
        "rejected at import",
    ),
    (
        "an import past its budget",
        "if (Date.now() > 0) for (;;) {}\n\
         export const get = { kind: \"query\", visibility: \"public\", placement: \"local\", \
         handler: async () => \"ran\" };\n",
        Kind::Query,
        "exceeded",
    ),
];

/// A module whose top level awaits, which the pack compiler refuses with Convex's text.
const AWAITS: &str = "await Promise.resolve();\n\
     export const get = { kind: \"query\", visibility: \"public\", placement: \"local\", \
     handler: async () => \"ran\" };\n";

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

/// The installed pack of `modules`, each a Convex module id and its source, in `out`: the path of
/// its manifest.
fn packed(
    js: &Path,
    icu: &Path,
    out: &Path,
    modules: &[(String, String)],
) -> Result<String, String> {
    let mut sources = shim(js)?;
    for (id, source) in modules {
        sources.push((format!("app/{id}.js"), source.clone()));
    }
    sources.push(("entry.js".to_owned(), entry(modules)));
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

/// How a call of `function`, of `kind`, ends in `engine`, run `id`.
fn call(engine: &mut Engine, id: u64, function: &str, kind: Kind) -> Result<Ended, String> {
    let args = Value::Object(Object::new()).encode();
    let mut port = Answered {
        empty: Value::Object(Object::new()).encode(),
        ended: Ended::None,
    };
    engine
        .run(
            &mut port,
            Run {
                id: RunId(id),
                function,
                kind,
                args: &args,
                seed: SEED,
                now: NOW,
                bounded: kind != Kind::Action,
            },
        )
        .map_err(|error| error.to_string())?;
    Ok(port.ended)
}

/// The heap after opening the pack at `root` and running `m0:get` once, and the modules evaluated
/// by then.
fn measured(root: &str) -> Result<(u64, u64), String> {
    let mut engine = open(root)?;
    let evaluated = match call(&mut engine, 1, "m0:get", Kind::Query)? {
        Ended::Returned(Value::Float64(count)) if count >= 0.0 && count.fract() == 0.0 => {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a whole, non-negative count of modules"
            )]
            let count = count as u64;
            count
        }
        ended => return Err(format!("m0:get answered no count: {ended:?}")),
    };
    engine.collect();
    Ok((engine.memory().bytes, evaluated))
}

/// Whether an import ends as its law says, printing each check's line.
fn imports(js: &Path, icu: &Path, dir: &Path) -> Result<bool, String> {
    let one = |source: &str| vec![("m".to_owned(), source.to_owned())];
    let refused = packed(js, icu, &dir.join("awaits"), &one(AWAITS))
        .err()
        .unwrap_or_default();
    let mut pass = refused.starts_with("EMBEDDED_DEFINITION")
        && refused.contains("Top-level awaits in source files are unsupported");
    println!("check {{\"check\":\"a top-level await fails the pack\",\"pass\":{pass}}}");
    for (at, (check, source, kind, expected)) in IMPORTS.iter().enumerate() {
        let root = packed(js, icu, &dir.join(at.to_string()), &one(source))?;
        let mut engine = open(&root)?;
        let expected = match *expected {
            "exceeded" => Ended::Exceeded,
            "made" => Ended::Returned(Value::String("made".into())),
            message => Ended::Threw(message.to_owned()),
        };
        let first = call(&mut engine, 1, "m:get", *kind)?;
        let held = first == expected
            && (*kind == Kind::Action || call(&mut engine, 2, "m:get", *kind)? == expected);
        println!("check {{\"check\":\"{check}\",\"pass\":{held}}}");
        if !held {
            eprintln!("modules: {check}: {first:?}, expected {expected:?}");
        }
        pass &= held;
    }
    Ok(pass)
}

fn gate(js: &Path, icu: &Path) -> Result<bool, String> {
    let dir = std::env::temp_dir().join(format!("bench-modules-{}", std::process::id()));
    let measure = |n: u64| {
        let modules: Vec<_> = (0..n).map(|at| (format!("m{at}"), module(at))).collect();
        measured(&packed(js, icu, &dir.join(n.to_string()), &modules)?)
    };
    let result = measure(MODULES)
        .and_then(|small| Ok((small, measure(10 * MODULES)?)))
        .and_then(|measured| Ok((measured, imports(js, icu, &dir)?)));
    std::fs::remove_dir_all(&dir).ok();
    let (((bytes, evaluated), (bytes_10, evaluated_10)), imported) = result?;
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
    Ok(pass && imported)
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
