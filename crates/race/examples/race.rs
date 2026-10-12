//! The native merge trace race: `race <report.json> <trace.json>...` replays each editing trace
//! (`josephg/editing-traces`' sequential format, decompressed) through each engine, one
//! transaction per patch, and writes one row per engine and trace.
//!
//! A row reads: `applyMs`, the replay applying each patch locally as its own transaction;
//! `updateMs` and `updateBytes`, a second replay that also encodes each transaction's update, the
//! bytes a peer is sent for it; `residentBytes`, the heap the document holds once the first
//! replay ends, counted by the allocator; `saveMs` and `saveBytes`, encoding the whole document;
//! and `loadMs`, decoding that save into a fresh document and reading its text. Ours authors a
//! group's frame as it applies, so its one replay is both. Every replay and load is checked
//! against the trace's final text.
//!
//! A concurrent trace (Eg-walker's `kind: "concurrent"` format) is replayed by the walker alone:
//! each transaction sequenced against the head as the deployment sequences a record, then the
//! field loaded from its log, the two checked to converge.

use std::fs;
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use serde_json::{json, Value as Json};

#[global_allocator]
static HEAP: heap::Heap = heap::Heap::new();

type Failure = String;

struct Patch {
    index: usize,
    remove: usize,
    insert: String,
}

struct Trace {
    name: String,
    patches: Vec<Patch>,
    end: String,
}

impl Trace {
    fn open(path: &str) -> Result<Self, Failure> {
        let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
        let loaded: Json =
            serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
        let malformed = || format!("{path}: not an editing trace");
        let mut patches = Vec::new();
        for txn in loaded["txns"].as_array().ok_or_else(malformed)? {
            for patch in txn["patches"].as_array().ok_or_else(malformed)? {
                let number = |at: usize| {
                    patch[at]
                        .as_u64()
                        .and_then(|value| usize::try_from(value).ok())
                        .ok_or_else(malformed)
                };
                patches.push(Patch {
                    index: number(0)?,
                    remove: number(1)?,
                    insert: patch[2].as_str().ok_or_else(malformed)?.to_owned(),
                });
            }
        }
        let name = std::path::Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .map_or_else(
                || path.to_owned(),
                |name| name.trim_end_matches(".json").to_owned(),
            );
        Ok(Self {
            name,
            patches,
            end: loaded["endContent"]
                .as_str()
                .ok_or_else(malformed)?
                .to_owned(),
        })
    }
}

/// One engine as the race drives it.
trait Subject: Sized {
    const NAME: &'static str;
    /// Whether applying a patch already encodes its update, so one replay measures both.
    const ENCODES: bool = false;
    fn new() -> Self;
    fn apply(&mut self, patch: &Patch);
    /// Apply `patch` and answer the bytes of its transaction's update.
    fn update(&mut self, patch: &Patch) -> usize;
    fn save(&self) -> Vec<u8>;
    fn load(saved: &[u8]) -> Self;
    fn text(&self) -> String;
    /// What the subject keeps resident apart from a log a device holds in its store, for an
    /// engine that reads its log through a source.
    fn resident(&self) -> Option<Resident> {
        None
    }
}

/// A walker field's heap, its event source counted apart: `live` and `peak` are the branch and
/// its replay, what a device keeps resident; `source` is the log, which a device keeps in its
/// store.
#[derive(Clone, Copy, Debug, Default)]
struct Resident {
    live: i64,
    peak: u64,
    source: i64,
}

/// A walker's field: its log, the branch merges keep, and the heap each holds.
struct Field {
    log: sequence::Log<char>,
    branch: sequence::Branch<jumprope::JumpRope>,
    resident: Resident,
}

impl Field {
    fn new(content: jumprope::JumpRope) -> Self {
        Self {
            log: sequence::Log::new(),
            branch: sequence::Branch::new(content, Vec::new()),
            resident: Resident::default(),
        }
    }

    /// Append the edit `edit` builds on `parents`; answers its last event.
    fn push(
        &mut self,
        parents: &[sequence::Lv],
        edit: impl FnOnce() -> sequence::Event<char>,
    ) -> sequence::Lv {
        let (usage, last) = HEAP.measure(|| {
            let edit = edit();
            let len = edit.len();
            self.log.push(parents, edit) + len - 1
        });
        self.resident.source += usage.live;
        last
    }

