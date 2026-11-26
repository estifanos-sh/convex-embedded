//! k4fix.md's review harness over the chunk core (`sequence::chunk`): a deployment folding rows
//! into a router of chunks, and devices that hold the head they last received plus their own
//! pending records in the keys they were authored in, minted again in the head's keys on every
//! head (fix 3). Every inserted char is a unique scalar, so the oracle reads identities, not
//! text, and a mark's oracle the identities its author saw (wmarkspike.md). `packages/embedded/
//! bench/walker/chunk.ts` is the same harness over the TypeScript core.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rustc_hash::FxHashSet;
use sequence::Writer;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Chunks, Content, Fold};
use sequence::chunk::key::{Author, El, Inc, Key, Run, Who, levels, resolve};
use sequence::chunk::map::Maps;
use sequence::chunk::marks::{Marks, Stretch};
use sequence::chunk::mint::mint;
use sequence::chunk::op::Op;
use sequence::chunk::pages::Pages;
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Seg, Span, Text, count};
use sequence::chunk::writers::Writers;
use value::Value;

pub(super) type Out<T> = Result<T, String>;

/// A dictionary entry as a check reads it: its writer's 17 bytes and its index.
pub(super) const DICTIONARY_ENTRY: usize = 19;

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every core error becomes its report"
)]
pub(super) fn fault(error: sequence::Error) -> String {
    error.to_string()
}

/// k4fix's seeded generator, the same in both ports.
pub(super) struct Random(u32);

impl Random {
    pub(super) const fn new(seed: u32) -> Self {
        Self(seed)
    }

    pub(super) fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 0x3d));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }

    /// `floor(next() * n)`.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the floor of a fraction of n, within 0..n"
    )]
    pub(super) fn below(&mut self, n: usize) -> usize {
        let n = f64::from(u32::try_from(n).unwrap_or(u32::MAX));
        (self.next() * n).floor() as usize
    }
}

const ID0: u32 = 0x100;

pub(super) fn id_char(id: u32) -> char {
    let code = id + ID0;
    let code = if code >= 0xd800 { code + 0x800 } else { code };
    char::from_u32(code).unwrap_or('?')
}

pub(super) fn char_id(c: char) -> u32 {
    let code = u32::from(c);
    (if code >= 0xe000 { code - 0x800 } else { code }).wrapping_sub(ID0)
}

#[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
pub(super) fn ratio(n: usize, d: usize) -> f64 {
    (n as f64 / d.max(1) as f64 * 100.0).round() / 100.0
}

/// The bytes of a chunk's segments section: its keys, apart from its marks and its chars.
pub(super) fn key_bytes(segs: &Pages<Seg>) -> Out<usize> {
    let mut out = value::Writer::new();
    let segs: Vec<Seg> = segs.iter().cloned().collect();
    sequence::chunk::codec::segments(&mut out, &segs).map_err(fault)?;
    Ok(out.finish().len())
}

pub(super) fn writer(index: usize) -> Writer {
    Writer::replica(&format!("chunk writer {index}"))
}

/// A mark as its author saw it: the identities of the chars it named, and their visible
/// positions, which only the positional control reads.
#[derive(Clone)]
pub(super) struct Marked {
    pub(super) key: String,
    pub(super) value: Option<Value>,
    pub(super) ids: Vec<u32>,
    pub(super) at: (usize, usize),
}

#[derive(Clone)]
pub(super) struct Rec {
    pub(super) id: usize,
    pub(super) writer: Writer,
    /// The unindexed writers its ops name past its own, `Who::Named(1)` on: its call's name
    /// table after the writer itself (docs/spec/fields/ids.yaml, Named).
    pub(super) names: Vec<Writer>,
    pub(super) ops: Vec<Op>,
    pub(super) ins: Vec<u32>,
    pub(super) del: Vec<u32>,
    pub(super) mark: Option<Marked>,
    pub(super) sent: bool,
}

/// What a search breaks on purpose, so its oracle is shown to see it: re-keyed incarnations seated
/// at the router's end, or one of wmarkspike.md's three mark controls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Control {
    None,
    Append,
    /// A mark's spans folded in the keys its author saw, not through the maps.
    Untranslated,
    /// A mark folded over the visible positions its author saw, not its keys.
    Positional,
    /// A fold's marks applied after its text, latest committed first.
    Reverse,
}

