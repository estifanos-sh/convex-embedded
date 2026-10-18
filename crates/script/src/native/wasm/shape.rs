//! A compiled module and what the JS API reflects of it that wasmi does not answer: its imports
//! and exports in the module's order, an exported entity's index (an exported function's `name`
//! is its index), and its active segments, which V8 checks against their memory or table before
//! it initializes any.
//!
//! wasmi names no function the module does not export, where V8 names every function by its
//! index; so the module wasmi compiles also exports each function under a name no module
//! spells ([`hidden`]), by which an instance's function is found from its index.

use wasmi::{Engine, Module};
use wasmparser::{
    BinaryReader, ConstExpr, DataKind, ElementItems, ElementKind, ExternalKind, FunctionBody,
    Operator, Parser, Payload, TypeRef,
};

/// What an import or an export is, as the JS API names it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Func,
    Table,
    Memory,
    Global,
    Tag,
}

impl Kind {
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Func => "function",
            Self::Table => "table",
            Self::Memory => "memory",
            Self::Global => "global",
            Self::Tag => "tag",
        }
    }

    const fn of(kind: ExternalKind) -> Self {
        match kind {
            ExternalKind::Func => Self::Func,
            ExternalKind::Table => Self::Table,
            ExternalKind::Memory => Self::Memory,
            ExternalKind::Global => Self::Global,
            ExternalKind::Tag => Self::Tag,
        }
    }

    const fn slot(self) -> usize {
        match self {
            Self::Func => 0,
            Self::Table => 1,
            Self::Memory => 2,
            Self::Global => 3,
            Self::Tag => 4,
        }
    }
}

pub(super) struct Export {
    pub(super) name: Box<str>,
    pub(super) kind: Kind,
    /// The index in its kind's index space, imports first.
    pub(super) index: u32,
}

/// An active segment's offset: a constant, an imported global's value, or an expression wasmi
/// alone evaluates.
#[derive(Clone, Copy)]
pub(super) enum Offset {
    Constant(u64),
    Global(u32),
    Computed,
}

/// An active data or element segment.
pub(super) struct Segment {
    /// Its index among the section's segments, passive and declared ones included.
    pub(super) index: u32,
    /// The memory or table it initializes.
    pub(super) target: u32,
    pub(super) offset: Offset,
    pub(super) length: u64,
}

/// A module wasmi compiled, and what the JS API reflects of it.
pub(super) struct Compiled {
    pub(super) module: Module,
    pub(super) shape: Shape,
}

/// What the JS API reflects of a module, read by wasmparser.
pub(super) struct Shape {
    /// Each import's kind, in the module's order, and its position in wasmi's order, which
    /// lists the imports of each kind together.
    pub(super) imports: Vec<(Kind, usize)>,
    pub(super) exports: Vec<Export>,
    /// How many functions, tables, memories and globals the module imports, which come first in
    /// their index spaces.
    imported: [u32; 5],
    /// Every function, imported or defined.
    pub(super) funcs: u32,
    /// How many globals the module defines.
    globals: u32,
    /// Whether a function divides or takes a remainder, which sets the [`CAUSE`] global.
    pub(super) divides: bool,
    /// Each memory a `memory.grow` grows, whose [`grown`] global it sets.
    pub(super) grows: Vec<u32>,
    /// The initial size of each memory and table the module defines.
    pub(super) memories: Vec<u64>,
    pub(super) tables: Vec<u64>,
    pub(super) data: Vec<Segment>,
    pub(super) elements: Vec<Segment>,
}

impl Compiled {
    /// Compiles `bytes`, or answers V8's text for why they do not compile.
    pub(super) fn new(engine: &Engine, bytes: &[u8]) -> Result<Self, String> {
        header(bytes)?;
        let refused = || reason(Module::new(engine, bytes).err().as_ref());
        let Some(mut shape) = Shape::read(bytes) else {
            return Err(refused());
        };
        let Some(rewritten) = shape.rewrite(bytes) else {
            return Err(refused());
        };
        // wasmi's text names offsets in the bytes it compiled; a refusal names the module's own.
        let module = Module::new(engine, &rewritten).map_err(|_| refused())?;
        Ok(Self { module, shape })
    }
}

impl Shape {
    /// The number of `kind`'s entities the module imports.
    pub(super) fn imports(&self, kind: Kind) -> u32 {
        self.imported[kind.slot()]
    }