    fn merge(&mut self, version: &[sequence::Lv]) {
        let (usage, ()) = HEAP.measure(|| {
            self.branch.merge(&self.log, version);
        });
        let resident = &mut self.resident;
        resident.peak = resident
            .peak
            .max(u64::try_from(resident.live).unwrap_or(0) + usage.peak);
        resident.live += usage.live;
    }
}

struct Ours(race::Ours);

impl Subject for Ours {
    const NAME: &'static str = "ours";
    const ENCODES: bool = true;

    fn new() -> Self {
        Self(race::Ours::new())
    }

    fn apply(&mut self, patch: &Patch) {
        self.update(patch);
    }

    fn update(&mut self, patch: &Patch) -> usize {
        match self.0.apply(patch.index, patch.remove, &patch.insert) {
            Ok(bytes) => bytes,
            Err(error) => panic!("ours refused a patch: {error}"),
        }
    }

    fn save(&self) -> Vec<u8> {
        self.0.save()
    }

    fn load(saved: &[u8]) -> Self {
        match race::Ours::load(saved) {
            Ok(ours) => Self(ours),
            Err(error) => panic!("ours refused its save: {error}"),
        }
    }

    fn text(&self) -> String {
        self.0.text()
    }
}

struct Diamond {
    document: diamond_types::list::ListCRDT,
    agent: diamond_types::AgentId,
}

impl Subject for Diamond {
    const NAME: &'static str = "diamond-types";

    fn new() -> Self {
        let mut document = diamond_types::list::ListCRDT::new();
        let agent = document.get_or_create_agent_id("race");
        Self { document, agent }
    }

    fn apply(&mut self, patch: &Patch) {
        if patch.remove > 0 {
            self.document
                .delete_without_content(self.agent, patch.index..patch.index + patch.remove);
        }
        if !patch.insert.is_empty() {
            self.document.insert(self.agent, patch.index, &patch.insert);
        }
    }

    fn update(&mut self, patch: &Patch) -> usize {
        let before = self.document.oplog.local_version();
        self.apply(patch);
        self.document
            .oplog
            .encode_from(diamond_types::list::encoding::ENCODE_PATCH, &before)
            .len()
    }

    fn save(&self) -> Vec<u8> {
        self.document
            .oplog
            .encode(diamond_types::list::encoding::ENCODE_FULL)
    }

    fn load(saved: &[u8]) -> Self {
        let mut document = match diamond_types::list::ListCRDT::load_from(saved) {
            Ok(document) => document,
            Err(error) => panic!("diamond-types refused its save: {error:?}"),
        };
        let agent = document.get_or_create_agent_id("race");
        Self { document, agent }
    }

    fn text(&self) -> String {
        self.document.branch.content().to_string()
    }
}

struct Loro {
    document: loro::LoroDoc,
    text: loro::LoroText,
    sent: Arc<AtomicUsize>,
    subscription: Option<loro::Subscription>,
}

impl Loro {
    fn of(document: loro::LoroDoc) -> Self {
        let text = document.get_text("text");
        Self {
            document,
            text,
            sent: Arc::new(AtomicUsize::new(0)),
            subscription: None,
        }
    }
}

impl Subject for Loro {
    const NAME: &'static str = "loro";

    fn new() -> Self {
        Self::of(loro::LoroDoc::new())
    }

    fn apply(&mut self, patch: &Patch) {
        if patch.remove > 0 {
            if let Err(error) = self.text.delete(patch.index, patch.remove) {
                panic!("loro refused a deletion: {error}");
            }
        }
        if !patch.insert.is_empty() {
            if let Err(error) = self.text.insert(patch.index, &patch.insert) {
                panic!("loro refused an insertion: {error}");
            }
        }
        self.document.commit();
    }

    fn update(&mut self, patch: &Patch) -> usize {
        if self.subscription.is_none() {
            let sent = Arc::clone(&self.sent);
            self.subscription = Some(self.document.subscribe_local_update(Box::new(
                move |update| {
                    sent.store(update.len(), Ordering::Relaxed);
                    true
                },
            )));
        }
        self.apply(patch);
        self.sent.swap(0, Ordering::Relaxed)
    }