impl Control {
    pub(super) fn decode(flag: Option<&str>) -> Option<Self> {
        match flag {
            None => Some(Self::None),
            Some("control") => Some(Self::Append),
            Some("untranslated") => Some(Self::Untranslated),
            Some("positional") => Some(Self::Positional),
            Some("reverse") => Some(Self::Reverse),
            Some(_) => None,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Append => "append",
            Self::Untranslated => "untranslated",
            Self::Positional => "positional",
            Self::Reverse => "reverse",
        }
    }
}

/// The chunks a deployment stores, read by incarnation and counted.
#[derive(Default)]
pub(super) struct Store {
    pub(super) chunks: HashMap<Inc, Chunk>,
    pub(super) reads: usize,
}

impl Chunks for Store {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        self.reads += 1;
        self.chunks
            .get(&inc)
            .cloned()
            .ok_or_else(|| sequence::Error::missing(format!("chunk {inc}")))
    }
}

/// A container on the deployment: its router, chunks and maps.
pub(super) struct Container {
    pub(super) router: Router,
    pub(super) store: Store,
    pub(super) maps: Maps,
    pub(super) next: Inc,
    pub(super) version: u32,
    pub(super) bound: Bound,
    pub(super) content: Content,
    pub(super) control: Control,
    pub(super) rekeys: usize,
    pub(super) by_levels: usize,
    pub(super) translated: usize,
    /// The segments the fold's deletes and marks walked.
    pub(super) walked: usize,
    /// The most segments a chunk held as a fold wrote or re-keyed it: what one place or strike
    /// moves at most.
    pub(super) most_segments: usize,
    /// The router entries a re-key's seat renumbered, counted on the router the fold wrote.
    pub(super) renumbered: usize,
    /// The chars its ahead deletes kept, and those its inserts met.
    pub(super) kept: usize,
    pub(super) met: usize,
}

