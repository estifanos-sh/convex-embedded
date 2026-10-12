//! The frames the encoder writes for a fixed set of histories, one line per field, each frame in
//! authored order as hex separated by spaces. Every operation kind, every root and nested container
//! kind, every canonical value kind and every witness form (no base, a group base, actors past
//! either) is authored through [`Author`] as the device authors it, and every varint the frame
//! carries (string and bytes lengths, array and object counts, scalar runs and their lengths,
//! witness changes and their counters) at the one-, two- and three-byte boundaries. `tool
//! contract` digests this output into the wire identity, so an encoder that writes other bytes
//! rotates it even when no signature moves.

use std::io::Write as _;
use std::process::ExitCode;
use std::sync::Arc;

use merge::protocol::{
    CanonicalValue, ContainerKind, MarkBoundaryAffinity, ObjectEntry, TextMarkAffinity,
};
use merge::token::PositionAffinity;
use merge::{
    decode_group, Author, AuthorHistory, ContainerId, Engine, GroupHeader, GroupPosition, NodeId,
};
use value::Hex;

const ACTORS: [[u8; 16]; 3] = [[0xaa; 16], [0x99; 16], [0x55; 16]];
const LINEAGE: [u8; 32] = [0x3c; 32];
const ROOT: Option<&ContainerId> = None;

type Failure = String;
type Sample = fn() -> Result<Field, Failure>;

struct Writer {
    engine: Engine,
    history: AuthorHistory,
    counter: u64,
    /// How many of the field's groups this writer has learned, in authored order.
    learned: usize,
}

/// One field authored by its writers, each learning the others' groups only when told to.
struct Field {
    root: ContainerKind,
    actors: Vec<[u8; 16]>,
    writers: Vec<Writer>,
    groups: Vec<merge::protocol::Group>,
    frames: Vec<Vec<u8>>,
    /// Whether the groups authored now are left out of the field's line: a chain that only
    /// carries a counter to a varint boundary.
    quiet: bool,
}

fn delta(decimal: &str) -> merge::integer::Integer {
    merge::integer::Integer::parse(decimal).unwrap_or_default()
}

fn failure(error: impl std::fmt::Debug) -> Failure {
    format!("{error:?}")
}

fn string(value: &str) -> CanonicalValue {
    CanonicalValue::String {
        value: value.to_owned(),
    }
}

fn integer(value: &str) -> CanonicalValue {
    CanonicalValue::Integer {
        value: value.to_owned(),
    }
}

fn float(bits: &str) -> CanonicalValue {
    CanonicalValue::Float {
        bits: bits.to_owned(),
    }
}

/// Every plain value kind, with the spellings a codec could write differently: a negative and an
/// out-of-int64 integer, the float specials, a non-ASCII string and an object key naming an
/// `Object.prototype` member.
fn values() -> Vec<(&'static str, CanonicalValue)> {
    vec![
        ("null", CanonicalValue::Null),
        ("true", CanonicalValue::Boolean { value: true }),
        ("false", CanonicalValue::Boolean { value: false }),
        ("string", string("é𝄞")),
        ("zero", integer("0")),
        ("negative", integer("-42")),
        ("wide", integer("18446744073709551617")),
        ("nan", float("7ff8000000000000")),
        ("negativeZero", float("8000000000000000")),
        ("infinity", float("fff0000000000000")),
        (
            "bytes",
            CanonicalValue::Bytes {
                base64: "AP8=".to_owned(),
            },
        ),
        (
            "array",
            CanonicalValue::Array {
                items: vec![CanonicalValue::Null, integer("1"), string("a")],
            },
        ),
        (
            "object",
            CanonicalValue::Object {
                entries: vec![
                    ObjectEntry {
                        key: "__proto__".to_owned(),
                        value: integer("1"),
                    },
                    ObjectEntry {
                        key: "nested".to_owned(),
                        value: CanonicalValue::Object {
                            entries: vec![ObjectEntry {
                                key: "a".to_owned(),
                                value: CanonicalValue::Boolean { value: false },
                            }],
                        },
                    },
                ],
            },
        ),
    ]
}

const fn affinity(start: MarkBoundaryAffinity, end: MarkBoundaryAffinity) -> TextMarkAffinity {
    TextMarkAffinity { start, end }
}

impl Field {
    fn new(root: ContainerKind) -> Self {
        Self::with(root, ACTORS.to_vec())
    }