    fn save(&self) -> Vec<u8> {
        match self.document.export(loro::ExportMode::Snapshot) {
            Ok(saved) => saved,
            Err(error) => panic!("loro refused to save: {error}"),
        }
    }

    fn load(saved: &[u8]) -> Self {
        match loro::LoroDoc::from_snapshot(saved) {
            Ok(document) => Self::of(document),
            Err(error) => panic!("loro refused its save: {error}"),
        }
    }

    fn text(&self) -> String {
        self.text.to_string()
    }
}

struct Automerge {
    document: automerge::AutoCommit,
    text: automerge::ObjId,
}

impl Subject for Automerge {
    const NAME: &'static str = "automerge";

    fn new() -> Self {
        use automerge::transaction::Transactable as _;
        let mut document = automerge::AutoCommit::new();
        let text = match document.put_object(automerge::ROOT, "text", automerge::ObjType::Text) {
            Ok(text) => text,
            Err(error) => panic!("automerge refused its text: {error}"),
        };
        document.commit();
        Self { document, text }
    }

    fn apply(&mut self, patch: &Patch) {
        use automerge::transaction::Transactable as _;
        let remove = isize::try_from(patch.remove).unwrap_or(isize::MAX);
        if let Err(error) =
            self.document
                .splice_text(&self.text, patch.index, remove, &patch.insert)
        {
            panic!("automerge refused a patch: {error}");
        }
        self.document.commit();
    }

    fn update(&mut self, patch: &Patch) -> usize {
        self.apply(patch);
        self.document.save_incremental().len()
    }

    fn save(&self) -> Vec<u8> {
        self.document.clone().save()
    }

    fn load(saved: &[u8]) -> Self {
        use automerge::ReadDoc as _;
        let document = match automerge::AutoCommit::load(saved) {
            Ok(document) => document,
            Err(error) => panic!("automerge refused its save: {error}"),
        };
        let Ok(Some((_, text))) = document.get(automerge::ROOT, "text") else {
            panic!("automerge's save holds no text");
        };
        Self { document, text }
    }

    fn text(&self) -> String {
        use automerge::ReadDoc as _;
        self.document.text(&self.text).unwrap_or_default()
    }
}

struct Yrs {
    document: yrs::Doc,
    text: yrs::TextRef,
}

impl Yrs {
    fn of(document: yrs::Doc) -> Self {
        let text = document.get_or_insert_text("text");
        Self { document, text }
    }

    /// UTF-16 offsets, as Yjs counts them; the traces raced hold no scalar outside the basic
    /// plane, so they count what the traces' code point offsets count.
    fn document() -> yrs::Doc {
        yrs::Doc::with_options(yrs::Options {
            offset_kind: yrs::OffsetKind::Utf16,
            ..yrs::Options::default()
        })
    }

    fn edit(&self, patch: &Patch) -> yrs::TransactionMut<'_> {
        use yrs::Text as _;
        let mut txn = yrs::Transact::transact_mut(&self.document);
        let at = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
        if patch.remove > 0 {
            self.text
                .remove_range(&mut txn, at(patch.index), at(patch.remove));
        }
        if !patch.insert.is_empty() {
            self.text.insert(&mut txn, at(patch.index), &patch.insert);
        }
        txn
    }
}

impl Subject for Yrs {
    const NAME: &'static str = "yrs";

    fn new() -> Self {
        Self::of(Self::document())
    }

    fn apply(&mut self, patch: &Patch) {
        self.edit(patch).commit();
    }

    fn update(&mut self, patch: &Patch) -> usize {
        let mut txn = self.edit(patch);
        let bytes = txn.encode_update_v1().len();
        txn.commit();
        bytes
    }

    fn save(&self) -> Vec<u8> {
        use yrs::ReadTxn as _;
        yrs::Transact::transact(&self.document)
            .encode_state_as_update_v1(&yrs::StateVector::default())
    }

    fn load(saved: &[u8]) -> Self {
        use yrs::updates::decoder::Decode as _;
        let yrs = Self::of(Self::document());
        let update = match yrs::Update::decode_v1(saved) {
            Ok(update) => update,
            Err(error) => panic!("yrs refused its save: {error}"),
        };
        if let Err(error) = yrs::Transact::transact_mut(&yrs.document).apply_update(update) {
            panic!("yrs refused its save: {error}");
        }
        yrs
    }