impl Container {
    /// The text `seed` as its first state, born under `bound` (docs/spec/fields/merge.yaml,
    /// Born): one chunk of incarnation 1 cut by the fold's own re-key.
    pub(super) fn new(seed: &str, bound: Bound, control: Control) -> Out<Self> {
        let run: Run = Rc::from([El::Inc(1)].as_slice());
        let segs = if seed.is_empty() {
            Vec::new()
        } else {
            vec![Seg::new(run, 0, seed.to_owned())]
        };
        let chunk = Chunk::new(1, Text::new(segs));
        let chars = u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX);
        let mut store = Store::default();
        store.chunks.insert(1, chunk);
        let maps = Maps::default();
        let mut next = 1;
        let mut fold = Fold::new(
            Content::Text,
            Router::new(vec![Entry {
                inc: 1,
                version: 0,
                chars,
            }]),
            &maps,
            &mut store,
        );
        fold.chunk(1).map_err(fault)?;
        let born = fold.finish(&bound, &mut next, 0).map_err(fault)?;
        store.reads = 0;
        for map in &born.maps {
            store.chunks.remove(&map.inc);
        }
        for chunk in born.chunks {
            store.chunks.insert(chunk.inc, chunk);
        }
        Ok(Self {
            router: born.router,
            store,
            maps,
            next,
            version: 1,
            bound,
            content: Content::Marks,
            control,
            rekeys: 0,
            by_levels: 0,
            translated: 0,
            walked: 0,
            most_segments: 0,
            renumbered: 0,
            kept: 0,
            met: 0,
        })
    }

    /// One fold over records in commit order, a record's ops in order. A record is its name
    /// table, its writer first, and its ops; the field's dictionary `writers` admits the table's
    /// names, then its writer, at the first record naming each. `at` holds each record's mark as
    /// its author saw it, for the positional control.
    pub(super) fn fold(
        &mut self,
        records: &[(&[Writer], &[Op])],
        at: &[Option<(usize, usize)>],
        writers: &mut Writers,
    ) -> Out<()> {
        let tables: Vec<Vec<u32>> = records
            .iter()
            .map(|(names, _)| {
                for name in names.iter().skip(1) {
                    writers.admit(*name);
                }
                names.iter().map(|name| writers.admit(*name)).collect()
            })
            .collect();
        let control = self.control;
        let mut fold = Fold::new(
            self.content,
            self.router.clone(),
            &self.maps,
            &mut self.store,
        );
        let mut late = Vec::new();
        for (index, ((_, ops), own)) in records.iter().zip(&tables).enumerate() {
            let own = own.as_slice();
            for op in *ops {
                let Op::Mark { key, value, spans } = op else {
                    fold.step(op, own).map_err(fault)?;
                    continue;
                };
                match control {
                    Control::Untranslated => {
                        untranslated(&mut fold, spans, own, key, value.as_ref())?;
                    }
                    Control::Positional => {
                        if let Some(Some((from, len))) = at.get(index) {
                            positional(&mut fold, *from, *len, key, value.as_ref())?;
                        }
                    }
                    Control::Reverse => late.push((op, own)),
                    Control::None | Control::Append => fold.step(op, own).map_err(fault)?,
                }
            }
        }
        for (op, own) in late.into_iter().rev() {
            fold.step(op, own).map_err(fault)?;
        }
        let folded = fold
            .finish(&self.bound, &mut self.next, self.version)
            .map_err(fault)?;
        self.walked += folded.walked;
        self.translated += folded.translated;
        self.kept += folded.kept;
        self.met += folded.met;
        self.rekeys += folded.maps.len();
        let before: HashSet<Inc> = self
            .router
            .entries()
            .iter()
            .map(|entry| entry.inc)
            .collect();
        self.by_levels += folded.by_levels;
        for chunk in &folded.chunks {
            self.most_segments = self.most_segments.max(chunk.text.segs.len());
        }
        for map in &folded.maps {
            self.most_segments = self.most_segments.max(map.entries.len());
            let seated = map
                .entries
                .iter()
                .filter_map(|entry| folded.router.rank(entry.inc).ok())
                .min()
                .unwrap_or(0);
            self.renumbered += folded.router.entries().len() - seated;
        }
        for chunk in folded.chunks {
            self.store.chunks.insert(chunk.inc, chunk);
        }
        for map in folded.maps {
            self.store.chunks.remove(&map.inc);
            self.maps.insert(map);
        }
        self.router = if self.control == Control::Append {
            let (old, made): (Vec<Entry>, Vec<Entry>) = folded
                .router
                .entries()
                .iter()
                .partition(|entry| before.contains(&entry.inc));
            Router::new(old.into_iter().chain(made).collect())
        } else {
            folded.router
        };
        self.version += 1;
        Ok(())
    }

    /// Every chunk in router order, as one text and its marks.
    pub(super) fn head(&self) -> Chunk {
        let mut segs = Vec::new();
        let mut stretches = Vec::new();
        let mut base = 0u32;
        for entry in self.router.entries() {
            if let Some(chunk) = self.store.chunks.get(&entry.inc) {
                segs.extend(chunk.text.segs.iter().cloned());
                for stretch in &chunk.marks.stretches {
                    stretches.push(Stretch {
                        start: stretch.start + base,
                        ..stretch.clone()
                    });
                }
                base += u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX);
            }
        }
        Chunk {
            inc: 0,
            text: Text::new(segs),
            marks: Marks::new(stretches),
            items: None,
            ahead: Text::default(),
        }
    }

    /// The chunks' bytes and the router's, FNV-1a, for the ports to compare.
    pub(super) fn digest(&self, hash: &mut u32) -> Out<usize> {
        let mut bytes = 0;
        let mut out = value::Writer::new();
        self.router.write(&mut out);
        let mut all = out.finish();
        for entry in self.router.entries() {
            if let Some(chunk) = self.store.chunks.get(&entry.inc) {
                let encoded = chunk.encode().map_err(fault)?;
                bytes += encoded.len();
                all.extend(encoded);
            }
        }
        for byte in all {
            *hash = (*hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
        Ok(bytes)
    }
}

/// A mark op's key, value and spans.
pub(super) type Mark = (String, Option<Value>, Vec<Span>);

/// A record's ops in the keys of the incarnations that stand at `upto`: its deletes, its
/// insert's pieces, then its marks.
pub(super) struct Translated {
    pub(super) dels: Vec<Span>,
    pub(super) ins: Vec<Seg>,
    pub(super) marks: Vec<Mark>,
}

impl Translated {
    /// Applies them to a view whose keys are `router`'s.
    pub(super) fn apply(self, view: &mut Chunk, router: &Router) -> Out<()> {
        for span in &self.dels {
            view.strike(router, span).map_err(fault)?;
        }
        for seg in self.ins {
            view.place(router, seg).map_err(fault)?;
        }
        for (key, value, spans) in &self.marks {
            for span in spans {
                view.paint(router, span, key, value.as_ref())
                    .map_err(fault)?;
            }
        }
        Ok(())
    }
}

/// The untranslated control: a mark over its spans as its record names them, through no map.
fn untranslated(
    fold: &mut Fold<'_>,
    spans: &[Span],
    names: &[u32],
    key: &str,
    value: Option<&Value>,
) -> Out<()> {
    let router = fold.router().clone();
    for span in spans {
        let span = Span {
            run: resolve(&span.run, names).map_err(fault)?,
            off: span.off,
            len: span.len,
        };
        let Some(El::Inc(inc)) = span.run.first() else {
            continue;
        };
        if router.holds(*inc) {
            fold.chunk(*inc)
                .map_err(fault)?
                .paint(&router, &span, key, value)
                .map_err(fault)?;
        }
    }
    Ok(())
}

/// The positional control: a mark over the chars at visible positions `from` to `from + len` of
/// the fold's chunks as they stand.
fn positional(
    fold: &mut Fold<'_>,
    from: usize,
    len: usize,
    key: &str,
    value: Option<&Value>,
) -> Out<()> {
    let incs: Vec<Inc> = fold
        .router()
        .entries()
        .iter()
        .map(|entry| entry.inc)
        .collect();
    let mut base = 0;
    for inc in incs {
        let chunk = fold.chunk(inc).map_err(fault)?;
        let chars = chunk.text.chars();
        let (lo, hi) = (from.max(base), (from + len).min(base + chars));
        if lo < hi {
            chunk.marks.paint(&[(lo - base, hi - lo)], key, value);
        }
        base += chars;
    }
    Ok(())
}

pub(super) fn translate(maps: &Maps, ops: &[Op], upto: u32, own: Option<u32>) -> Out<Translated> {
    let mut read = FxHashSet::default();
    let named = |span: &Span| -> Out<Span> {
        Ok(match own {
            Some(own) => Span {
                run: resolve(&span.run, &[own]).map_err(fault)?,
                off: span.off,
                len: span.len,
            },
            None => span.clone(),
        })
    };
    let mut dels = Vec::new();
    let mut ins = Vec::new();
    let mut marks = Vec::new();
    for op in ops {
        match op {
            Op::Delete { spans } => {
                for span in spans {
                    dels.extend(
                        maps.current(&named(span)?, upto, &mut read)
                            .map_err(fault)?,
                    );
                }
            }
            Op::Insert { spans, text } => {
                let mut rest: &str = text;
                for span in spans {
                    for piece in maps
                        .current(&named(span)?, upto, &mut read)
                        .map_err(fault)?
                    {
                        let cut = sequence::chunk::text::byte(rest, piece.len);
                        let (head, tail) = rest.split_at(cut);
                        rest = tail;
                        ins.push(Seg::new(piece.run, piece.off, head.to_owned()));
                    }
                }
            }
            Op::Mark { key, value, spans } => {
                let mut pieces = Vec::new();
                for span in spans {
                    pieces.extend(
                        maps.current(&named(span)?, upto, &mut read)
                            .map_err(fault)?,
                    );
                }
                marks.push((key.clone(), value.clone(), pieces));
            }
            Op::Put { .. }
            | Op::Drop { .. }
            | Op::Move { .. }
            | Op::Set { .. }
            | Op::Nest { .. }
            | Op::Hang { .. }
            | Op::Keyed { .. }
            | Op::Ahead(_) => {
                return Err("a list, tree, keyed or ahead op in a device's text".to_owned());
            }
        }
    }
    Ok(Translated { dels, ins, marks })
}

/// What the mark oracle found, by (char, mark key) (wmarkspike.md, The search): the store lacks
/// the oracle's value (lost), holds one a later committed op cleared (resurrected) or superseded
/// (wrong), or marks a char no op named (extra).
#[derive(Clone, Copy, Default)]
pub(super) struct Faults {
    pub(super) lost: usize,
    pub(super) resurrected: usize,
    pub(super) wrong: usize,
    pub(super) extra: usize,
    pub(super) marked: usize,
}

impl Faults {
    pub(super) const fn bad(&self) -> bool {
        self.lost + self.resurrected + self.wrong + self.extra > 0
    }

    pub(super) const fn add(&mut self, other: &Self) {
        self.lost += other.lost;
        self.resurrected += other.resurrected;
        self.wrong += other.wrong;
        self.extra += other.extra;
    }
}

pub(super) struct World {
    pub(super) field: Container,
    pub(super) writers: Writers,
    pub(super) rows: Vec<Rec>,
    pub(super) folded: HashSet<usize>,
    pub(super) applied: Vec<Rec>,
    pub(super) snapshots: Vec<String>,
    pub(super) seed_ids: Vec<u32>,
    pub(super) next_id: u32,
    pub(super) next_rec: usize,
    pub(super) random: Random,
    pub(super) refuse: f64,
    pub(super) sent_deepest: usize,
    pub(super) quiet: bool,
    /// Typing's text: one-byte letters in place of identities.
    pub(super) letters: bool,
    /// The mark oracle against the deployment after every fold, summed.
    pub(super) at_folds: Faults,
}

const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvw";

impl World {
    pub(super) fn new(
        seed_len: usize,
        bound: Bound,
        random: Random,
        refuse: f64,
        control: Control,
    ) -> Out<Self> {
        let mut seed = String::new();
        let mut seed_ids = Vec::new();
        let mut next_id = 0;
        for _ in 0..seed_len {
            seed_ids.push(next_id);
            seed.push(id_char(next_id));
            next_id += 1;
        }
        Ok(Self {
            field: Container::new(&seed, bound, control)?,
            writers: Writers::default(),
            rows: Vec::new(),
            folded: HashSet::new(),
            applied: Vec::new(),
            snapshots: Vec::new(),
            seed_ids,
            next_id,
            next_rec: 0,
            random,
            refuse,
            sent_deepest: 0,
            quiet: false,
            letters: false,
            at_folds: Faults::default(),
        })
    }

    pub(super) fn fold(&mut self) -> Out<()> {
        let rows = std::mem::take(&mut self.rows);
        let tables: Vec<Vec<Writer>> = rows
            .iter()
            .map(|rec| {
                std::iter::once(rec.writer)
                    .chain(rec.names.iter().copied())
                    .collect()
            })
            .collect();
        let ops: Vec<(&[Writer], &[Op])> = rows
            .iter()
            .zip(&tables)
            .map(|(rec, table)| (table.as_slice(), rec.ops.as_slice()))
            .collect();
        let at: Vec<Option<(usize, usize)>> = rows
            .iter()
            .map(|rec| rec.mark.as_ref().map(|mark| mark.at))
            .collect();
        self.field.fold(&ops, &at, &mut self.writers)?;
        let marked = rows.iter().any(|rec| rec.mark.is_some());
        for rec in rows {
            self.folded.insert(rec.id);
            self.applied.push(rec);
        }
        if !self.quiet {
            let head = self.field.head();
            self.snapshots.push(head.text.render());
            if marked {
                let faults = marks_against(self, &head)?;
                self.at_folds.add(&faults);
            }
        }
        Ok(())
    }
}

pub(super) struct Dev {
    pub(super) writer: Writer,
    /// Its index in the field's dictionary, once a check read it.
    pub(super) index: Option<u32>,
    pub(super) chars: i64,
    pub(super) head: Chunk,
    pub(super) router: Router,
    pub(super) since: u32,
    pub(super) pending: Vec<Rec>,
    seen: Option<(Chunk, usize)>,
    pub(super) offline: bool,
}

fn key_of(span: &Span) -> Key<'_> {
    Key::char(&span.run, span.off)
}