    /// A field of `count` writers beside the first of [`ACTORS`].
    fn many(root: ContainerKind, count: u16) -> Self {
        let mut actors = vec![ACTORS[0]];
        for at in 1..count {
            let mut actor = [0x11; 16];
            actor[14..].copy_from_slice(&at.to_be_bytes());
            actors.push(actor);
        }
        Self::with(root, actors)
    }

    fn with(root: ContainerKind, actors: Vec<[u8; 16]>) -> Self {
        Self {
            root,
            writers: actors
                .iter()
                .map(|_| Writer {
                    engine: Engine::new(root, [0; 16]).scoped(LINEAGE),
                    history: AuthorHistory::from_groups([]),
                    counter: 0,
                    learned: 0,
                })
                .collect(),
            actors,
            groups: Vec::new(),
            frames: Vec::new(),
            quiet: false,
        }
    }

    /// Writer `who` learns every group authored so far. Each group's context precedes it, so
    /// learning in authored order never delivers a group before what it stands on.
    fn learn(&mut self, who: usize) {
        let writer = &mut self.writers[who];
        for group in &self.groups[writer.learned..] {
            writer.engine.deliver(group);
            for operation in &group.operations {
                writer.history.record(operation);
            }
        }
        writer.learned = self.groups.len();
    }

    /// Author one group as writer `who`, from what it has learned, and learn it.
    fn author<T>(
        &mut self,
        who: usize,
        edit: impl FnOnce(&mut Author) -> Result<T, merge::EncodeError>,
    ) -> Result<T, Failure> {
        let writer = &self.writers[who];
        let mut author = Author::new(
            GroupHeader {
                actor: self.actors[who],
                counter: writer.counter,
                context_root: writer.engine.context_root(),
                lineage: writer.engine.lineage(),
                witness: writer.engine.context_witness(&self.actors[who]),
            },
            self.root,
            Arc::new(writer.history.clone()),
        )
        .map_err(failure)?;
        let made = edit(&mut author).map_err(failure)?;
        let frame = author.finish().map_err(failure)?.frame().to_vec();
        self.groups.push(decode_group(&frame).map_err(failure)?);
        if !self.quiet {
            self.frames.push(frame);
        }
        self.writers[who].counter += 1;
        self.learn(who);
        Ok(made)
    }