    fn text(&self) -> String {
        use yrs::GetString as _;
        self.text
            .get_string(&yrs::Transact::transact(&self.document))
    }
}

/// The sequenced protocol's device (`arch/protocol.md` v2): a field's value is a rope, an edit is
/// a rope edit, and a mutation's outgoing update is its whole push record. The record raced is the
/// one an app mutation naming its edit sends (`{ id, at, remove, text }`); `Sequenced::detail`
/// measures the rest of the protocol a row reports apart.
struct Sequenced {
    value: jumprope::JumpRope,
    seq: u64,
    out: Vec<u8>,
}

/// The id of the row a record's field belongs to, as Convex spells one.
const ROW_ID: &str = "k57a1q2w3e4r5t6y7u8i9o0p1a2s3d4f";

fn varint(value: u64, out: &mut Vec<u8>) {
    value::Writer::varint(out, value);
}

fn length(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

fn key(name: &str, out: &mut Vec<u8>) {
    varint(length(name.len()), out);
    out.extend_from_slice(name.as_bytes());
}

fn string(text: &str, out: &mut Vec<u8>) {
    out.push(0x03);
    varint(length(text.len()), out);
    out.extend_from_slice(text.as_bytes());
}

fn number(value: usize, out: &mut Vec<u8>) {
    out.push(0x05);
    #[expect(
        clippy::cast_precision_loss,
        reason = "a trace position fits an f64 exactly"
    )]
    out.extend_from_slice(&(value as f64).to_bits().to_be_bytes());
}

impl Sequenced {
    /// A record's protocol header (§3.1): counter and time deltas, the runtime digest, the field
    /// it wrote (table, the row as the path of its id in the arguments, field) and its base. The
    /// base needs no capability here: the deployment knows the replica holds every entry it
    /// settled, and in a one-author trace those are all of them.
    fn header(seq: u64, out: &mut Vec<u8>) {
        varint(1, out);
        varint(120, out);
        out.extend_from_slice(&[0; 8]);
        varint(0, out);
        varint(1, out);
        varint(0, out);
        varint(seq, out);
    }

    /// `{ at, id, remove, text }` in the binding's value encoding, keys in order.
    fn positional(patch: &Patch, out: &mut Vec<u8>) {
        out.push(0x09);
        varint(4, out);
        key("at", out);
        number(patch.index, out);
        key("id", out);
        string(ROW_ID, out);
        key("remove", out);
        number(patch.remove, out);
        key("text", out);
        string(&patch.insert, out);
    }

    /// The entry a reader applies (§3.3): replica index, counter delta, base delta, then the op.
    fn entry(patch: &Patch, out: &mut Vec<u8>) {
        varint(0, out);
        varint(1, out);
        varint(0, out);
        let inserted = patch.insert.chars().count();
        varint(
            value::Writer::zigzag(i64::try_from(patch.index).unwrap_or(i64::MAX)),
            out,
        );
        varint((length(patch.remove) << 1) | u64::from(inserted > 0), out);
        if inserted > 0 {
            varint(length(patch.insert.len()), out);
            out.extend_from_slice(patch.insert.as_bytes());
        }
    }

    fn edit(&mut self, patch: &Patch) {
        if patch.remove > 0 {
            self.value.remove(patch.index..patch.index + patch.remove);
        }
        if !patch.insert.is_empty() {
            self.value.insert(patch.index, &patch.insert);
        }
        self.seq += 1;
    }