fn joined(spans: &mut Vec<Span>, char: Span) {
    match spans.last_mut() {
        Some(last) if last.run == char.run && last.off + count(last.len) == char.off => {
            last.len += 1;
        }
        _ => spans.push(Span { len: 1, ..char }),
    }
}

/// A mark section's canonical bytes over a whole view: equal marks on equal chars, whatever their
/// keys.
fn section(view: &Chunk) -> Out<Vec<u8>> {
    let mut out = value::Writer::new();
    view.marks
        .write(&mut out, view.text.chars())
        .map_err(fault)?;
    Ok(out.finish())
}

impl Dev {
    pub(super) fn new(index: usize, world: &World) -> Self {
        Self {
            writer: writer(index),
            index: None,
            chars: 1,
            head: world.field.head(),
            router: world.field.router.clone(),
            since: world.field.version,
            pending: Vec::new(),
            seen: None,
            offline: false,
        }
    }

    pub(super) const fn author(&self) -> Author {
        Author::device(match self.index {
            Some(index) => Who::Index(index),
            None => Who::OWN,
        })
    }

    pub(super) fn view(&mut self, world: &World) -> Out<&Chunk> {
        let (mut view, mut count) = self.seen.take().unwrap_or_else(|| (self.head.clone(), 0));
        while count < self.pending.len() {
            if let Some(rec) = self.pending.get(count) {
                translate(&world.field.maps, &rec.ops, self.since, self.index)?
                    .apply(&mut view, &self.router)?;
            }
            count += 1;
        }
        let seen = self.seen.insert((view, count));
        Ok(&seen.0)
    }

