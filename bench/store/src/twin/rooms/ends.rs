//! The ends a rooms world runs: each a device's rendering rule behind one trait, so the world's
//! checks read only what an end shows and never how it decided it.
//!
//! [`Product`] is the device's own room rule: `storage::room::Room` over `sequence::room`'s rank,
//! marks and sorted fold, fed what the world's frames state, and each row's answer as the
//! deployment's `Answer.rooms` bytes, decoded and landed by name as the core lands them
//! (`remote::link::room::units`, `Stream::land`). Its stream is seated among every device the
//! world's history makes, each under its own Ed25519 key; it keeps what it holds in a store of
//! its own at every input's end, as the core's turn does (docs/spec/storage/durability.md,
//! Marker), and a reopen opens a new stream from that store alone (`kernel::Rooms::stand`). Its
//! own refusals are signed by its device key, and a co-member's verdict reaches it over a link
//! from the device that relayed it, verified as the link's `Rejected` is.

use remote::link::room::Resolve;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use remote::link::room::{Device, Member, Message, Motion, Named, Out, Principal, Stream};
use sequence::room::{self as order, Author, Era, Header, Marks, Rank, Reference, Scope};
use storage::room::{self as rooms, CellKey, Effect, Write};
use storage::{EmbeddedStore, StoreSchema};
use value::{Hex, Writer};

use super::{Act, Answer, CELLS, Content, Frame, NAMES, Record, Ref, row};

/// docs/spec/sync/peers.yaml, Ranked: an honest end names no frame of its own removal count at or
/// past this depth.
pub(super) const B: u64 = 1 << 62;
/// The table the product end names the world's rows in.
const TABLE: &str = "rooms";
/// The product end's room.
const NAME: &str = "s1";

/// The room's scope, its audience row's.
fn scope() -> Scope {
    Scope::Audience {
        audience: NAME.to_owned(),
    }
}