    /// Every measure the row reports beside the race's own: the protocol header, app arguments
    /// for a mutation naming its edit and for one writing the whole value (raw, and as a delta
    /// against the field's base, which only an app-level delta API could send), the feed entry,
    /// the pending record a device persists offline, the heap of the value with every edit still
    /// pending, the whole-value compare Convex's API forces (trimming the written value against
    /// its base), and the keystroke end to end.
    fn detail(trace: &Trace) -> Json {
        let mut header = 0;
        let mut positional = 0;
        let mut whole = 0;
        let mut delta = 0;
        let mut entries = 0;
        let mut pending = 0;
        let mut out = Vec::new();
        let (offline, held) = HEAP.measure(|| {
            let mut value = jumprope::JumpRope::new();
            let mut queue: Vec<(u32, u32, Box<str>)> = Vec::new();
            for patch in &trace.patches {
                if patch.remove > 0 {
                    value.remove(patch.index..patch.index + patch.remove);
                }
                if !patch.insert.is_empty() {
                    value.insert(patch.index, &patch.insert);
                }
                let at = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
                queue.push((
                    at(patch.index),
                    at(patch.remove),
                    patch.insert.as_str().into(),
                ));
            }
            (value, queue)
        });
        drop(held);
        let mut base = String::new();
        let mut compare = 0.0;
        for (seq, patch) in (1..).zip(&trace.patches) {
            out.clear();
            Self::header(seq, &mut out);
            header += out.len();
            let before = out.len();
            Self::positional(patch, &mut out);
            positional += out.len() - before;
            let record = out.len();
            out.clear();
            Self::entry(patch, &mut out);
            entries += out.len();
            pending += record + out.len();
            let start = base
                .char_indices()
                .nth(patch.index)
                .map_or(base.len(), |(at, _)| at);
            let end = base[start..]
                .char_indices()
                .nth(patch.remove)
                .map_or(base.len(), |(at, _)| start + at);
            let mut written = String::with_capacity(base.len() + patch.insert.len());
            written.push_str(&base[..start]);
            written.push_str(&patch.insert);
            written.push_str(&base[end..]);
            let started = Instant::now();
            let (prefix, suffix) = trimmed(base.as_bytes(), written.as_bytes());
            compare += milliseconds(started);
            out.clear();
            out.push(0x09);
            varint(2, &mut out);
            key("body", &mut out);
            string(&written, &mut out);
            key("id", &mut out);
            string(ROW_ID, &mut out);
            whole += out.len();
            let literal = &written.as_bytes()[prefix..written.len() - suffix];
            out.clear();
            out.push(0x09);
            varint(2, &mut out);
            key("body", &mut out);
            out.push(0x0a);
            varint(length(prefix), &mut out);
            varint(length(suffix), &mut out);
            varint(length(literal.len()), &mut out);
            out.extend_from_slice(literal);
            key("id", &mut out);
            string(ROW_ID, &mut out);
            delta += out.len();
            base = written;
        }
        let end_to_end = Self::end_to_end(trace);
        json!({
            "headerBytes": header,
            "positionalArgsBytes": positional,
            "wholeArgsBytes": whole,
            "deltaArgsBytes": delta,
            "entryBytes": entries,
            "pendingBytes": pending,
            "offlineResidentBytes": offline.live,
            "compareMs": compare,
            "endToEndMs": end_to_end,
        })
    }
    /// A keystroke as the device runs it, every step but the handler's own building of the
    /// written value: the whole-value compare against the base, the operation the window yields,
    /// the rope edit, the record and its operation encoded as the pending record, and that record
    /// committed to the store's engine with the maintenance share each commit calls for.
    fn end_to_end(trace: &Trace) -> f64 {
        let engine = match lsm::Engine::open(Arc::new(lsm::MemoryIo::new()), "race") {
            Ok(engine) => engine,
            Err(error) => panic!("the store engine refused to open: {error:?}"),
        };
        let mut value = jumprope::JumpRope::new();
        let mut base = String::new();
        let mut out = Vec::with_capacity(256);
        let mut elapsed = 0.0;
        for (seq, patch) in (1..).zip(&trace.patches) {
            let start = base
                .char_indices()
                .nth(patch.index)
                .map_or(base.len(), |(at, _)| at);
            let end = base[start..]
                .char_indices()
                .nth(patch.remove)
                .map_or(base.len(), |(at, _)| start + at);
            let mut written = String::with_capacity(base.len() + patch.insert.len());
            written.push_str(&base[..start]);
            written.push_str(&patch.insert);
            written.push_str(&base[end..]);
            let started = Instant::now();
            let (prefix, suffix) = trimmed(base.as_bytes(), written.as_bytes());
            let removed = base.len() - prefix - suffix;
            let inserted = &written.as_bytes()[prefix..written.len() - suffix];
            std::hint::black_box((removed, inserted));
            if patch.remove > 0 {
                value.remove(patch.index..patch.index + patch.remove);
            }
            if !patch.insert.is_empty() {
                value.insert(patch.index, &patch.insert);
            }
            out.clear();
            Self::header(seq, &mut out);
            Self::positional(patch, &mut out);
            Self::entry(patch, &mut out);
            let mut batch = lsm::Batch::new();
            batch.write(seq.to_be_bytes().to_vec(), out.clone());
            if let Err(error) = engine.commit(batch, false) {
                panic!("the store engine refused a commit: {error:?}");
            }
            let maintenance = engine.maintenance();
            match maintenance.wake(lsm::Wake::Commit) {
                Ok(lsm::Next::Step { budget }) => {
                    if let Err(error) = maintenance.step(budget) {
                        panic!("the store engine refused a step: {error:?}");
                    }
                }
                Ok(lsm::Next::None) => {}
                Err(error) => panic!("the store engine refused a wake: {error:?}"),
            }
            elapsed += milliseconds(started);
            base = written;
        }
        std::hint::black_box(&value);
        elapsed
    }
}