    fn snap(&mut self, world: &mut World) -> Out<()> {
        if world.quiet {
            return Ok(());
        }
        let text = self.view(world)?.text.render();
        world.snapshots.push(text);
        Ok(())
    }

    pub(super) fn len(&mut self, world: &World) -> Out<usize> {
        Ok(self.view(world)?.text.chars())
    }

    pub(super) fn kind(&mut self, world: &mut World, pos: usize, len: usize) -> Out<()> {
        let view = &self.view(world)?.text;
        let n = view.chars();
        let p = pos.min(n);
        let left = p.checked_sub(1).and_then(|at| view.at(at));
        let right = view.at(p);
        let mut ids = Vec::new();
        let mut text = String::new();
        for _ in 0..len {
            ids.push(world.next_id);
            text.push(if world.letters {
                let at = usize::try_from(world.next_id).unwrap_or(0) % LETTERS.len();
                char::from(LETTERS.get(at).copied().unwrap_or(b'a'))
            } else {
                id_char(world.next_id)
            });
            world.next_id += 1;
        }
        let made = mint(
            left.as_ref().map(key_of).as_ref(),
            right.as_ref().map(key_of).as_ref(),
            len,
            self.author(),
            &mut self.chars,
            &self.router,
        )
        .map_err(fault)?;
        let id = world.next_rec;
        world.next_rec += 1;
        self.pending.push(Rec {
            id,
            writer: self.writer,
            names: Vec::new(),
            ops: vec![Op::Insert {
                spans: vec![Span {
                    run: made.run,
                    off: made.off,
                    len,
                }],
                text,
            }],
            ins: ids,
            del: Vec::new(),
            mark: None,
            sent: false,
        });
        self.snap(world)
    }