    /// The module's bytes with every function also exported under its [`hidden`] name, and each
    /// division, remainder and `memory.grow` marked in hidden globals (see [`CAUSE`] and
    /// [`grown`]); `None` when its sections do not read. The hidden globals are defined after
    /// the module's own, so no index the module spells moves.
    fn rewrite(&mut self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut sections = Vec::new();
        let mut at = 8;
        while at < bytes.len() {
            let id = *bytes.get(at)?;
            let (size, read) = leb(bytes.get(at + 1..)?)?;
            let start = at + 1 + read;
            let end = start.checked_add(usize::try_from(size).ok()?)?;
            sections.push((id, at, start, end));
            at = end;
        }
        let content = |id: u8| -> Option<(u32, &[u8])> {
            let Some(&(_, _, start, end)) = sections.iter().find(|section| section.0 == id) else {
                return Some((0, &[]));
            };
            let section = bytes.get(start..end)?;
            let (count, read) = leb(section)?;
            Some((u32::try_from(count).ok()?, section.get(read..)?))
        };
        let first = self.imported[3].checked_add(self.globals)?;
        let memories = self.imported[2].checked_add(u32::try_from(self.memories.len()).ok()?)?;
        let mut grows = vec![false; usize::try_from(memories).ok()?];
        let (bodies, code) = content(10)?;
        let mut rewritten = Vec::with_capacity(code.len() + code.len() / 16 + 8);
        push_leb(&mut rewritten, u64::from(bodies));
        let mut at = 0;
        for _ in 0..bodies {
            let (size, read) = leb(code.get(at..)?)?;
            let start = at + read;
            let end = start.checked_add(usize::try_from(size).ok()?)?;
            let body = self.body(code.get(start..end)?, first, &mut grows)?;
            push_leb(&mut rewritten, u64::try_from(body.len()).ok()?);
            rewritten.extend_from_slice(&body);
            at = end;
        }
        self.grows = (0..)
            .zip(&grows)
            .filter(|(_, grows)| **grows)
            .map(|(memory, _)| memory)
            .collect();
        let added = if self.divides || !self.grows.is_empty() {
            memories.checked_add(1)?
        } else {
            0
        };

        let (count, existing) = content(6)?;
        let mut globals = Vec::with_capacity(existing.len() + 5 * at_most(added) + 5);
        push_leb(&mut globals, u64::from(count.checked_add(added)?));
        globals.extend_from_slice(existing);
        for _ in 0..added {
            globals.extend_from_slice(&[0x7f, 0x01, 0x41, 0x00, 0x0b]);
        }

        let (count, existing) = content(7)?;
        let mut exports = Vec::with_capacity(existing.len() + 8 * at_most(self.funcs) + 8);
        let named = if added == 0 { 0 } else { 1 + self.grows.len() };
        let total = u64::from(count) + u64::from(self.funcs) + u64::try_from(named).ok()?;
        push_leb(&mut exports, total);
        exports.extend_from_slice(existing);
        for index in 0..self.funcs {
            export(&mut exports, &hidden(index), 0, index)?;
        }
        if added > 0 {
            export(&mut exports, CAUSE, 3, first)?;
            for memory in &self.grows {
                export(&mut exports, &grown(*memory), 3, first + 1 + memory)?;
            }
        }

        let mut replaced: Vec<(u8, Vec<u8>)> = vec![(7, exports)];
        if sections.iter().any(|section| section.0 == 10) {
            replaced.push((10, rewritten));
        }
        if added > 0 {
            replaced.push((6, globals));
        }
        let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 8 + 64);
        out.extend_from_slice(bytes.get(..8)?);
        for &(id, at, _, end) in &sections {
            for (missing, content) in &mut replaced {
                if order(id).is_some_and(|rank| order(*missing).is_some_and(|own| own < rank))
                    && !sections.iter().any(|section| section.0 == *missing)
                    && !content.is_empty()
                {
                    section(&mut out, *missing, &std::mem::take(content))?;
                }
            }
            match replaced.iter_mut().find(|(replace, _)| *replace == id) {
                Some((_, content)) => section(&mut out, id, &std::mem::take(content))?,
                None => out.extend_from_slice(bytes.get(at..end)?),
            }
        }
        for (missing, content) in replaced {
            if !content.is_empty() {
                section(&mut out, missing, &content)?;
            }
        }
        Some(out)
    }

    /// A function body with each division and remainder setting the [`CAUSE`] global while it
    /// runs, and each `memory.grow` setting its memory's [`grown`] global: two instructions
    /// either side of a division or remainder, two after a `memory.grow`.
    fn body(&mut self, body: &[u8], first: u32, grows: &mut [bool]) -> Option<Vec<u8>> {
        let mut reader = FunctionBody::new(BinaryReader::new(body, 0))
            .get_operators_reader()
            .ok()?;
        let mut out = Vec::with_capacity(body.len() + 16);
        let mut copied = 0;
        while !reader.eof() {
            let start = reader.original_position();
            let operator = reader.read().ok()?;
            let end = reader.original_position();
            let (cause, memory) = match operator {
                Operator::I32RemS | Operator::I32RemU | Operator::I64RemS | Operator::I64RemU => {
                    (REMAINDER, None)
                }
                Operator::I32DivS | Operator::I64DivS => (DIVISION, None),
                Operator::MemoryGrow { mem } => (0, Some(mem)),
                _ => continue,
            };
            out.extend_from_slice(body.get(copied..start)?);
            if cause != 0 {
                self.divides = true;
                set(&mut out, first, cause);
            }
            out.extend_from_slice(body.get(start..end)?);
            if cause != 0 {
                set(&mut out, first, 0);
            }
            if let Some(memory) = memory {
                *grows.get_mut(usize::try_from(memory).ok()?)? = true;
                set(&mut out, first.checked_add(1)?.checked_add(memory)?, 1);
            }
            copied = end;
        }
        out.extend_from_slice(body.get(copied..)?);
        Some(out)
    }

    /// One pass of wasmparser over a module, or `None` when it does not read.
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut imports = Vec::new();
        let mut kinds = [0usize; 5];
        let mut exports = Vec::new();
        let mut imported = [0u32; 5];
        let mut funcs = 0u32;
        let mut globals = 0u32;
        let mut memories = Vec::new();
        let mut tables = Vec::new();
        let mut data = Vec::new();
        let mut elements = Vec::new();
        for payload in Parser::new(0).parse_all(bytes) {
            match payload.ok()? {
                Payload::ImportSection(reader) => {
                    for import in reader {
                        let kind = match import.ok()?.ty {
                            TypeRef::Func(_) => Kind::Func,
                            TypeRef::Table(_) => Kind::Table,
                            TypeRef::Memory(_) => Kind::Memory,
                            TypeRef::Global(_) => Kind::Global,
                            TypeRef::Tag(_) => Kind::Tag,
                        };
                        imports.push((kind, kinds[kind.slot()]));
                        kinds[kind.slot()] += 1;
                        imported[kind.slot()] += 1;
                    }
                }
                Payload::FunctionSection(reader) => funcs = reader.count(),
                Payload::GlobalSection(reader) => globals = reader.count(),
                Payload::TableSection(reader) => {
                    for table in reader {
                        tables.push(table.ok()?.ty.initial);
                    }
                }
                Payload::MemorySection(reader) => {
                    for memory in reader {
                        memories.push(memory.ok()?.initial);
                    }
                }
                Payload::ExportSection(reader) => {
                    for export in reader {
                        let export = export.ok()?;
                        exports.push(Export {
                            name: export.name.into(),
                            kind: Kind::of(export.kind),
                            index: export.index,
                        });
                    }
                }
                Payload::ElementSection(reader) => elements = Self::elements(reader)?,
                Payload::DataSection(reader) => data = Self::data(reader)?,
                _ => {}
            }
        }
        let mut order = [0usize; 5];
        for at in 1..5 {
            order[at] = order[at - 1] + kinds[at - 1];
        }
        let imports = imports
            .into_iter()
            .map(|(kind, at)| (kind, order[kind.slot()] + at))
            .collect();
        Some(Self {
            imports,
            exports,
            funcs: imported[0].checked_add(funcs)?,
            imported,
            globals,
            divides: false,
            grows: Vec::new(),
            memories,
            tables,
            data,
            elements,
        })
    }

    fn elements(reader: wasmparser::ElementSectionReader<'_>) -> Option<Vec<Segment>> {
        let mut out = Vec::new();
        for (index, element) in (0..).zip(reader) {
            let element = element.ok()?;
            let ElementKind::Active {
                table_index,
                offset_expr,
            } = element.kind
            else {
                continue;
            };
            let length = match element.items {
                ElementItems::Functions(items) => items.count(),
                ElementItems::Expressions(_, items) => items.count(),
            };
            out.push(Segment {
                index,
                target: table_index.unwrap_or(0),
                offset: offset(&offset_expr)?,
                length: u64::from(length),
            });
        }
        Some(out)
    }

    fn data(reader: wasmparser::DataSectionReader<'_>) -> Option<Vec<Segment>> {
        let mut out = Vec::new();
        for (index, segment) in (0..).zip(reader) {
            let segment = segment.ok()?;
            let DataKind::Active {
                memory_index,
                offset_expr,
            } = segment.kind
            else {
                continue;
            };
            out.push(Segment {
                index,
                target: memory_index,
                offset: offset(&offset_expr)?,
                length: u64::try_from(segment.data.len()).ok()?,
            });
        }
        Some(out)
    }
}