/// The common prefix and suffix of `base` and `written`, compared a 64-byte block at a time.
fn trimmed(base: &[u8], written: &[u8]) -> (usize, usize) {
    let shorter = base.len().min(written.len());
    let mut prefix = 0;
    while prefix + 64 <= shorter && base[prefix..prefix + 64] == written[prefix..prefix + 64] {
        prefix += 64;
    }
    while prefix < shorter && base[prefix] == written[prefix] {
        prefix += 1;
    }
    let room = shorter - prefix;
    let mut suffix = 0;
    while suffix + 64 <= room
        && base[base.len() - suffix - 64..base.len() - suffix]
            == written[written.len() - suffix - 64..written.len() - suffix]
    {
        suffix += 64;
    }
    while suffix < room && base[base.len() - suffix - 1] == written[written.len() - suffix - 1] {
        suffix += 1;
    }
    (prefix, suffix)
}

impl Subject for Sequenced {
    const NAME: &'static str = "sequenced";

    fn new() -> Self {
        Self {
            value: jumprope::JumpRope::new(),
            seq: 0,
            out: Vec::with_capacity(128),
        }
    }

    fn apply(&mut self, patch: &Patch) {
        self.edit(patch);
    }

    fn update(&mut self, patch: &Patch) -> usize {
        self.edit(patch);
        self.out.clear();
        Self::header(self.seq, &mut self.out);
        Self::positional(patch, &mut self.out);
        self.out.len()
    }

    fn save(&self) -> Vec<u8> {
        self.value.to_string().into_bytes()
    }

    fn load(saved: &[u8]) -> Self {
        let Ok(text) = std::str::from_utf8(saved) else {
            panic!("sequenced's save is not UTF-8");
        };
        Self {
            value: jumprope::JumpRope::from(text),
            seq: 0,
            out: Vec::new(),
        }
    }

    fn text(&self) -> String {
        self.value.to_string()
    }
}

/// The sequenced protocol's merge (`crates/sequence`): each patch an event standing on the one
/// before, merged into the field's branch by Eg-walker's partial replay, as the deployment
/// sequences a record against the head. Its update is the feed entry (`Sequenced::entry`).
struct Walking {
    field: Field,
    out: Vec<u8>,
}

impl Walking {
    fn edit(&mut self, patch: &Patch) {
        let at = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
        let field = &mut self.field;
        let mut parents = field.branch.version.clone();
        if patch.remove > 0 {
            let deleted = || sequence::Event::Delete {
                pos: at(patch.index),
                len: at(patch.remove),
                forward: true,
                content: Vec::new(),
            };
            parents = vec![field.push(&parents, deleted)];
        }
        if !patch.insert.is_empty() {
            let inserted = || sequence::Event::Insert {
                pos: at(patch.index),
                content: patch.insert.chars().collect(),
            };
            parents = vec![field.push(&parents, inserted)];
        }
        field.merge(&parents);
    }
}

impl Subject for Walking {
    const NAME: &'static str = "walker";

    fn new() -> Self {
        Self {
            field: Field::new(jumprope::JumpRope::new()),
            out: Vec::with_capacity(64),
        }
    }

    fn apply(&mut self, patch: &Patch) {
        self.edit(patch);
    }

    fn update(&mut self, patch: &Patch) -> usize {
        self.edit(patch);
        self.out.clear();
        Sequenced::entry(patch, &mut self.out);
        self.out.len()
    }

    fn save(&self) -> Vec<u8> {
        self.field.branch.content.to_string().into_bytes()
    }