    /// The chars at visible positions `pos` to `pos + len` of its view, as spans, and their
    /// identities.
    fn named(&mut self, world: &World, pos: usize, len: usize) -> Out<(Vec<Span>, Vec<u32>)> {
        let view = &self.view(world)?.text;
        let n = view.chars();
        let take = len.min(n.saturating_sub(pos));
        let rendered: Vec<char> = view.render().chars().collect();
        let mut spans: Vec<Span> = Vec::new();
        let mut ids = Vec::new();
        for at in pos..pos + take {
            let Some(char) = view.at(at) else {
                continue;
            };
            if let Some(c) = rendered.get(at) {
                ids.push(char_id(*c));
            }
            joined(&mut spans, char);
        }
        Ok((spans, ids))
    }

    pub(super) fn erase(&mut self, world: &mut World, pos: usize, len: usize) -> Out<()> {
        if pos >= self.len(world)? {
            return Ok(());
        }
        let (spans, ids) = self.named(world, pos, len)?;
        let id = world.next_rec;
        world.next_rec += 1;
        self.pending.push(Rec {
            id,
            writer: self.writer,
            names: Vec::new(),
            ops: vec![Op::Delete { spans }],
            ins: Vec::new(),
            del: ids,
            mark: None,
            sent: false,
        });
        self.snap(world)
    }

    /// Marks the chars at visible positions `pos` to `pos + len` of its view: the op names their
    /// keys as a delete range does.
    pub(super) fn mark(
        &mut self,
        world: &mut World,
        pos: usize,
        len: usize,
        key: &str,
        value: Option<Value>,
    ) -> Out<()> {
        let n = self.len(world)?;
        if pos >= n {
            return Ok(());
        }
        let (spans, ids) = self.named(world, pos, len)?;
        let id = world.next_rec;
        world.next_rec += 1;
        self.pending.push(Rec {
            id,
            writer: self.writer,
            names: Vec::new(),
            ops: vec![Op::Mark {
                key: key.to_owned(),
                value: value.clone(),
                spans,
            }],
            ins: Vec::new(),
            del: Vec::new(),
            mark: Some(Marked {
                key: key.to_owned(),
                value,
                at: (pos, ids.len()),
                ids,
            }),
            sent: false,
        });
        self.snap(world)
    }

    pub(super) fn send(&mut self, world: &mut World, max: usize) -> Out<()> {
        let mut n = 0;
        let mut index = 0;
        while index < self.pending.len() {
            let Some(rec) = self.pending.get_mut(index) else {
                break;
            };
            if rec.sent {
                index += 1;
                continue;
            }
            if n >= max {
                break;
            }
            n += 1;
            if world.random.next() < world.refuse {
                self.pending.remove(index);
                self.seen = None;
                continue;
            }
            rec.sent = true;
            for op in &rec.ops {
                for span in op.spans() {
                    world.sent_deepest = world.sent_deepest.max(levels(&span.run));
                }
            }
            world.rows.push(rec.clone());
            index += 1;
        }
        self.snap(world)
    }