    fn line(&self) -> String {
        self.frames
            .iter()
            .map(|frame| Hex::encode(frame))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn at(
    author: &mut Author,
    container: Option<&ContainerId>,
    parent: Option<&NodeId>,
    index: u64,
    affinity: PositionAffinity,
) -> Result<GroupPosition, merge::EncodeError> {
    author.position_capture(container, parent, index, affinity)
}

/// A map root publishing a container of every kind, edited by a concurrent writer, then by the
/// first again on a group base with and without actors past it.
fn nested() -> Result<Field, Failure> {
    let mut field = Field::new(ContainerKind::Map);
    let containers = field.author(0, |author| {
        for (key, value) in values() {
            author.map_assign(ROOT, key, value)?;
        }
        let mut containers = Vec::new();
        for (key, kind) in [
            ("cell", ContainerKind::Cell),
            ("count", ContainerKind::Count),
            ("set", ContainerKind::Set),
            ("map", ContainerKind::Map),
            ("sequence", ContainerKind::Sequence),
            ("text", ContainerKind::Text),
            ("tree", ContainerKind::Tree),
        ] {
            let id = author.container_create(kind)?;
            let value = author.container_value(&id)?;
            author.map_assign(ROOT, key, value)?;
            containers.push(id);
        }
        Ok(containers)
    })?;
    let [cell, count, set, map, sequence, text, tree] = containers[..] else {
        return Err("seven containers were created".to_owned());
    };
    field.learn(1);
    let (elements, scalars, nodes) = field.author(1, |author| {
        author.cell_assign(Some(&cell), string("cell"))?;
        author.count_add(Some(&count), delta("5"))?;
        author.count_add(Some(&count), delta("-7"))?;
        author.set_add(Some(&set), integer("1"))?;
        author.set_add(Some(&set), string("member"))?;
        author.map_assign(Some(&map), "inner", CanonicalValue::Null)?;
        let inner = author.container_create(ContainerKind::Text)?;
        let value = author.container_value(&inner)?;
        author.map_assign(Some(&map), "text", value)?;
        let start = at(author, Some(&inner), None, 0, PositionAffinity::Left)?;
        author.text_insert_at(Some(&inner), &start, "inner")?;
        let start = at(author, Some(&sequence), None, 0, PositionAffinity::Left)?;
        let first = author.sequence_insert_at(Some(&sequence), &start, integer("1"))?;
        let next = at(author, Some(&sequence), None, 1, PositionAffinity::Left)?;
        let second = author.sequence_insert_at(Some(&sequence), &next, integer("2"))?;
        let start = at(author, Some(&text), None, 0, PositionAffinity::Left)?;
        let inserted = author.text_insert_at(Some(&text), &start, "hello")?;
        let start = at(author, Some(&tree), None, 0, PositionAffinity::Left)?;
        let parent = author.tree_insert_at(Some(&tree), &start, string("parent"))?;
        let under = at(
            author,
            Some(&tree),
            Some(&parent),
            0,
            PositionAffinity::Left,
        )?;
        let child = author.tree_insert_at(Some(&tree), &under, string("child"))?;
        author.map_retract(ROOT, "null")?;
        Ok(((first, second), inserted.scalars, (parent, child)))
    })?;
    field.author(0, |author| {
        author.map_assign(ROOT, "string", string("again"))
    })?;
    field.learn(0);
    field.author(0, |author| {
        author.set_retract(Some(&set), integer("1"))?;
        let end = at(author, Some(&sequence), None, 2, PositionAffinity::Left)?;
        author.sequence_move_at(Some(&sequence), &elements.0, &end)?;
        author.sequence_retract(Some(&sequence), &elements.1)?;
        author.text_mark_assign(
            Some(&text),
            &scalars[1..4],
            "bold",
            CanonicalValue::Boolean { value: true },
            affinity(MarkBoundaryAffinity::Fixed, MarkBoundaryAffinity::Expand),
        )?;
        author.text_mark_retract(
            Some(&text),
            &scalars[2..3],
            "bold",
            affinity(MarkBoundaryAffinity::Expand, MarkBoundaryAffinity::Fixed),
        )?;
        author.text_retract(Some(&text), &scalars[0..1])?;
        let top = at(author, Some(&tree), None, 1, PositionAffinity::Left)?;
        author.tree_move_at(Some(&tree), &nodes.1, &top)?;
        author.tree_retract(Some(&tree), &nodes.0)
    })?;
    Ok(field)
}

fn cell() -> Result<Field, Failure> {
    let mut field = Field::new(ContainerKind::Cell);
    for (who, (_, value)) in values().into_iter().enumerate() {
        field.learn(who % ACTORS.len());
        field.author(who % ACTORS.len(), |author| author.cell_assign(ROOT, value))?;
    }
    Ok(field)
}

fn count() -> Result<Field, Failure> {
    let mut field = Field::new(ContainerKind::Count);
    field.author(0, |author| author.count_add(ROOT, delta("1")))?;
    field.author(1, |author| {
        author.count_add(ROOT, delta("-18446744073709551617"))
    })?;
    field.learn(2);
    field.author(2, |author| author.count_add(ROOT, delta("3")))?;
    Ok(field)
}

fn set() -> Result<Field, Failure> {
    let mut field = Field::new(ContainerKind::Set);
    field.author(0, |author| {
        for (_, value) in values() {
            author.set_add(ROOT, value)?;
        }
        Ok(())
    })?;
    field.learn(1);
    field.author(1, |author| author.set_retract(ROOT, CanonicalValue::Null))?;
    Ok(field)
}

fn sequence() -> Result<Field, Failure> {
    let mut field = Field::new(ContainerKind::Sequence);
    let elements = field.author(0, |author| {
        let mut elements = Vec::new();
        for (index, item) in (0_u64..).zip(["a", "b", "c"]) {
            let position = at(author, ROOT, None, index, PositionAffinity::Left)?;
            elements.push(author.sequence_insert_at(ROOT, &position, string(item))?);
        }
        Ok(elements)
    })?;
    field.learn(1);
    field.author(1, |author| {
        let start = at(author, ROOT, None, 0, PositionAffinity::Right)?;
        author.sequence_move_at(ROOT, &elements[2], &start)
    })?;
    field.author(0, |author| author.sequence_retract(ROOT, &elements[1]))?;
    Ok(field)
}

fn text() -> Result<Field, Failure> {
    let mut field = Field::new(ContainerKind::Text);
    let scalars = field.author(0, |author| {
        let start = at(author, ROOT, None, 0, PositionAffinity::Left)?;
        Ok(author.text_insert_at(ROOT, &start, "héllo wörld")?.scalars)
    })?;
    field.learn(1);
    field.learn(2);
    field.author(1, |author| {
        let end = at(author, ROOT, None, 11, PositionAffinity::Left)?;
        author.text_insert_at(ROOT, &end, "!")?;
        author.text_mark_assign(
            ROOT,
            &scalars[0..5],
            "link",
            string("https://convex.dev"),
            affinity(MarkBoundaryAffinity::Fixed, MarkBoundaryAffinity::Fixed),
        )
    })?;
    field.author(2, |author| {
        let start = at(author, ROOT, None, 0, PositionAffinity::Left)?;
        author.text_insert_at(ROOT, &start, ">")?;
        author.text_mark_assign(
            ROOT,
            &scalars[6..11],
            "bold",
            CanonicalValue::Boolean { value: true },
            affinity(MarkBoundaryAffinity::Expand, MarkBoundaryAffinity::Expand),
        )
    })?;
    field.learn(1);
    field.author(1, |author| {
        author.text_mark_retract(
            ROOT,
            &scalars[0..5],
            "link",
            affinity(MarkBoundaryAffinity::Fixed, MarkBoundaryAffinity::Fixed),
        )?;
        author.text_retract(ROOT, &scalars[5..6])
    })?;
    Ok(field)
}

fn tree() -> Result<Field, Failure> {
    let mut field = Field::new(ContainerKind::Tree);
    let (first, second, child) = field.author(0, |author| {
        let start = at(author, ROOT, None, 0, PositionAffinity::Left)?;
        let first = author.tree_insert_at(ROOT, &start, string("first"))?;
        let next = at(author, ROOT, None, 1, PositionAffinity::Left)?;
        let second = author.tree_insert_at(ROOT, &next, string("second"))?;
        let under = at(author, ROOT, Some(&first), 0, PositionAffinity::Left)?;
        let child = author.tree_insert_at(ROOT, &under, integer("3"))?;
        Ok((first, second, child))
    })?;
    field.learn(1);
    field.author(1, |author| {
        let under = at(author, ROOT, Some(&second), 0, PositionAffinity::Left)?;
        author.tree_move_at(ROOT, &child, &under)
    })?;
    field.learn(2);
    field.author(2, |author| author.tree_retract(ROOT, &first))?;
    Ok(field)
}

/// The lengths at each varint width's edges: one byte through 127, two from 128, three from
/// 16,384, and four past 2,097,151.
const LENGTHS: [usize; 4] = [127, 128, 16_384, 1 << 21];

/// Strings and bytes of every boundary length, and arrays and objects of each boundary count up
/// to the most a frame holds (8,192 items, 1,024 entries).
fn lengths() -> Result<Field, Failure> {
    let mut field = Field::new(ContainerKind::Cell);
    for length in LENGTHS {
        field.author(0, |author| {
            author.cell_assign(ROOT, string(&"a".repeat(length)))
        })?;
        let bytes = {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD.encode(vec![0x5a; length])
        };
        field.author(0, |author| {
            author.cell_assign(ROOT, CanonicalValue::Bytes { base64: bytes })
        })?;
    }
    for count in [127, 128, 8_192] {
        field.author(0, |author| {
            author.cell_assign(
                ROOT,
                CanonicalValue::Array {
                    items: vec![CanonicalValue::Null; count],
                },
            )
        })?;
    }
    for count in [127, 128, 1_024] {
        field.author(0, |author| {
            author.cell_assign(
                ROOT,
                CanonicalValue::Object {
                    entries: (0..count)
                        .map(|at| ObjectEntry {
                            key: format!("k{at:05}"),
                            value: CanonicalValue::Null,
                        })
                        .collect(),
                },
            )
        })?;
    }
    Ok(field)
}

/// Map keys of every boundary length.
fn keys() -> Result<Field, Failure> {
    let mut field = Field::new(ContainerKind::Map);
    field.author(0, |author| {
        for length in &LENGTHS[..3] {
            author.map_assign(ROOT, "k".repeat(*length), CanonicalValue::Null)?;
        }
        Ok(())
    })?;
    Ok(field)
}

/// Inserts as long as one insert may be, and retractions and a mark whose scalar runs, and the
/// runs' lengths, cross each boundary up to the 65,536 scalars one operation covers. A run is one
/// insertion's, so a retraction spans that many one-scalar inserts to name that many runs.
fn runs() -> Result<Field, Failure> {
    let mut field = Field::new(ContainerKind::Text);
    let held = field.author(0, |author| {
        let start = at(author, ROOT, None, 0, PositionAffinity::Left)?;
        Ok(author
            .text_insert_at(ROOT, &start, "a".repeat(value::Limits::INSERTION_SCALARS))?
            .scalars)
    })?;
    let marked = field.author(0, |author| {
        let start = at(author, ROOT, None, 0, PositionAffinity::Left)?;
        Ok(author
            .text_insert_at(ROOT, &start, "b".repeat(value::Limits::INSERTION_SCALARS))?
            .scalars)
    })?;
    for range in [0..127, 127..255, 256..16_640] {
        field.author(0, |author| author.text_retract(ROOT, &held[range]))?;
    }
    field.author(0, |author| {
        author.text_mark_assign(
            ROOT,
            &marked,
            "k".repeat(128),
            CanonicalValue::Boolean { value: true },
            affinity(MarkBoundaryAffinity::Fixed, MarkBoundaryAffinity::Fixed),
        )
    })?;
    let counts = [127, 128, 16_384];
    let mut singles = Vec::new();
    while singles.len() < counts.iter().sum() {
        singles.extend(field.author(0, |author| {
            let mut made = Vec::with_capacity(value::Limits::GROUP_COMMANDS);
            for _ in 0..value::Limits::GROUP_COMMANDS {
                let start = at(author, ROOT, None, 0, PositionAffinity::Left)?;
                made.extend(author.text_insert_at(ROOT, &start, "c")?.scalars);
            }
            Ok(made)
        })?);
    }
    // Each insert lands before the last, so document order is the reverse of authored order.
    singles.reverse();
    let mut from = 0;
    for count in counts {
        field.author(0, |author| {
            author.text_retract(ROOT, &singles[from..from + count])
        })?;
        from += count;
    }
    Ok(field)
}

/// Witnesses naming 127 and then 128 actors past their base.
fn witnesses() -> Result<Field, Failure> {
    let mut field = Field::many(ContainerKind::Count, 1 + 127 + 128);
    field.author(0, |author| author.count_add(ROOT, delta("1")))?;
    for round in [1..128, 128..256] {
        for who in round {
            field.author(who, |author| author.count_add(ROOT, delta("1")))?;
        }
        field.learn(0);
        field.author(0, |author| author.count_add(ROOT, delta("1")))?;
    }
    Ok(field)
}

/// A witness naming an actor through each boundary counter, past a chain of that actor's groups
/// the line leaves out.
fn counters() -> Result<Field, Failure> {
    let mut field = Field::new(ContainerKind::Count);
    field.author(0, |author| author.count_add(ROOT, delta("1")))?;
    for through in [127_u64, 128, 16_383, 16_384] {
        field.quiet = true;
        while field.writers[1].counter < through {
            field.author(1, |author| author.count_add(ROOT, delta("1")))?;
        }
        field.quiet = false;
        field.author(1, |author| author.count_add(ROOT, delta("1")))?;
        field.learn(0);
        field.author(0, |author| author.count_add(ROOT, delta("1")))?;
    }
    Ok(field)
}

fn frames() -> Result<String, Failure> {
    let mut out = String::new();
    let fields: [(&str, Sample); 12] = [
        ("nested", nested),
        ("cell", cell),
        ("count", count),
        ("set", set),
        ("sequence", sequence),
        ("text", text),
        ("tree", tree),
        ("lengths", lengths),
        ("keys", keys),
        ("runs", runs),
        ("witnesses", witnesses),
        ("counters", counters),
    ];
    for (name, author) in fields {
        let field = author().map_err(|error| format!("{name}: {error}"))?;
        out.push_str(&field.line());
        out.push('\n');
    }
    Ok(out)
}

fn main() -> ExitCode {
    match frames() {
        Ok(text) if std::io::stdout().lock().write_all(text.as_bytes()).is_ok() => {
            ExitCode::SUCCESS
        }
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("the wire samples could not be authored: {error}");
            ExitCode::FAILURE
        }
    }
}