/// A segment's offset when it is a constant or an imported global's value, which are the
/// offsets a toolchain writes; `None` for any other expression, which wasmi alone checks.
fn offset(expression: &ConstExpr<'_>) -> Option<Offset> {
    let mut operators = expression.get_operators_reader();
    let found = match operators.read().ok()? {
        Operator::I32Const { value } => Offset::Constant(u64::from(value.cast_unsigned())),
        Operator::I64Const { value } => Offset::Constant(value.cast_unsigned()),
        Operator::GlobalGet { global_index } => Offset::Global(global_index),
        _ => Offset::Computed,
    };
    Some(found)
}

fn leb(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0u64;
    for (at, byte) in bytes.iter().enumerate().take(10) {
        value |= u64::from(byte & 0x7f) << (7 * at);
        if byte & 0x80 == 0 {
            return Some((value, at + 1));
        }
    }
    None
}

fn push_leb(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// V8's texts for a module whose preamble is wrong (`ModuleDecoderImpl::DecodeModuleHeader`).
fn header(bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Err("BufferSource argument is empty".to_owned());
    }
    word(bytes, 0, *b"\0asm", "magic word")?;
    word(bytes, 4, [1, 0, 0, 0], "version")
}

fn word(bytes: &[u8], at: usize, expected: [u8; 4], what: &str) -> Result<(), String> {
    let Some(found) = bytes.get(at..at + 4) else {
        return Err(format!("expected 4 bytes, fell off end @+{at}"));
    };
    if found == expected {
        return Ok(());
    }
    Err(format!(
        "expected {what} {}, found {} @+{at}",
        hex(&expected),
        hex(found)
    ))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 3);
    for (at, byte) in bytes.iter().enumerate() {
        if at > 0 {
            out.push(' ');
        }
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

/// Why wasmi refused a module: its own text, which V8's does not match past the preamble.
#[cold]
#[inline(never)]
fn reason(error: Option<&wasmi::Error>) -> String {
    error.map_or_else(
        || "the module does not compile".to_owned(),
        ToString::to_string,
    )
}

/// The hidden global a division or remainder holds its cause in while it runs, `0` otherwise:
/// wasmi answers one trap for a division and a remainder by zero, and one for a signed
/// division's overflow and a truncation's, where V8 tells each apart. Only the instruction that
/// traps leaves it set, so at most one instance's is set when a trap reaches JavaScript.
pub(super) const CAUSE: &str = "\u{FFFF}cause";

/// The [`CAUSE`] of a remainder.
pub(super) const REMAINDER: u8 = 1;

/// The [`CAUSE`] of a signed division, the one that overflows.
pub(super) const DIVISION: u8 = 2;

/// The hidden global each `memory.grow` of `memory` sets, even by nothing, after which V8 has
/// detached the memory's buffer.
pub(super) fn grown(memory: u32) -> String {
    format!("\u{FFFF}grown{memory}")
}

/// A section's rank in the order the binary format fixes, `None` for a custom section.
const fn order(id: u8) -> Option<u8> {
    match id {
        1..=5 => Some(id),
        13 => Some(6),
        6..=9 => Some(id + 1),
        12 => Some(11),
        10 | 11 => Some(id + 2),
        _ => None,
    }
}

fn section(out: &mut Vec<u8>, id: u8, content: &[u8]) -> Option<()> {
    out.push(id);
    push_leb(out, u64::try_from(content.len()).ok()?);
    out.extend_from_slice(content);
    Some(())
}

fn export(out: &mut Vec<u8>, name: &str, kind: u8, index: u32) -> Option<()> {
    push_leb(out, u64::try_from(name.len()).ok()?);
    out.extend_from_slice(name.as_bytes());
    out.push(kind);
    push_leb(out, u64::from(index));
    Some(())
}

/// `i32.const value` `global.set global`.
fn set(out: &mut Vec<u8>, global: u32, value: u8) {
    out.extend_from_slice(&[0x41, value, 0x24]);
    push_leb(out, u64::from(global));
}

fn at_most(count: u32) -> usize {
    usize::try_from(count).unwrap_or(0)
}

/// The name under which the module wasmi compiles exports function `index`: it begins with a
/// noncharacter, which no toolchain writes in a name.
pub(super) fn hidden(index: u32) -> String {
    format!("\u{FFFF}{index}")
}