    pub(super) fn sync(&mut self, world: &mut World) -> Out<()> {
        self.head = world.field.head();
        self.router = world.field.router.clone();
        self.since = world.field.version;
        if self.index.is_none() {
            self.index = world.writers.get(&self.writer);
        }
        self.pending.retain(|rec| !world.folded.contains(&rec.id));
        self.seen = None;
        self.remint(world)?;
        self.snap(world)
    }

    /// Fix 3: every unsent record is minted again in the head's keys; a record in flight keeps
    /// the keys it was sent in.
    #[expect(
        clippy::too_many_lines,
        reason = "one record re-minted, its deletes, its insert, then its marks"
    )]
    fn remint(&mut self, world: &World) -> Out<()> {
        let maps = &world.field.maps;
        let mut esc = self.head.clone();
        let mut fresh = self.head.clone();
        let mut now: HashMap<(Run, i64), Span> = HashMap::new();
        let mut pending = std::mem::take(&mut self.pending);
        for rec in &mut pending {
            let translated = translate(maps, &rec.ops, self.since, self.index)?;
            if rec.sent {
                let Translated { dels, ins, marks } = translated;
                Translated {
                    dels: dels.clone(),
                    ins: ins.clone(),
                    marks: marks.clone(),
                }
                .apply(&mut esc, &self.router)?;
                Translated { dels, ins, marks }.apply(&mut fresh, &self.router)?;
                continue;
            }
            let Translated { dels, ins, marks } = translated;
            let through = |spans: &[Span]| {
                let mut out: Vec<Span> = Vec::new();
                for span in spans {
                    for k in 0..span.len {
                        let off = span.off + count(k);
                        let char = now
                            .get(&(Run::clone(&span.run), off))
                            .cloned()
                            .unwrap_or_else(|| Span {
                                run: Run::clone(&span.run),
                                off,
                                len: 1,
                            });
                        joined(&mut out, char);
                    }
                }
                out
            };
            for span in &dels {
                esc.strike(&self.router, span).map_err(fault)?;
            }
            let spans = through(&dels);
            for span in &spans {
                fresh.strike(&self.router, span).map_err(fault)?;
            }
            let mut ops = Vec::new();
            if !spans.is_empty() {
                ops.push(Op::Delete { spans });
            }
            let mut marked = Vec::new();
            for (key, value, spans) in &marks {
                for span in spans {
                    esc.paint(&self.router, span, key, value.as_ref())
                        .map_err(fault)?;
                }
                let spans = through(spans);
                for span in &spans {
                    fresh
                        .paint(&self.router, span, key, value.as_ref())
                        .map_err(fault)?;
                }
                marked.push(Op::Mark {
                    key: key.clone(),
                    value: value.clone(),
                    spans,
                });
            }
            if let Some(first) = ins.first() {
                let first_key = (Run::clone(&first.run), first.off);
                for seg in &ins {
                    esc.place(&self.router, seg.clone()).map_err(fault)?;
                }
                let at = esc
                    .text
                    .position(&self.router, &Key::char(&first_key.0, first_key.1))
                    .map_err(fault)?;
                let text: String = ins.iter().map(|seg| seg.text.as_str()).collect();
                let len = text.chars().count();
                let left = at.checked_sub(1).and_then(|at| fresh.text.at(at));
                let right = fresh.text.at(at);
                let made = mint(
                    left.as_ref().map(key_of).as_ref(),
                    right.as_ref().map(key_of).as_ref(),
                    len,
                    self.author(),
                    &mut self.chars,
                    &self.router,
                )
                .map_err(fault)?;
                fresh
                    .place(
                        &self.router,
                        Seg::new(Run::clone(&made.run), made.off, text.clone()),
                    )
                    .map_err(fault)?;
                let mut k = 0;
                for seg in &ins {
                    for j in 0..seg.len {
                        now.insert(
                            (Run::clone(&seg.run), seg.off + count(j)),
                            Span {
                                run: Run::clone(&made.run),
                                off: made.off + count(k),
                                len: 1,
                            },
                        );
                        k += 1;
                    }
                }
                ops.push(Op::Insert {
                    spans: vec![Span {
                        run: made.run,
                        off: made.off,
                        len,
                    }],
                    text,
                });
            }
            ops.extend(marked);
            rec.ops = ops;
        }
        self.pending = pending;
        if esc.text.render() != fresh.text.render() || section(&esc)? != section(&fresh)? {
            return Err("remint: the re-minted view differs from the translated one".to_owned());
        }
        Ok(())
    }
}