pub(super) trait End {
    /// The frame of this end's own write, built and signed in the commit of the write; none where
    /// a proof convicted the end (docs/spec/sync/peers.yaml, Forked).
    fn write(&mut self, record: &Record, principal: u32) -> Option<Frame>;
    /// A frame another end sent or relayed.
    fn receive(&mut self, frame: &Frame);
    /// This end sends `frame` on a link: its burst's fence (docs/spec/storage/durability.md, Marker).
    fn send(&mut self, _frame: &Frame) {}
    /// One row's answer, landed whole.
    fn land(&mut self, answer: &Answer<'_>);
    /// The answer's row released (docs/spec/sync/pages.yaml, Applied): its cells taken, no marks.
    fn release(&mut self, answer: &Answer<'_>);
    /// Whether the end holds `record`'s frame with its body; `None` where it holds no frame of it.
    fn bodied(&self, record: usize) -> Option<bool>;
    /// The deployment's answer to this end's own push of `record`: where refused, the `rejected`
    /// verdict its device key signed, for the links to carry (docs/spec/sync/peers.yaml, Released).
    fn verdict(&mut self, record: usize, refused: bool) -> Option<[u8; 64]>;
    /// The `rejected` verdict of `record`, `signature` its author's account's device's, as the link
    /// from the device whose room author is `from` brought it (docs/spec/sync/peers.yaml,
    /// Released): whether the end took it.
    fn rejected(&mut self, _record: usize, _from: u32, _signature: [u8; 64]) -> bool {
        true
    }
    /// The store closed and opened again under a fresh writer (docs/spec/sync/reclaim.yaml, Fresh).
    fn reopen(&mut self);
    /// A backup restored onto a new device: no device key, so a new room author
    /// (docs/spec/sync/keys.yaml, Slot).
    fn restore(&mut self, author: u32);
    fn render(&self, cell: usize) -> Content;
    /// Frames held that wait on an event still to come.
    fn waits(&self) -> usize;
    /// Room authors this end convicted.
    fn convicted(&self) -> Vec<u32>;
    /// Room authors this end's `deepest` names.
    fn blamed(&self) -> Vec<u32>;
    /// What the end's order decided since it was last asked, as lines the TypeScript port checks
    /// (`bench/oracle/rooms.ts`): each header it took, each landing's marks, each cell's standing
    /// reset.
    fn parity(&mut self, _out: &mut Vec<String>) {}
    /// The store's refusal of what the end kept or took again, or an honest verdict its link
    /// refused as forged, where one came.
    fn fault(&self) -> Option<&str> {
        None
    }
}

impl Frame {
    pub(super) const fn digest(record: usize) -> u64 {
        record as u64 + 1
    }

    fn eff(&self, reference: &Ref) -> u64 {
        if reference.rem == self.rem {
            reference.d
        } else {
            0
        }
    }

    /// One past the greatest depth the frame carries in its own removal count.
    pub(super) fn depth(&self) -> u64 {
        1 + self
            .refs
            .iter()
            .map(|reference| self.eff(reference))
            .max()
            .unwrap_or(0)
    }

    pub(super) fn reference(&self) -> Ref {
        Ref {
            author: self.author,
            turn: self.turn,
            id: self.id,
            succ: self.succ,
            rem: self.rem,
            d: self.depth(),
            digest: self.signed.as_ref().map(|signed| signed.0.digest),
        }
    }
}

/// A link id no world link takes: the one a verdict arrives on as bytes, opened to the device that
/// relays it and closed once its answer is read.
const RELAYED: u32 = u32::MAX;

/// The stores the product ends keep, numbered in the process.
static OPENED: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The stores of ended product ends, their room cleared, which the next world's ends take
    /// rather than open more: opening one costs a directory and its files.
    static IDLE: std::cell::RefCell<Vec<(PathBuf, Arc<EmbeddedStore>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// An audience log step as the keys verified it, which a reopen's stream is opened with
/// (docs/spec/sync/keys.yaml, Succeeded).
#[derive(Clone, Copy)]
enum Logged {
    Succeed([u8; 32]),
    Extend(Era, [u8; 32]),
}

/// The device's own room stream over the world's frames and answers, its links the world's: a
/// harness room author is a device's place among the world's (`rooms::author`), its account the
/// device's principal.
pub(super) struct Product {
    room: Stream,
    principals: Vec<u32>,
    me: Author,
    /// Every device the history makes, seated from the start: a restore's new device among them
    /// (docs/spec/sync/keys.yaml, Slot).
    members: Vec<Member>,
    seed: Option<seal::Seed>,
    /// Closed before its directory goes, as the end drops.
    store: Arc<EmbeddedStore>,
    home: PathBuf,
    fault: Option<String>,
    /// The audience logs and the `Remove`s the keys hold, oldest first, which a reopen's stream is
    /// opened with as `kernel::Rooms::stand` opens it.
    logs: Vec<Logged>,
    removed: Vec<u32>,
    /// This device's own records framed whose answer has not come: a reopen finds them queued.
    owed: BTreeSet<usize>,
    records: BTreeMap<(Author, u32), Record>,
    landed: BTreeMap<usize, Content>,
    /// Headers taken and marks landed since `parity` last asked.
    taken: Vec<Header>,
    marked: Vec<Marks>,
}

impl Product {
    pub(super) fn new(author: u32, principals: &[u32], seated: &[u32]) -> Self {
        let principals = principals.to_vec();
        let me = Self::author(&principals, author);
        let members = Self::members(&principals, seated);
        let seed = Self::seed(author);
        let idle = IDLE.with_borrow_mut(Vec::pop);
        let (home, opened) = if let Some((home, store)) = idle {
            (home, Ok(store))
        } else {
            let home = Self::root().join(OPENED.fetch_add(1, Ordering::Relaxed).to_string());
            let opened = Self::open(&home);
            (home, opened)
        };
        let (store, fault) = match opened {
            Ok(store) => (store, None),
            Err(error) => (super::memory(), Some(format!("the store refused: {error}"))),
        };
        let room = Self::stream(Arc::clone(&store), me, &members, seed.as_ref());
        Self {
            room,
            principals,
            me,
            members,
            seed,
            store,
            home,
            fault,
            logs: Vec::new(),
            removed: Vec::new(),
            owed: BTreeSet::new(),
            records: BTreeMap::new(),
            landed: BTreeMap::new(),
            taken: Vec::new(),
            marked: Vec::new(),
        }
    }

    fn root() -> PathBuf {
        std::env::temp_dir()
            .join("device-harness")
            .join(format!("twin-rooms-{}", std::process::id()))
    }

    /// Every idle store closed and the directory of all of them removed, as the run ends.
    pub(super) fn close() {
        IDLE.with_borrow_mut(Vec::clear);
        std::fs::remove_dir_all(Self::root()).ok();
    }

    fn open(home: &std::path::Path) -> Result<Arc<EmbeddedStore>, String> {
        std::fs::remove_dir_all(home).ok();
        std::fs::create_dir_all(home).map_err(|error| error.to_string())?;
        let path = home.join("store").to_string_lossy().into_owned();
        let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
        let store = EmbeddedStore::open(&path, "", "identity", [0; 32], bench_trace::KEY, now)
            .map_err(|error| error.to_string())?;
        store
            .migration()
            .prepare(&StoreSchema {
                hash: "0".repeat(64),
                tables: Vec::new(),
            })
            .map_err(|error| error.to_string())?;
        Ok(Arc::new(store))
    }

    /// The seed of the device key of the world's room author `author`.
    fn seed(author: u32) -> Option<seal::Seed> {
        seal::Seed::take(author.to_le_bytes().repeat(8))
    }

    fn key(author: u32) -> [u8; 32] {
        Self::seed(author).map_or([0; 32], |seed| seed.key())
    }

    /// The room's members as the verified logs name them: each principal an account, its devices
    /// the room authors of `seated` it holds.
    fn members(principals: &[u32], seated: &[u32]) -> Vec<Member> {
        let mut accounts: BTreeMap<u32, Vec<Device>> = BTreeMap::new();
        for author in seated {
            let named = Self::author(principals, *author);
            accounts.entry(named.account).or_default().push(Device {
                key: Self::key(*author),
                author: named,
            });
        }
        accounts
            .into_iter()
            .map(|(account, devices)| {
                let mut root = [1; 32];
                let mut admitted = [2; 32];
                if let (Some(root), Some(admitted)) =
                    (root.first_chunk_mut::<4>(), admitted.first_chunk_mut::<4>())
                {
                    *root = account.to_le_bytes();
                    *admitted = account.to_le_bytes();
                }
                Member {
                    root,
                    admitted,
                    devices,
                }
            })
            .collect()
    }

    /// The stream of the device `me` among `members`, its order in `store`, its cells keyed by
    /// name as it meets them.
    fn stream(
        store: Arc<EmbeddedStore>,
        me: Author,
        members: &[Member],
        seed: Option<&seal::Seed>,
    ) -> Stream {
        let secret = seed.map_or([0; 32], |seed| *seed.bytes());
        let key = seed.map_or([0; 32], seal::Seed::key);
        let tables = std::iter::once((TABLE.to_owned(), BTreeSet::new())).collect();
        let rule: remote::link::room::Rule = std::rc::Rc::new(
            |_: &Resolve<'_>, _: &str, _: &str, _: Option<&value::Value>| Ok(false),
        );
        Stream::new(
            (
                store,
                remote::link::room::Scope::Audience {
                    audience: NAME.to_owned(),
                },
            ),
            [0; 32],
            key,
            me,
            &secret,
            members,
            (tables, rule),
        )
    }

    fn log(room: &mut Stream, logged: Logged) {
        match logged {
            Logged::Succeed(digest) => {
                drop(
                    room.order(|room, landings| room.succeed(digest, landings))
                        .expect("room event"),
                );
            }
            Logged::Extend(era, digest) => {
                drop(
                    room.order(|room, landings| room.extend(era, digest, landings))
                        .expect("room event"),
                );
            }
        }
    }

    fn author(principals: &[u32], author: u32) -> Author {
        if author == 0 {
            return Author::SYNTHESIZED;
        }
        let device = usize::try_from(author - 1).unwrap_or(usize::MAX) % 100;
        Author {
            account: principals.get(device).copied().unwrap_or(0),
            device: author,
        }
    }

    fn digest(id: u64) -> [u8; 32] {
        let mut digest = [0; 32];
        if let Some(head) = digest.first_chunk_mut::<8>() {
            *head = id.to_le_bytes();
        }
        digest
    }

    fn id(digest: &[u8; 32]) -> u64 {
        digest
            .first_chunk::<8>()
            .copied()
            .map_or(0, u64::from_le_bytes)
    }

    fn reference(&self, reference: &Ref) -> Reference {
        Reference {
            author: Self::author(&self.principals, reference.author),
            turn: reference.turn,
            digest: reference
                .digest
                .unwrap_or_else(|| Self::digest(reference.id)),
            era: Era {
                successions: reference.succ,
                removals: reference.rem,
            },
            depth: reference.d,
        }
    }

    /// The principal record a frame of the world's record `id` projects: one counter a record,
    /// so an end finds its own frame of a push its deployment answered.
    fn principal(id: usize) -> Principal {
        Principal {
            writer: [0; 17],
            counter: id as u64 + 1,
        }
    }

    /// The world's cell `cell` by name, as the stream spells it.
    fn named(cell: usize) -> Named {
        Named {
            table: TABLE.to_owned(),
            row: row(cell).to_string(),
            field: NAMES.get(cell).copied().unwrap_or("?").to_owned(),
            own: false,
            effect: Effect::Reset,
            epoch: None,
            motion: Motion::Stay,
            value: None,
        }
    }

    /// `record`'s writes by this end's numbers, met by name: a cell the room let go is numbered
    /// again as a frame writes it.
    fn writes(&mut self, record: &Record) -> Vec<Write> {
        record
            .writes
            .iter()
            .filter_map(|(cell, act)| {
                let numbered = self
                    .room
                    .number(&[Self::named(*cell)])
                    .expect("number frame");
                Some(Write {
                    effect: match act {
                        Act::Set(_) => Effect::Reset,
                        Act::Add => Effect::Sum(1),
                    },
                    ..numbered.into_iter().next()?
                })
            })
            .collect()
    }

    /// This end's key of the world's cell `cell`, none where it holds nothing there.
    fn number(&self, cell: usize) -> Option<CellKey> {
        let named = Self::named(cell);
        self.room
            .cell(&named.table, &named.row, &named.field)
            .expect("read room cell")
    }

    /// The row's answer as the deployment's `Answer.rooms` writes it
    /// (`packages/embedded/src/server/answer.ts`; `component/room.ts`, `Room.render`): one row, its
    /// one fold unit `""` with its marks, its cells' distinct sources and each cell's source index,
    /// a cell no source names left out.
    fn rooms(&self, answer: &Answer<'_>, marks: &Marks) -> Vec<u8> {
        let mut kept: Vec<Reference> = Vec::new();
        let mut cells: Vec<(&str, usize)> = Vec::new();
        for (cell, _, source) in &answer.cells {
            let Some((reference, _)) = source else {
                continue;
            };
            let reference = self.reference(reference);
            let at = kept
                .iter()
                .position(|held| *held == reference)
                .unwrap_or_else(|| {
                    kept.push(reference);
                    kept.len() - 1
                });
            cells.push((NAMES.get(*cell).copied().unwrap_or("?"), at));
        }
        cells.sort_unstable();
        let mut encoded = Writer::new();
        marks.encode(&mut encoded);
        let mut sources = Writer::new();
        sources.count(kept.len());
        for reference in &kept {
            reference.encode(&mut sources);
        }
        let mut out = Writer::new();
        out.count(1);
        out.str(TABLE);
        out.str(&answer.row.to_string());
        out.count(1);
        out.str("");
        out.bytes(&encoded.finish());
        out.bytes(&sources.finish());
        out.count(cells.len());
        for (cell, at) in cells {
            out.str(cell);
            out.count(at);
        }
        out.bool(false);
        out.finish()
    }

    /// The header an end taking `frame` holds, and its signature: its author's as written, or,
    /// where the world rewrote the frame after it was signed (a split log, a forged reference), the
    /// header it now states under the digest of its own bytes and no signature.
    fn header(&self, frame: &Frame) -> (Header, [u8; 64]) {
        let Some(signed) = &frame.signed else {
            let header = Header {
                author: Self::author(&self.principals, frame.author),
                turn: frame.turn,
                anchor: frame.anchor,
                log: Self::digest(frame.log),
                era: Era {
                    successions: frame.succ,
                    removals: frame.rem,
                },
                body: Self::digest(frame.id),
                writer: [0; 17],
                counter: Self::principal(frame.record.id).counter,
                chain: frame.chain,
                deletes: Vec::new(),
                references: frame
                    .refs
                    .iter()
                    .map(|reference| self.reference(reference))
                    .collect(),
                digest: Self::digest(frame.id),
            };
            return (header, [0; 64]);
        };
        let (mut header, signature) = (signed.0.clone(), signed.1);
        let log = Self::digest(frame.log);
        let stated = header.references.len();
        if header.log == log && frame.refs.len() <= stated {
            return (header, signature);
        }
        header.log = log;
        header.references.extend(
            frame
                .refs
                .iter()
                .skip(stated)
                .map(|reference| self.reference(reference)),
        );
        let mut bytes = Writer::new();
        header.encode(&mut bytes);
        header.digest = remote::link::room::digest(NAME, &bytes.finish());
        (header, [0; 64])
    }
}

impl End for Product {
    fn write(&mut self, record: &Record, principal: u32) -> Option<Frame> {
        let writes = self.writes(record);
        let seed = self.seed.as_ref();
        let written = self
            .room
            .write(
                writes,
                Self::digest(Frame::digest(record.id)),
                Self::principal(record.id),
                &mut |header| {
                    let mut bytes = Writer::new();
                    header.encode(&mut bytes);
                    let digest = remote::link::room::digest(NAME, &bytes.finish());
                    (digest, seed.map_or([0; 64], |seed| seed.roomed(&digest)))
                },
            )
            .expect("write room frame")?;
        let header = &written.header;
        self.records
            .insert((header.author, header.turn), record.clone());
        self.taken.push(header.clone());
        self.owed.insert(record.id);
        Some(Frame {
            record: record.clone(),
            principal,
            author: header.author.device,
            turn: header.turn,
            id: Self::id(&header.digest),
            succ: header.era.successions,
            rem: header.era.removals,
            anchor: header.anchor,
            log: Self::id(&header.log),
            refs: header
                .references
                .iter()
                .map(|reference| Ref {
                    author: reference.author.device,
                    turn: reference.turn,
                    id: Self::id(&reference.digest),
                    succ: reference.era.successions,
                    rem: reference.era.removals,
                    d: reference.depth,
                    digest: Some(reference.digest),
                })
                .collect(),
            chain: header.chain,
            signed: Some(Box::new((header.clone(), written.signature))),
        })
    }

    fn receive(&mut self, frame: &Frame) {
        let (header, signature) = self.header(frame);
        let writes = self.writes(&frame.record);
        self.records
            .insert((header.author, header.turn), frame.record.clone());
        self.taken.push(header.clone());
        self.room
            .take(
                None,
                &rooms::Frame {
                    motions: Vec::new(),
                    values: Vec::new(),
                    header,
                    signature,
                    writes,
                },
            )
            .expect("take room frame");
    }

    fn send(&mut self, frame: &Frame) {
        drop(
            self.room
                .order(|room, _| {
                    room.send(Self::author(&self.principals, frame.author), frame.turn)
                })
                .expect("room event"),
        );
    }

    fn land(&mut self, answer: &Answer<'_>) {
        while self
            .room
            .room(storage::room::Room::successions)
            .unwrap_or_default()
            < answer.successions
        {
            let successions = self
                .room
                .room(storage::room::Room::successions)
                .unwrap_or_default()
                + 1;
            let logged = Logged::Succeed(Self::digest(super::log(successions, 0)));
            self.logs.push(logged);
            Self::log(&mut self.room, logged);
        }
        while self
            .room
            .room(storage::room::Room::length)
            .unwrap_or_default()
            < answer.removals
        {
            let removals = self
                .room
                .room(storage::room::Room::length)
                .unwrap_or_default()
                + 1;
            let successions = self
                .room
                .room(storage::room::Room::successions)
                .unwrap_or_default();
            let logged = Logged::Extend(
                Era {
                    successions,
                    removals,
                },
                Self::digest(super::log(successions, removals)),
            );
            self.logs.push(logged);
            Self::log(&mut self.room, logged);
        }
        for principal in &answer.removed {
            if !self.removed.contains(principal) {
                self.removed.push(*principal);
            }
            drop(
                self.room
                    .order(|room, _| room.remove(*principal))
                    .expect("room event"),
            );
        }
        let mut marks = Marks::default();
        for (author, mark) in answer.marks() {
            if let Some(turn) = mark.checked_sub(1) {
                marks.take(&scope(), Self::author(&self.principals, author), turn);
            }
        }
        for (cell, content, _) in &answer.cells {
            self.landed.insert(*cell, *content);
        }
        let bytes = self.rooms(answer, &marks);
        if let Ok(rows) = remote::link::room::units(&bytes) {
            for (_, _, units) in &rows {
                for (_, marks, ..) in units {
                    self.marked.push(marks.clone());
                }
            }
            let lands: Vec<(&str, &str, &[remote::link::room::Unit])> = rows
                .iter()
                .map(|(table, row, units)| (table.as_str(), row.as_str(), units.as_slice()))
                .collect();
            drop(self.room.land(&lands).expect("room event"));
        }
    }

    fn release(&mut self, answer: &Answer<'_>) {
        for (cell, content, _) in &answer.cells {
            self.landed.insert(*cell, *content);
        }
        drop(
            self.room
                .released(TABLE, &answer.row.to_string())
                .expect("room event"),
        );
    }

    fn bodied(&self, record: usize) -> Option<bool> {
        let (author, turn) = self
            .records
            .iter()
            .find(|(_, held)| held.id == record)
            .map(|(key, _)| *key)?;
        self.room
            .room(|room| room.held(author, turn).map(|(.., body)| body.is_some()))
            .flatten()
    }

    /// As `kernel::Rooms::settled` answers it: the frame no longer owed, and where refused, the
    /// device key's signed verdict.
    fn verdict(&mut self, record: usize, refused: bool) -> Option<[u8; 64]> {
        self.owed.remove(&record);
        let principal = Self::principal(record);
        let framed = self
            .room
            .room(|room| {
                room.principal(&principal.writer, principal.counter)
                    .map(|(header, _)| (header.author, header.turn))
            })
            .flatten();
        if let Some((author, turn)) = framed
            && let Err(error) = self.store.rooms().answered(NAME, author, turn)
        {
            self.fault
                .get_or_insert_with(|| format!("the store refused: {error}"));
        }
        drop(self.room.answered(principal).expect("room event"));
        let mut said = None;
        if refused && let Some(seed) = &self.seed {
            drop(
                self.room
                    .rejected(principal, &mut |statement| {
                        let signature = seed.said(statement);
                        said = Some(signature);
                        signature
                    })
                    .expect("room event"),
            );
        }
        said
    }

    fn rejected(&mut self, record: usize, from: u32, signature: [u8; 64]) -> bool {
        let written = self
            .records
            .iter()
            .find(|(_, held)| held.id == record)
            .map(|(key, _)| *key);
        let Some((author, turn)) = written else {
            return false;
        };
        let (before, forged) = (self.room.counts.verdicts, self.room.counts.forged);
        drop(
            self.room
                .linked(RELAYED, &Self::key(from))
                .expect("room event"),
        );
        self.room.effects().for_each(drop);
        let bytes = self.room.encode(&Message::Rejected {
            author,
            turn,
            signature,
        });
        drop(self.room.bytes(RELAYED, &bytes).expect("room event"));
        let acknowledged = self.room.effects().any(|out| {
            matches!(out, Out::Send { link: RELAYED, message } if matches!(*message, Message::Holds { .. }))
        });
        self.room.unlinked(RELAYED);
        let taken = self.room.counts.verdicts > before;
        if self.room.counts.forged > forged && self.fault.is_none() {
            self.fault = Some(format!(
                "the verdict of {}'s turn {turn}, signed by its account's device, faulted its link",
                author.device
            ));
        }
        if taken && !acknowledged && self.fault.is_none() {
            self.fault = Some(format!(
                "the verdict of {}'s turn {turn} was taken but not acknowledged on its link",
                author.device
            ));
        }
        taken
    }

    /// As `kernel::Rooms::stand` opens a room the keys seat: a new stream, the audience logs as
    /// the keys hold them, the store's frames, verdicts, proofs and landings taken again, each
    /// `Remove` the logs ordered, and the records still queued owed their answers.
    fn reopen(&mut self) {
        let mut room = Self::stream(
            Arc::clone(&self.store),
            self.me,
            &self.members,
            self.seed.as_ref(),
        );
        for logged in &self.logs {
            Self::log(&mut room, *logged);
        }
        if self.fault.is_none()
            && let Err(error) = room.restore()
        {
            self.fault = Some(format!("the store refused: {error}"));
        }
        for principal in &self.removed {
            drop(
                room.order(|room, _| room.remove(*principal))
                    .expect("room event"),
            );
        }
        self.room = room;
    }

    /// The keys seat the restored device as a new room author (docs/spec/sync/keys.yaml, Slot).
    fn restore(&mut self, author: u32) {
        self.me = Self::author(&self.principals, author);
        self.seed = Self::seed(author);
        drop(self.room.seat(self.me, &self.members).expect("room event"));
    }

    fn render(&self, cell: usize) -> Content {
        let rendered = self
            .number(cell)
            .map_or_default(|at| self.room.room(|room| room.render(&at)).unwrap_or_default());
        let standing = rendered.standing.and_then(|(author, turn, op)| {
            self.records
                .get(&(author, turn))
                .and_then(|record| record.writes.get(usize::try_from(op).ok()?))
                .map(|(_, act)| *act)
        });
        let landed = self.landed.get(&cell).copied().unwrap_or(Content::None);
        let mut content = standing.map_or(landed, |act| landed.apply(act));
        for _ in 0..rendered.sum {
            content = content.apply(Act::Add);
        }
        content
    }

    fn waits(&self) -> usize {
        self.room
            .room(storage::room::Room::waits)
            .unwrap_or_default()
    }

    fn convicted(&self) -> Vec<u32> {
        self.room
            .room(|room| room.convicted().collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .map(|author| author.device)
            .collect()
    }

    fn parity(&mut self, out: &mut Vec<String>) {
        for header in std::mem::take(&mut self.taken) {
            let mut bytes = Writer::new();
            header.encode(&mut bytes);
            let ranks: Vec<String> = (0..3).map(|op| rank(&header.rank(op))).collect();
            out.push(format!(
                "{{\"header\":\"{}\",\"digest\":\"{}\",\"depth\":\"{}\",\"malformed\":{},\"ranks\":[{}]}}",
                Hex::encode(&bytes.finish()),
                Hex::encode(&header.digest),
                header.depth(),
                header.malformed(),
                ranks.join(",")
            ));
        }
        for marks in std::mem::take(&mut self.marked) {
            let mut bytes = Writer::new();
            marks.encode(&mut bytes);
            let authors: BTreeSet<Author> =
                self.records.keys().map(|(author, _)| *author).collect();
            let mut asks = Vec::new();
            let elsewhere = Scope::Audience {
                audience: "s2".to_owned(),
            };
            for scope in [scope(), elsewhere] {
                for author in &authors {
                    for turn in 0..4 {
                        asks.push(format!(
                            "[\"{}\",{},{},{turn},{}]",
                            super::spelled(&scope),
                            author.account,
                            author.device,
                            marks.decides(&scope, *author, turn)
                        ));
                    }
                }
            }
            out.push(format!(
                "{{\"marks\":\"{}\",\"asks\":[{}]}}",
                Hex::encode(&bytes.finish()),
                asks.join(",")
            ));
        }
        for cell in 0..CELLS {
            let Some(at) = self.number(cell) else {
                continue;
            };
            let resets = self.room.room(|room| room.resets(&at)).unwrap_or_default();
            if resets.is_empty() {
                continue;
            }
            let standing = order::stand(&mut resets.iter().map(|(rank, _)| *rank), &mut |rank| {
                resets
                    .iter()
                    .any(|(held, absorbed)| held == rank && *absorbed)
            });
            let spelled: Vec<String> = resets
                .iter()
                .map(|(at, absorbed)| format!("[{},{absorbed}]", rank(at)))
                .collect();
            out.push(format!(
                "{{\"resets\":[{}],\"standing\":{}}}",
                spelled.join(","),
                standing.as_ref().map_or_else(|| "null".to_owned(), rank)
            ));
        }
    }

    fn blamed(&self) -> Vec<u32> {
        self.room
            .room(storage::room::Room::deepest)
            .flatten()
            .map(|author| author.device)
            .into_iter()
            .collect()
    }

    fn fault(&self) -> Option<&str> {
        self.fault.as_deref()
    }
}

impl Drop for Product {
    fn drop(&mut self) {
        let store = Arc::clone(&self.store);
        // The next history reuses the store as a fresh one: no author's records stay, so the clear
        // names an author no history writes as.
        let none = Author {
            account: u32::MAX,
            device: u32::MAX,
        };
        if self.fault.is_none() && store.rooms().clear(NAME, none, &[]).is_ok() {
            let home = std::mem::take(&mut self.home);
            IDLE.with_borrow_mut(|idle| idle.push((home, store)));
        } else {
            drop(store);
            std::fs::remove_dir_all(&self.home).ok();
        }
    }
}

/// A rank as the parity lines spell it: successions, removals, depth (text), account, device,
/// turn, op.
fn rank(rank: &Rank) -> String {
    format!(
        "[{},{},\"{}\",{},{},{},{}]",
        rank.era.successions,
        rank.era.removals,
        rank.depth,
        rank.author.account,
        rank.author.device,
        rank.turn,
        rank.op
    )
}

/// Every cell an end shows.
pub(super) fn shown(end: &dyn End) -> [Content; CELLS] {
    let mut cells = [Content::None; CELLS];
    for (cell, slot) in cells.iter_mut().enumerate() {
        *slot = end.render(cell);
    }
    cells
}
