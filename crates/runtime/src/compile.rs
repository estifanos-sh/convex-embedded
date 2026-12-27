use std::cell::Cell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ::pack::{Digest, Installed, Manifest, Memory, Place, Section, Source};

use crate::modules::{self, ENGINE};
use crate::port::Now;
use crate::value::{Context, Imports, Module, PackWriter, compiling, version};
use crate::{Engine, ScriptError};
use value::Value;

/// docs/spec/runtime/engine.yaml, Compiled
pub struct Compiler;

struct Graph<'a> {
    units: Vec<Unit<'a>>,
    at: HashMap<&'a str, usize>,
}

/// docs/spec/runtime/engine.yaml, Compiled
struct Unit<'a> {
    name: &'a str,
    source: &'a str,
    module: Cell<Option<Module>>,
}

/// docs/spec/runtime/engine.yaml, Compiled
impl Imports for Graph<'_> {
    fn import(&self, ctx: &Context, name: &str) -> Option<Module> {
        let Some(&index) = self.at.get(name) else {
            ctx.throw_reference(&format!(
                "an import names {name}, which is no module of the pack"
            ));
            return None;
        };
        let unit = &self.units[index];
        if let Some(module) = unit.module.get() {
            return Some(module);
        }
        let module = ctx.compile(name, unit.source)?;
        unit.module.set(Some(module));
        Some(module)
    }
}

/// docs/spec/runtime/engine.yaml, Registered
struct Staged {
    manifest: Vec<u8>,
    sections: Vec<(String, Vec<u8>)>,
    icu: (String, PathBuf),
}

impl Place for Staged {
    fn read(&self, _file: &str) -> Result<Vec<u8>, ::pack::Error> {
        Ok(self.manifest.clone())
    }

    fn size(&self, file: &str) -> Result<u64, ::pack::Error> {
        self.open(file, 0)?.size()
    }

    fn open(&self, file: &str, _size: u64) -> Result<Box<dyn Source>, ::pack::Error> {
        if file == self.icu.0 {
            let path = self.icu.1.to_str().unwrap_or_default();
            let size = std::fs::metadata(path)
                .map_err(|_| ::pack::Error::Incomplete(file.to_owned()))?
                .len();
            return Ok(Box::new(::pack::Mapped::open(path, 0, size)?));
        }
        self.sections
            .iter()
            .find(|(held, _)| held == file)
            .map(|(_, bytes)| Box::new(Memory::new(bytes.clone())) as Box<dyn Source>)
            .ok_or_else(|| ::pack::Error::Incomplete(file.to_owned()))
    }
}