/// The mark oracle: each surviving char's value under each mark key is the last committed op
/// whose author saw that char, none when it cleared it.
pub(super) fn marks_against(world: &World, head: &Chunk) -> Out<Faults> {
    let mut oracle: HashMap<(u32, &str), Vec<u8>> = HashMap::new();
    let mut ever: HashSet<(u32, &str)> = HashSet::new();
    for rec in &world.applied {
        let Some(mark) = &rec.mark else {
            continue;
        };
        for id in &mark.ids {
            ever.insert((*id, mark.key.as_str()));
            match &mark.value {
                Some(value) => {
                    oracle.insert((*id, mark.key.as_str()), value.encode());
                }
                None => {
                    oracle.remove(&(*id, mark.key.as_str()));
                }
            }
        }
    }
    let ids: Vec<u32> = head.text.render().chars().map(char_id).collect();
    let mut store: HashMap<(u32, &str), Vec<u8>> = HashMap::new();
    for stretch in &head.marks.stretches {
        let start = usize::try_from(stretch.start).unwrap_or(usize::MAX);
        let len = usize::try_from(stretch.len).unwrap_or(0);
        let value = stretch.value.encode();
        for at in start..start + len {
            let id = ids.get(at).ok_or("a stretch past the head's chars")?;
            if store
                .insert((*id, stretch.key.as_str()), value.clone())
                .is_some()
            {
                return Err("two stretches of one mark key overlap".to_owned());
            }
        }
    }
    let alive: HashSet<u32> = ids.iter().copied().collect();
    let mut faults = Faults::default();
    for (key, want) in &oracle {
        if !alive.contains(&key.0) {
            continue;
        }
        faults.marked += 1;
        match store.get(key) {
            None => faults.lost += 1,
            Some(got) if got != want => faults.wrong += 1,
            Some(_) => {}
        }
    }
    for key in store.keys() {
        if oracle.contains_key(key) {
            continue;
        }
        if ever.contains(key) {
            faults.resurrected += 1;
        } else {
            faults.extra += 1;
        }
    }
    Ok(faults)
}

#[derive(Default)]
pub(super) struct Checked {
    pub(super) converged: bool,
    pub(super) dup: usize,
    pub(super) lost: usize,
    pub(super) extra: usize,
    pub(super) inversions: usize,
    pub(super) marks: Faults,
}

impl Checked {
    pub(super) const fn bad(&self) -> bool {
        !self.converged
            || self.dup > 0
            || self.lost > 0
            || self.extra > 0
            || self.inversions > 0
            || self.marks.bad()
    }
}

pub(super) fn check(world: &World, devices: &mut [Dev]) -> Out<Checked> {
    let head = world.field.head();
    let text = head.text.render();
    let mut pos: HashMap<u32, usize> = HashMap::new();
    let mut dup = 0;
    for (index, c) in text.chars().enumerate() {
        if pos.insert(char_id(c), index).is_some() {
            dup += 1;
        }
    }
    let mut expected: HashSet<u32> = world.seed_ids.iter().copied().collect();
    for rec in &world.applied {
        expected.extend(rec.ins.iter().copied());
    }
    for rec in &world.applied {
        for id in &rec.del {
            expected.remove(id);
        }
    }
    let lost = expected.iter().filter(|id| !pos.contains_key(id)).count();
    let extra = pos.keys().filter(|id| !expected.contains(id)).count();
    let mut inversions = 0;
    for snap in &world.snapshots {
        let mut prev = None;
        for c in snap.chars() {
            let Some(at) = pos.get(&char_id(c)) else {
                continue;
            };
            if prev.is_some_and(|prev| *at < prev) {
                inversions += 1;
            }
            prev = Some(*at);
        }
    }
    let marked = section(&head)?;
    let mut converged = true;
    for device in devices.iter_mut() {
        let view = device.view(world)?;
        converged &= view.text.render() == text && section(view)? == marked;
        converged &= device.pending.is_empty();
    }
    let mut marks = marks_against(world, &head)?;
    let at_end = marks.marked;
    marks.add(&world.at_folds);
    marks.marked = at_end;
    Ok(Checked {
        converged,
        dup,
        lost,
        extra,
        inversions,
        marks,
    })
}