    fn load(saved: &[u8]) -> Self {
        let Ok(text) = std::str::from_utf8(saved) else {
            panic!("walker's save is not UTF-8");
        };
        Self {
            field: Field::new(jumprope::JumpRope::from(text)),
            out: Vec::new(),
        }
    }

    fn text(&self) -> String {
        self.field.branch.content.to_string()
    }

    fn resident(&self) -> Option<Resident> {
        Some(self.field.resident)
    }
}

/// A concurrent trace's transactions, each with its parents' frontier, as the walker's log takes
/// them.
struct Concurrent {
    name: String,
    txns: Vec<(Vec<usize>, Vec<Patch>)>,
    end: String,
}

impl Concurrent {
    fn open(path: &str, loaded: &Json) -> Option<Self> {
        let mut txns = Vec::new();
        for txn in loaded["txns"].as_array()? {
            let parents = txn["parents"]
                .as_array()?
                .iter()
                .filter_map(|parent| usize::try_from(parent.as_u64()?).ok())
                .collect();
            let mut patches = Vec::new();
            for patch in txn["patches"].as_array()? {
                patches.push(Patch {
                    index: usize::try_from(patch[0].as_u64()?).ok()?,
                    remove: usize::try_from(patch[1].as_u64()?).ok()?,
                    insert: patch[2].as_str()?.to_owned(),
                });
            }
            txns.push((parents, patches));
        }
        let name = std::path::Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .map_or_else(
                || path.to_owned(),
                |name| name.trim_end_matches(".json").to_owned(),
            );
        Some(Self {
            name,
            txns,
            end: loaded["endContent"].as_str()?.to_owned(),
        })
    }

    /// Sequence every transaction as the deployment does a record: append its events, standing
    /// on its parents, and merge them into the head by partial replay. Then load the field from
    /// its log alone, as a replica without its state would. The trace's end text is checked when
    /// the walker's tie-break agrees with the one the trace was recorded under (no two writers
    /// inserted into one gap concurrently).
    fn race(&self) -> Json {
        let started = Instant::now();
        let (usage, (field, apply, events)) = HEAP.measure(|| {
            let mut field = Field::new(jumprope::JumpRope::new());
            let mut lasts: Vec<Vec<sequence::Lv>> = Vec::new();
            let at = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
            let started = Instant::now();
            for (named, patches) in &self.txns {
                let union: Vec<sequence::Lv> = named
                    .iter()
                    .filter_map(|parent| lasts.get(*parent))
                    .flatten()
                    .copied()
                    .collect();
                let mut parents = if named.len() > 1 {
                    field.log.history().dominators(&union)
                } else {
                    union
                };
                for patch in patches {
                    if patch.remove > 0 {
                        let deleted = || sequence::Event::Delete {
                            pos: at(patch.index),
                            len: at(patch.remove),
                            forward: true,
                            content: Vec::new(),
                        };
                        parents = vec![field.push(&parents, deleted)];
                    }
                    if !patch.insert.is_empty() {
                        let inserted = || sequence::Event::Insert {
                            pos: at(patch.index),
                            content: patch.insert.chars().collect(),
                        };
                        parents = vec![field.push(&parents, inserted)];
                    }
                }
                field.merge(&parents);
                lasts.push(parents);
            }
            let events = field.log.graph().next();
            (field, milliseconds(started), events)
        });
        let loading = Instant::now();
        let mut outs = Vec::new();
        let loaded = sequence::Branch::checkout(&field.log, jumprope::JumpRope::new(), &mut outs);
        let load = milliseconds(loading);
        let text = field.branch.content.to_string();
        let row = json!({
            "engine": Walking::NAME,
            "trace": self.name,
            "host": "native",
            "patches": events,
            "chars": text.chars().count(),
            "applyMs": apply,
            "updateMs": apply,
            "updateBytes": 0,
            "residentBytes": field.resident.live,
            "peakBytes": field.resident.peak,
            "sourceBytes": field.resident.source,
            "allocations": usage.blocks,
            "saveMs": 0.0,
            "saveBytes": text.len(),
            "loadMs": load,
            "converged": loaded.content.to_string() == text,
            "end": text == self.end,
        });
        eprintln!(
            "{} {}: {:.3} µs/event, {:.1} s in all",
            self.name,
            Walking::NAME,
            apply * 1_000.0 / f64::from(events.max(1)),
            started.elapsed().as_secs_f64()
        );
        row
    }
}

