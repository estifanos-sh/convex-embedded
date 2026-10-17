use std::borrow::Cow;
use std::ops::Range;

use value::Reader;
#[cfg(feature = "compile")]
use value::Writer;

use crate::contract::CURRENT_SCRIPT_CONTRACT_ID;
use crate::ScriptError;

/// What a pack's bytes start with.
const MAGIC: &[u8; 4] = b"CEQ1";

/// An application's modules as QuickJS bytecode, one blob each, in one buffer a host reads or maps
/// whole: a module is read only when something first imports it. The bytes are the magic, then in
/// the value encoding's primitives the `script` contract the pack was compiled under, the entry
/// module's name, and each module's name and bytecode in ascending order of names.
///
/// QuickJS reads bytecode unchecked, so a pack compiled under any other `script` contract (another
/// QuickJS-ng, another port surface) is refused before any of it is read.
pub struct Pack {
    bytes: Cow<'static, [u8]>,
    entry: usize,
    modules: Vec<Module>,
}

struct Module {
    name: Range<usize>,
    code: Range<usize>,
}

impl Pack {
    /// The pack `bytes` hold, or why they are not one this engine reads.
    pub fn decode(bytes: impl Into<Cow<'static, [u8]>>) -> Result<Self, ScriptError> {
        let bytes = bytes.into();
        let (entry, modules) =
            Self::index(&bytes).ok_or_else(|| ScriptError::pack("bytes that are not a pack"))?;
        let contract = Reader::new(&bytes[MAGIC.len()..])
            .text()
            .map_err(|_| ScriptError::pack("bytes that are not a pack"))?;
        if contract != CURRENT_SCRIPT_CONTRACT_ID {
            return Err(ScriptError::pack(
                "a pack compiled under another script contract",
            ));
        }
        Ok(Self {
            bytes,
            entry,
            modules,
        })
    }

    fn index(bytes: &[u8]) -> Option<(usize, Vec<Module>)> {
        let rest = bytes.strip_prefix(MAGIC)?;
        let base = MAGIC.len();
        let mut input = Reader::new(rest);
        input.text().ok()?;
        let entry = input.text().ok()?;
        let count = input.count().ok()?;
        let mut modules: Vec<Module> = Vec::with_capacity(count);
        let mut entry_at = None;
        for at in 0..count {
            let name = input.text().ok()?.len();
            let name = base + input.at() - name..base + input.at();
            let code = input.slice().ok()?.len();
            let code = base + input.at() - code..base + input.at();
            if modules
                .last()
                .is_some_and(|last| bytes[last.name.clone()] >= bytes[name.clone()])
            {
                return None;
            }
            if bytes[name.clone()] == *entry.as_bytes() {
                entry_at = Some(at);
            }
            modules.push(Module { name, code });
        }
        input.finish().ok()?;
        Some((entry_at?, modules))
    }

    /// The entry module's name and bytecode.
    pub(crate) fn entry(&self) -> (&str, &[u8]) {
        let module = &self.modules[self.entry];
        (self.name(module), &self.bytes[module.code.clone()])
    }

    /// The bytecode of the module named `name`.
    pub(crate) fn module(&self, name: &str) -> Option<&[u8]> {
        let at = self
            .modules
            .binary_search_by(|module| self.name(module).cmp(name))
            .ok()?;
        Some(&self.bytes[self.modules[at].code.clone()])
    }

    fn name(&self, module: &Module) -> &str {
        std::str::from_utf8(&self.bytes[module.name.clone()]).unwrap_or_default()
    }

    /// The pack of `modules`, each a name and its bytecode, entered at `entry`; the names are
    /// sorted here.
    #[cfg(feature = "compile")]
    #[must_use]
    pub fn encode(entry: &str, modules: &mut [(String, Vec<u8>)]) -> Vec<u8> {
        modules.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let mut out = Writer::new();
        out.raw(MAGIC);
        out.str(CURRENT_SCRIPT_CONTRACT_ID);
        out.str(entry);
        out.count(modules.len());
        for (name, code) in modules.iter() {
            out.str(name);
            out.bytes(code);
        }
        out.finish()
    }
}