impl Compiler {
    /// docs/spec/runtime/engine.yaml, Registered
    pub fn sections(
        entry: &str,
        sources: &[(String, String)],
        items: Vec<(String, Vec<u8>)>,
        icu: &Path,
    ) -> Result<[(&'static str, Vec<u8>); 2], ScriptError> {
        let modules = Self::compile(sources)?;
        if !modules.iter().any(|(name, _)| name == entry) {
            return Err(ScriptError::load(format!("no entry module {entry}")));
        }
        let staged = modules::encode(entry, modules.clone(), items.clone())?;
        let functions = Self::functions(staged, icu)?;
        Self::validators(&functions)?;
        let mut items = items;
        items.push((modules::FUNCTIONS.to_owned(), functions));
        modules::encode(entry, modules, items)
    }

    /// docs/spec/runtime/engine.yaml, Registered
    fn validators(functions: &[u8]) -> Result<(), ScriptError> {
        let Ok(Value::Array(described)) = Value::decode(functions) else {
            return Err(ScriptError::pack(
                "functions described in a shape the compiler does not read",
            ));
        };
        for item in &described {
            let name = item.get("name").and_then(Value::as_str).unwrap_or_default();
            for (field, export) in [("args", "exportArgs"), ("returns", "exportReturns")] {
                if let Some(text) = item.get(field).and_then(Value::as_str) {
                    modules::validator(name, export, text)?;
                }
            }
        }
        Ok(())
    }

    /// docs/spec/runtime/engine.yaml, Registered
    fn functions(staged: [(&'static str, Vec<u8>); 2], icu: &Path) -> Result<Vec<u8>, ScriptError> {
        let failed = |error: ::pack::Error| ScriptError::load(error.to_string());
        let mut sections = Vec::with_capacity(staged.len());
        let mut files = Vec::with_capacity(staged.len());
        for (name, bytes) in staged {
            let size =
                u64::try_from(bytes.len()).map_err(|_| ScriptError::pack("a long section"))?;
            let section = Section::new(name, Digest::of(&bytes), size)
                .ok_or_else(|| ScriptError::pack("a section's name"))?;
            files.push((section.file(), bytes));
            sections.push(section);
        }
        let size = std::fs::metadata(icu)
            .map_err(|error| ScriptError::load(format!("{}: {error}", icu.display())))?
            .len();
        let icu_section = Section::new("icu", ::icu::DATA, size)
            .ok_or_else(|| ScriptError::pack("no icu section"))?;
        let icu_file = icu_section.file();
        sections.push(icu_section);
        let manifest =
            Manifest::new(ENGINE, Digest([0; 32]), Digest([0; 32]), sections).map_err(failed)?;
        let place = Staged {
            manifest: manifest.encode(),
            sections: files,
            icu: (icu_file, icu.to_path_buf()),
        };
        let pack = Installed::open(Rc::new(place), "manifest", &ENGINE).map_err(failed)?;
        let now = Now {
            wall_ms: 0.0,
            mono_ms: 0.0,
        };
        Engine::open(pack, now, [0; 16])?.functions()
    }

    /// docs/spec/runtime/engine.yaml, Compiled
    pub fn compile(sources: &[(String, String)]) -> Result<Vec<(String, Vec<u8>)>, ScriptError> {
        let mut graph = Graph {
            units: Vec::with_capacity(sources.len()),
            at: HashMap::with_capacity(sources.len()),
        };
        for (name, source) in sources {
            if let Entry::Vacant(at) = graph.at.entry(name) {
                at.insert(graph.units.len());
                graph.units.push(Unit {
                    name,
                    source,
                    module: Cell::new(None),
                });
            }
        }
        compiling(&graph, |ctx| Self::write(ctx, &graph))
            .ok_or_else(|| ScriptError::engine("no runtime"))?
    }

    fn write(ctx: &Context, graph: &Graph<'_>) -> Result<Vec<(String, Vec<u8>)>, ScriptError> {
        for unit in &graph.units {
            if graph.import(ctx, unit.name).is_none() {
                return Err(ScriptError::load(message(ctx)));
            }
        }
        let shim = |name: &str| {
            name.strip_prefix(modules::SHIM)
                .is_some_and(|rest| rest.starts_with('/'))
        };
        let mut order: Vec<&Unit<'_>> = graph.units.iter().collect();
        order.sort_by_key(|unit| !shim(unit.name));
        let mut writer =
            PackWriter::open(ctx).ok_or_else(|| ScriptError::engine("no pack writer"))?;
        let mut modules = Vec::with_capacity(order.len() + 1);
        for unit in order {
            let Some(module) = unit.module.get() else {
                continue;
            };
            let Some(bytes) = writer.module(module, shim(unit.name)) else {
                return Err(ScriptError::load(message(ctx)));
            };
            modules.push((unit.name.to_owned(), bytes));
        }
        let atoms = writer
            .atoms()
            .ok_or_else(|| ScriptError::engine("no atom table"))?;
        modules.push((modules::ATOMS.to_owned(), atoms));
        Ok(modules)
    }

    /// docs/spec/runtime/engine.yaml, Patched
    #[must_use]
    pub fn version() -> &'static str {
        version()
    }
}

/// docs/spec/runtime/engine.yaml, Failures
#[cold]
#[optimize(size)]
#[inline(never)]
fn message(ctx: &Context) -> String {
    let thrown = ctx.exception();
    thrown.try_text().map_or_else(
        |_| String::from("an exception"),
        |text| String::from_utf8_lossy(text.bytes()).into_owned(),
    )
}