fn milliseconds(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1_000.0
}

fn checked(engine: &str, trace: &Trace, stage: &str, text: &str) -> Result<(), Failure> {
    if text == trace.end {
        Ok(())
    } else {
        Err(format!(
            "{engine} on {}: the text after {stage} is not the trace's ({} chars, not {})",
            trace.name,
            text.chars().count(),
            trace.end.chars().count()
        ))
    }
}

fn race<S: Subject>(trace: &Trace) -> Result<Json, Failure> {
    let started = Instant::now();
    let (usage, (subject, apply, encoded)) = HEAP.measure(|| {
        let mut subject = S::new();
        let mut encoded = 0;
        let started = Instant::now();
        for patch in &trace.patches {
            if S::ENCODES {
                encoded += subject.update(patch);
            } else {
                subject.apply(patch);
            }
        }
        (subject, milliseconds(started), encoded)
    });
    checked(S::NAME, trace, "its replay", &subject.text())?;
    let resident = subject.resident();
    let saving = Instant::now();
    let saved = subject.save();
    let save = milliseconds(saving);
    drop(subject);
    let loading = Instant::now();
    let loaded = S::load(&saved);
    let text = loaded.text();
    let load = milliseconds(loading);
    checked(S::NAME, trace, "its load", &text)?;
    drop(loaded);
    let (update, encoded) = if S::ENCODES {
        (apply, encoded)
    } else {
        let mut subject = S::new();
        let mut encoded = 0;
        let started = Instant::now();
        for patch in &trace.patches {
            encoded += subject.update(patch);
        }
        let update = milliseconds(started);
        checked(S::NAME, trace, "its update replay", &subject.text())?;
        (update, encoded)
    };
    let mut row = json!({
        "engine": S::NAME,
        "trace": trace.name,
        "host": "native",
        "patches": trace.patches.len(),
        "chars": trace.end.chars().count(),
        "applyMs": apply,
        "updateMs": update,
        "updateBytes": encoded,
        "residentBytes": resident.map_or(usage.live, |resident| resident.live),
        "peakBytes": resident.map_or(usage.peak, |resident| resident.peak),
        "allocations": usage.blocks,
        "saveMs": save,
        "saveBytes": saved.len(),
        "loadMs": load,
    });
    if let (Json::Object(row), Some(resident)) = (&mut row, resident) {
        row.insert("sourceBytes".to_owned(), json!(resident.source));
    }
    eprintln!(
        "{} {}: {:.3} µs/op, {:.1} s in all",
        trace.name,
        S::NAME,
        apply * 1_000.0 / f64::from(u32::try_from(trace.patches.len()).unwrap_or(u32::MAX)),
        started.elapsed().as_secs_f64()
    );
    Ok(row)
}

fn run(arguments: &[String]) -> Result<(), Failure> {
    let [out, traces @ ..] = arguments else {
        return Err("usage: race <report.json> <trace.json>...".to_owned());
    };
    let mut rows = Vec::new();
    for path in traces {
        let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
        let loaded: Json =
            serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
        if loaded["kind"].as_str() == Some("concurrent") {
            let trace = Concurrent::open(path, &loaded)
                .ok_or_else(|| format!("{path}: not a concurrent trace"))?;
            rows.push(trace.race());
            continue;
        }
        let trace = Trace::open(path)?;
        rows.push(race::<Diamond>(&trace)?);
        rows.push(race::<Loro>(&trace)?);
        rows.push(race::<Yrs>(&trace)?);
        rows.push(race::<Automerge>(&trace)?);
        rows.push(race::<Ours>(&trace)?);
        let mut sequenced = race::<Sequenced>(&trace)?;
        if let (Json::Object(row), Json::Object(detail)) =
            (&mut sequenced, Sequenced::detail(&trace))
        {
            row.extend(detail);
        }
        rows.push(sequenced);
        rows.push(race::<Walking>(&trace)?);
    }
    let report = json!({ "host": "native", "rows": rows });
    fs::write(out, report.to_string()).map_err(|error| format!("{out}: {error}"))
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("{failure}");
            ExitCode::FAILURE
        }
    }
}
