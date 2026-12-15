//! `twin rooms queried`: what a member's reads show of a co-member's room writes
//! (docs/spec/sync/peers.yaml, Released, Ranked, Departed; docs/spec/fields/disclosure.yaml,
//! Withheld). Two accounts' room streams (`remote::link::room`) exchange real wire frames, each
//! signed by its device key; the reading end holds a real store whose rows its room renders into
//! in each event's own commit, and every check reads the row as a query's `get` reads it
//! (`doc().image`) right after the event, and a withheld row as its run finds it
//! (`remote().doc().unstored`). The checks, in one history:
//!
//! - **shown**: a co-member's offline edit shows in the reading end's row;
//! - **switched**: the row's answer landing online shows the answer under the reading end's own
//!   writes alone;
//! - **replaced**: offline again, the undecided frame shows again over that answer;
//! - **ranked**: a later frame of the co-member stands over its earlier one;
//! - **rejected**: its author's `rejected`, signed by its device key and taken off the wire, takes
//!   a frame back, the earlier frame standing again, then the answer once none stands;
//! - **own**: this end's own later write stands over the co-member's, and stays when the
//!   co-member's frame is decided;
//! - **deleted**: a co-member's delete hides the row, its rejection brings it back;
//! - **withheld**: a co-member's move out of the room is its word until the landing: the row reads
//!   as before; once the deployment's page withholds the row and the room's landing takes the move
//!   in, no read finds it and a run naming it is refused `EMBEDDED_UNHELD` offline;
//! - **audience**: the audience row itself, its own room's row (Projected): a co-member's offline
//!   edit of its field shows at the reading end, and the reading end's own offline edit of it
//!   frames into the room, which the co-member reads;
//! - **own under**: this end's own write, outranked by a later co-member frame, shows again at
//!   that frame's rejection (Superseded), not the rejected value;
//! - **own other field**: this end's own write of another field of a row showing a co-member's
//!   value, framed from what its run wrote, frames none of that value as its own, so the
//!   co-member's rejection takes the row back to this end's;
//! - **landed unchanged**: the deployment's copy landing unchanged (the hash the store holds) on a
//!   row showing a co-member's value lands and shows that copy;
//! - **refused own** (offline, online): this end's own record the deployment refused leaves its
//!   room's order as the settle answers it (`kernel::Rooms::settled`), the row back at the
//!   deployment's copy; **refused foreign** (online, offline again, reopened): a co-member's
//!   refused record leaves at its author's signed verdict alone, and stays out once the device is
//!   offline again and after a reopen, the verdict kept beside its frame;
//! - **crash rejected**: a crash between an answer's page and the core's landing of its row, the
//!   row rendered again at the reopen, and the co-member's frame then rejected: the row shows that
//!   answer, never what it held before it;
//!
//! - **inserted**: a co-member's insert of a row the reading end lacks shows the row whole, its
//!   later edit overlays it, the insert landing under its hosted id (an answer whose unit names
//!   the insert's frame as a source) retires the row its minted id showed, so it never shows
//!   twice, and its delete takes it away;
//! - **summed**: a co-member's count adds its sum over what the row holds, and its rejection takes
//!   it back (fields/conflicts.yaml, Exact);
//! - **logged** (a list of texts): a co-member's field-log row files as its writer's pending
//!   row and renders with the field (Placed); two co-members' concurrent rows reaching two reading
//!   ends in opposite orders render one value holding both (fields/conflicts.yaml, Siblings); a
//!   rejected frame's row is asked of the deployment's log (fields/log.yaml, Spent);
//! - **settled foreign**, **patch claims**, **patch framed**, **own equal**: an own record frames
//!   and settles by what its run wrote, never the rest of its row (`written`); **own equal
//!   render**: the reading end shows its own write equal to the co-member's once that is rejected;
//! - **settled foreign other order**, **archive foreign**, **archive own**, **archive shown**,
//!   **delete over delete**, **crash render**: the row is its landed copy with the standing writes
//!   folded over it (`view`);
//!
//! and **cost**: the rows and cells one co-member's frame renders, at 2 and 20 members, and the
//! store reads, writes and scans one co-member's one-character held rich text edit costs at 1x and 10x the
//! document's length; **remarked**, **partial** (a frame decided at one of its two rows' units, the
//! landing kept), **deleted restarted** and the growth of what a room keeps of
//! decided frames (`retained`, `hello`, `reopened`, at 100 and 1,000), each across a reopen from
//! the store (docs/spec/sync/peers.yaml, Forked, Room); and the growth of a keystroke's
//! stream-side work at 1x and 10x (`costed`, `twin rooms costs` alone): the placed writes a
//! collaborative cell's renders walk, and the claims an own keystroke builds at a collaborative
//! cell and over one plain cell (Released, Superseded).

use remote::link::room::Resolve;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use remote::link::room::{Author, Claim, Device, Member, Message, Out, Principal, Stream, frames};
use sequence::room::Marks;
use storage::push::{FieldRow, Image, Insert, Push, Runtime};
use storage::{
    AuthoritativeRow, ColumnDef, EmbeddedStore, IndexDef, Membership, Rejection, RemoteMember,
    RemotePageWrite, RemoteRowTarget, RemoteSettlementOutcome, RemoteSettlementWrite, SettledRows,
    StoreSchema, TableDef, TablePlacement, Writes,
};
use value::{Domain, Hasher, Hex, Minted, Object, Value};

use super::super::Out as Ran;
use super::super::deployment::held;
use super::super::note::{Note, Shape, rich, texted};

const ROOM: [u8; 32] = [7; 32];
const NAME: &str = "s1";

/// The room's scope, its audience row's.
fn scope() -> sequence::room::Scope {
    sequence::room::Scope::Audience {
        audience: NAME.to_owned(),
    }
}
const NOTES: &str = "notes";
/// The audience table, whose one row is the room's audience row.
const SPACES: &str = "spaces";
const TITLE: &str = "title";
const REVISIONS: &str = "__e_revisions";

/// The seed of `author`'s device key: an account's first device's is the account's byte, a later
/// device's that byte past 100.
fn seed(author: Author) -> Vec<u8> {
    let byte = u8::try_from(author.account + 100 * (author.device - 1)).unwrap_or(0);
    vec![byte; 32]
}

fn key(author: Author) -> [u8; 32] {
    let seed = seed(author);
    let byte = seed.first().copied().unwrap_or(0);
    seal::Seed::take(seed).map_or([byte; 32], |seed| seed.key())
}

const fn author(account: u8) -> Author {
    Author {
        account: account as u32,
        device: 1,
    }
}

/// The room's members: each account of `authors` with its devices among them.
fn members(authors: &[Author]) -> Vec<Member> {
    let mut accounts: Vec<u32> = authors.iter().map(|author| author.account).collect();
    accounts.dedup();
    accounts
        .into_iter()
        .map(|account| {
            let byte = u8::try_from(account).unwrap_or(0);
            Member {
                root: [100 + byte; 32],
                admitted: [200 + byte; 32],
                devices: authors
                    .iter()
                    .filter(|author| author.account == account)
                    .map(|author| Device {
                        key: key(*author),
                        author: *author,
                    })
                    .collect(),
            }
        })
        .collect()
}

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            Arc::new(TableDef {
                name: NOTES.to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            }),
            Arc::new(TableDef {
                name: SPACES.to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            }),
            Arc::new(TableDef {
                name: REVISIONS.to_owned(),
                placement: TablePlacement::Replicated,
                columns: vec![ColumnDef {
                    name: "revId".to_owned(),
                    field: Some("revId".to_owned()),
                }],
                merge_fields: Vec::new(),
                document: None,
                indexes: vec![IndexDef {
                    name: "by_revid".to_owned(),
                    fields: vec!["revId".to_owned()],
                    columns: None,
                }],
                search_indexes: Vec::new(),
            }),
        ],
    }
}

fn row(at: usize) -> String {
    bench_trace::fixture::minted(NOTES, at)
}

/// What the world's schema lets its room's frames write: `spaces`, the audience, and `notes`, each
/// collaborative field a record of it writes declared there.
fn tables() -> remote::link::room::Tables {
    let merged: BTreeSet<String> = HELD
        .iter()
        .map(|(field, ..)| *field)
        .chain(["n", "body", "card", "items"])
        .map(str::to_owned)
        .collect();
    [
        (NOTES.to_owned(), merged),
        (SPACES.to_owned(), BTreeSet::new()),
    ]
    .into_iter()
    .collect()
}

fn image(title: &str) -> Value {
    Value::Object(Object::from([
        (TITLE.to_owned(), Value::String(title.to_owned())),
        ("tag".to_owned(), Value::String("t".to_owned())),
    ]))
}

/// The rows `(id, title)` as one page of its own subscription lands them online.
fn land(store: &EmbeddedStore, rows: &[(&str, &str)], clock: i64) -> Ran<()> {
    page(store, rows, clock)?;
    for (id, _) in rows {
        store.rooms().landed(NOTES, id, false).map_err(held)?;
    }
    Ok(())
}

/// docs/spec/sync/pages.yaml, Unreturned: the page `s{clock}` answered again holding `rows`, the
/// row `gone` withheld, as the deployment answers a row a move took out of the room.
fn withhold(store: &EmbeddedStore, rows: &[(&str, &str)], gone: &str, clock: i64) -> Ran<()> {
    let projections = rows
        .iter()
        .map(|(id, title)| {
            let mut fields = match image(title) {
                Value::Object(fields) => fields,
                _ => Object::new(),
            };
            fields.insert("_creationTime", Value::Float64(1.0));
            AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: None,
                server_document_id: (*id).to_owned(),
                plain_hash: format!("{clock:064x}"),
                row: Some(value::Shared::from(&Value::Object(fields))),
                logical_clock: Some(clock),
                received_time: clock,
            }
        })
        .collect();
    let member = |id: &str| RemoteMember {
        table: NOTES.to_owned(),
        server_document_id: id.to_owned(),
    };
    store
        .remote()
        .page()
        .write(RemotePageWrite {
            withheld: vec![member(gone)],
            subscription: format!("s{clock}"),
            members: Membership::Whole(rows.iter().map(|(id, _)| member(id)).collect()),
            projections,
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: clock,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
            landed: Vec::new(),
        })
        .map_err(held)?;
    store.rooms().landed(NOTES, gone, false).map_err(held)?;
    Ok(())
}

/// The page [`land`] writes, without the core's landing of its rows after it: the store as a
/// crash between the two leaves it.
fn page(store: &EmbeddedStore, rows: &[(&str, &str)], clock: i64) -> Ran<()> {
    page_of(store, NOTES, rows, clock)
}

/// [`page`] of rows of `table`.
fn page_of(store: &EmbeddedStore, table: &str, rows: &[(&str, &str)], clock: i64) -> Ran<()> {
    let projections = rows
        .iter()
        .map(|(id, title)| {
            let mut fields = match image(title) {
                Value::Object(fields) => fields,
                _ => Object::new(),
            };
            fields.insert("_creationTime", Value::Float64(1.0));
            AuthoritativeRow {
                table: table.to_owned(),
                local_document_id: None,
                server_document_id: (*id).to_owned(),
                plain_hash: format!("{clock:064x}"),
                row: Some(value::Shared::from(&Value::Object(fields))),
                logical_clock: Some(clock),
                received_time: clock,
            }
        })
        .collect();
    store
        .remote()
        .page()
        .write(RemotePageWrite {
            withheld: Vec::new(),
            subscription: format!("s{clock}"),
            members: Membership::Whole(
                rows.iter()
                    .map(|(id, _)| RemoteMember {
                        table: table.to_owned(),
                        server_document_id: (*id).to_owned(),
                    })
                    .collect(),
            ),
            projections,
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: clock,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
            landed: Vec::new(),
        })
        .map_err(held)?;
    Ok(())
}

fn push(images: Vec<Image>, counter: u64) -> Push {
    Push {
        mutation_id: format!("m{counter}"),
        logical_fingerprint: String::new(),
        commit_seq: 1,
        runtime: Runtime {
            schema_hash: String::new(),
            module_graph_hash: String::new(),
            contract_id: String::new(),
        },
        runtime_at: 0,
        function_name: "f".to_owned(),
        args: Value::Null,
        id_paths: Vec::new(),
        mutation_time: 0.0,
        local_schedules: Vec::new(),
        inserts: Vec::new(),
        counter,
        clock: 0,
        minted: 0,
        fields: Vec::new(),
        held: Vec::new(),
        uploads: 0,
        files: Vec::new(),
        after_images: images,
        unset: Vec::new(),
        revision_checkpoints: Vec::new(),
    }
}

fn edit(id: &str, title: &str) -> Image {
    edit_of(NOTES, id, title)
}

fn edit_of(table: &str, id: &str, title: &str) -> Image {
    Image::Value {
        table: table.to_owned(),
        row_id: id.to_owned(),
        value: image(title),
        collaborative: Vec::new(),
        creation_time: 1.0,
    }
}

/// The ends' streams, end 0 the reading device, their authors, and the rows each moved out of
/// the room. End `at` reaches the others on link `at + 1`.
struct Room {
    /// The store the reading end's order and rows are in.
    reader: Arc<EmbeddedStore>,
    ends: Vec<Stream>,
    authors: Vec<Author>,
    left: Vec<BTreeSet<String>>,
    /// docs/spec/sync/peers.yaml, Released
    unswitched: BTreeSet<String>,
    read: remote::link::room::Counts,
    counter: u64,
    /// The principal records framed so far: each frame projects one of its own, so an end finds
    /// its own frame of a record its deployment answered.
    principals: u64,
    /// The rows whose answer landed online, which show the reading end's own writes alone.
    switched: BTreeSet<String>,
    /// The held records the reading end's renders offered its store, over every render.
    offered: usize,
}

impl Room {
    /// Accounts 1 to `accounts`, a device each.
    fn new(reader: &Arc<EmbeddedStore>, accounts: u8) -> Self {
        let authors: Vec<Author> = (1..=accounts).map(author).collect();
        Self::of(reader, &authors)
    }

    fn of(reader: &Arc<EmbeddedStore>, authors: &[Author]) -> Self {
        let members = members(authors);
        let mut ends: Vec<Stream> = authors
            .iter()
            .enumerate()
            .map(|(at, author)| {
                let store = if at == 0 {
                    Arc::clone(reader)
                } else {
                    memory()
                };
                Self::stream(store, *author, &members, at == 0)
            })
            .collect();
        for (at, end) in ends.iter_mut().enumerate() {
            for (other, far) in authors.iter().enumerate() {
                if other != at {
                    drop(
                        end.linked(u32::try_from(other + 1).unwrap_or(0), &key(*far))
                            .expect("room event"),
                    );
                }
            }
        }
        let count = ends.len();
        Self {
            reader: Arc::clone(reader),
            ends,
            authors: authors.to_vec(),
            left: vec![BTreeSet::new(); count],
            unswitched: BTreeSet::new(),
            read: remote::link::room::Counts::default(),
            counter: 0,
            principals: 0,
            switched: BTreeSet::new(),
            offered: 0,
        }
    }

    fn stream(
        store: Arc<EmbeddedStore>,
        author: Author,
        members: &[Member],
        reads: bool,
    ) -> Stream {
        let secret: [u8; 32] = seed(author).try_into().unwrap_or([0; 32]);
        let rule: remote::link::room::Rule = std::rc::Rc::new(
            move |_: &Resolve<'_>, table: &str, _: &str, _: Option<&Value>| {
                Ok(reads && (table == NOTES || table == SPACES))
            },
        );
        Stream::new(
            (
                store,
                remote::link::room::Scope::Audience {
                    audience: NAME.to_owned(),
                },
            ),
            ROOM,
            key(author),
            author,
            &secret,
            members,
            (tables(), rule),
        )
    }

    /// The reading end as an open after a crash finds it: its stream new, the frames the store
    /// kept of it taken again, linked to every other end.
    fn reopen(&mut self) -> Ran<()> {
        let members = members(&self.authors);
        let Some(reader) = self.authors.first().copied() else {
            return Ok(());
        };
        let mut stream = Self::stream(Arc::clone(&self.reader), reader, &members, true);
        self.read = remote::link::room::Counts::default();
        drop(stream.restore().map_err(held)?);
        for (other, far) in self.authors.iter().enumerate().skip(1) {
            drop(
                stream
                    .linked(u32::try_from(other + 1).unwrap_or(0), &key(*far))
                    .map_err(|error| error.to_string())?,
            );
        }
        if let Some(end) = self.ends.first_mut() {
            *end = stream;
        }
        self.pump();
        Ok(())
    }

    /// `end`'s record, its images framed in the room as the commit frames them, and every message
    /// it and the far ends send delivered on the wire until none is in flight.
    fn write(&mut self, end: usize, images: Vec<Image>) {
        self.counter += 1;
        let record = push(images, self.counter);
        self.framed(end, &record);
    }

    /// `end`'s record `record`, framed and delivered as [`Self::write`] does: a co-member's
    /// record is built of what it wrote, so its images are its write set.
    fn framed(&mut self, end: usize, record: &Push) {
        let written = Writes {
            images: record.after_images.clone(),
            unset: record.unset.clone(),
        };
        self.committed(end, (record, &written));
    }

    /// `end`'s record `record`, whose run wrote `written`, framed as the core's commit frames it
    /// (`kernel::Rooms::committed`), and delivered as [`Self::write`] does: the writes it framed.
    fn committed(&mut self, end: usize, (record, written): (&Push, &Writes)) -> usize {
        self.framing(end, (record, written, &[]))
    }

    /// `end`'s record `record`, writing only the held records `held` names (each its writer and
    /// rows as a room frame spells them), framed and delivered as [`Self::committed`] does.
    fn carried(&mut self, end: usize, record: &Push, held: &[storage::room::Framed]) -> usize {
        self.framing(end, (record, &Writes::default(), held))
    }

    fn framing(&mut self, end: usize, record: (&Push, &Writes, &[storage::room::Framed])) -> usize {
        let framed = self.framed_only(end, record);
        self.pump();
        framed
    }

    /// [`Self::framing`], nothing delivered.
    fn framed_only(
        &mut self,
        end: usize,
        (record, written, held): (&Push, &Writes, &[storage::room::Framed]),
    ) -> usize {
        let mut framed = 0;
        self.principals += 1;
        let principal = Principal {
            writer: [0; 17],
            counter: self.principals,
        };
        let left = self.left.get(end).cloned().unwrap_or_default();
        let signer = self
            .authors
            .get(end)
            .and_then(|author| seal::Seed::take(seed(*author)));
        if let Some(stream) = self.ends.get_mut(end)
            && let Some(signer) = signer
        {
            super::framed(stream, |event, stream| {
                frames(
                    event,
                    &[stream],
                    (record, written, held),
                    &|_, table, id, _| Ok((table == NOTES && !left.contains(id)) || table == SPACES),
                    &mut |_, stream, order, named| {
                        framed += named.len();
                        stream
                            .framing(order, named, principal, &mut |digest| signer.roomed(digest))
                            .map(|frame| frame.header.digest)
                    },
                )
            });
        }
        framed
    }

    fn pump(&mut self) {
        self.pump_counted();
    }

    /// [`Self::pump`]: the messages the reading end took and the store commits they made.
    fn pump_counted(&mut self) -> (u64, u64) {
        let (mut taken, mut commits) = (0, 0);
        loop {
            let mut sent = Vec::new();
            for (from, end) in self.ends.iter_mut().enumerate() {
                let effects: Vec<Out> = end.effects().collect();
                for effect in effects {
                    if let Out::Send { link, message } = effect {
                        sent.push((from, link, end.encode(&message)));
                    }
                }
            }
            if sent.is_empty() {
                return (taken, commits);
            }
            for (from, link, bytes) in sent {
                let to = usize::try_from(link).unwrap_or(usize::MAX).wrapping_sub(1);
                let at = u32::try_from(from + 1).unwrap_or(0);
                let before = storage::COMMITS.load(std::sync::atomic::Ordering::Relaxed);
                if let Some(end) = self.ends.get_mut(to) {
                    drop(end.bytes(at, &bytes).expect("room event"));
                }
                if to == 0 {
                    taken += 1;
                    commits += storage::COMMITS.load(std::sync::atomic::Ordering::Relaxed) - before;
                }
            }
        }
    }

    /// The turn's step the core takes beside the events, which render in their own commits:
    /// `again` (rows an answer landed under or a reopen left) rendered whole, and the rows that
    /// left `switched` showing the room's frames again (`Rooms::show`); the rows and cells the
    /// events rendered since the last call.
    fn show(
        &mut self,
        again: &BTreeSet<(String, String)>,
        switched: &BTreeSet<String>,
    ) -> Ran<(usize, usize)> {
        let mut again = again.clone();
        if self.unswitched.iter().any(|id| !switched.contains(id)) {
            again.extend(self.reader.rooms().unswitch().map_err(held)?);
        }
        self.unswitched.clone_from(switched);
        let Some(end) = self.ends.first_mut() else {
            return Ok((0, 0));
        };
        if !again.is_empty() {
            drop(end.again(&again).map_err(held)?);
        }
        let (read, counts) = (self.read, end.counts);
        self.read = counts;
        self.offered += usize::try_from(counts.offered - read.offered).unwrap_or(usize::MAX);
        Ok((
            usize::try_from(counts.rows - read.rows).unwrap_or(usize::MAX),
            usize::try_from(counts.cells - read.cells).unwrap_or(usize::MAX),
        ))
    }

    fn author(&self, end: usize) -> Author {
        self.authors
            .get(end)
            .copied()
            .unwrap_or_else(|| author(u8::try_from(end + 1).unwrap_or(0)))
    }

    /// `end`'s deployment answered the record it framed at `turn` rejected: `end` takes it as
    /// its own record's answer (`kernel::Rooms::settled`), its device key signing the `rejected`
    /// that every other end takes off the wire (docs/spec/sync/peers.yaml, Released).
    fn reject(&mut self, end: usize, turn: u32) {
        let author = self.author(end);
        let signer = seal::Seed::take(seed(author));
        if let Some(stream) = self.ends.get_mut(end)
            && let Some(signer) = signer
            && let Some((header, _)) = stream
                .room(|room| {
                    room.header(author, turn)
                        .map(|(header, signature)| (header.clone(), *signature))
                })
                .flatten()
        {
            let principal = Principal {
                writer: header.writer,
                counter: header.counter,
            };
            drop(
                stream
                    .rejected(principal, &mut |statement| signer.said(statement))
                    .expect("room event"),
            );
        }
        self.pump();
    }

    /// What the co-member (end 1) reads of `field` of row `id`: the value of the reading end's
    /// write standing there, none where none does.
    fn far(&mut self, id: &str, field: &str) -> Option<String> {
        self.far_of(NOTES, id, field)
    }

    /// [`Self::far`] of row `id` of `table`.
    fn far_of(&mut self, table: &str, id: &str, field: &str) -> Option<String> {
        let again = BTreeSet::from([(table.to_owned(), id.to_owned())]);
        let end = self.ends.get_mut(1)?;
        end.shown(&again, &|_, _| false)
            .expect("read shown room rows")
            .into_iter()
            .filter(|(_, row, _)| row == id)
            .flat_map(|(_, _, cells)| cells)
            .find_map(|(at, shown)| match shown {
                storage::room::Shown::Value(Some(Value::String(text))) if at == field => Some(text),
                _ => None,
            })
    }
}

/// An in-memory store under the room's schema.
fn memory() -> Arc<EmbeddedStore> {
    let store = super::memory();
    drop(store.migration().prepare(&schema()));
    store
}

/// The title the reading end's query reads of row `id`, none where it holds no row.
fn title(store: &EmbeddedStore, id: &str) -> Ran<Option<String>> {
    Ok(store
        .doc()
        .image(NOTES, id)
        .map_err(held)?
        .and_then(|row| match row {
            Value::Object(fields) => match fields.get(TITLE) {
                Some(Value::String(title)) => Some(title.clone()),
                _ => None,
            },
            _ => None,
        }))
}

fn expect(failed: &mut Vec<String>, check: &str, got: Option<&str>, want: Option<&str>) {
    if got == want {
        println!("queried {check}: green");
    } else {
        println!(
            "queried {check}: red, read {}, want {}",
            got.unwrap_or("no row"),
            want.unwrap_or("no row")
        );
        failed.push(check.to_owned());
    }
}

fn history(dir: &Path) -> Ran<Vec<String>> {
    let db = dir.join("queried.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let (x, y, z) = (row(0), row(1), row(2));
    let (owned, unchanged, crashed) = (row(3), row(4), row(5));
    land(&store, &[(&x, "base"), (&y, "y0"), (&z, "z0")], 1)?;
    land(&store, &[(&owned, "w0")], 5)?;
    land(&store, &[(&unchanged, "v0")], 6)?;
    land(&store, &[(&crashed, "u0")], 7)?;
    let mut room = Room::new(&store, 2);
    let mut failed = Vec::new();
    let none = BTreeSet::new();
    let mut read =
        |room: &mut Room, again: &BTreeSet<(String, String)>, check: &str, id: &str, want: &str| {
            room.show(again, &room.switched.clone())?;
            expect(
                &mut failed,
                check,
                title(&store, id)?.as_deref(),
                Some(want),
            );
            Ok::<(), String>(())
        };

    room.write(1, vec![edit(&x, "a1")]);
    read(&mut room, &none, "shown", &x, "a1")?;
    land(&store, &[(&x, "srv")], 2)?;
    room.switched.insert(x.clone());
    read(&mut room, &none, "switched", &x, "srv")?;
    let again: BTreeSet<(String, String)> = std::mem::take(&mut room.switched)
        .into_iter()
        .map(|id| (NOTES.to_owned(), id))
        .collect();
    read(&mut room, &again, "replaced", &x, "a1")?;
    room.write(1, vec![edit(&x, "a2")]);
    read(&mut room, &none, "ranked", &x, "a2")?;
    room.reject(1, 1);
    read(&mut room, &none, "rejected later", &x, "a1")?;
    room.reject(1, 0);
    read(&mut room, &none, "rejected all", &x, "srv")?;
    room.write(1, vec![edit(&x, "a3")]);
    read(&mut room, &none, "shown again", &x, "a3")?;
    let (record, written) = queued(&store, &x, (TITLE, "b1"), "own")?;
    room.committed(0, (&record, &written));
    read(&mut room, &none, "own", &x, "b1")?;
    room.reject(1, 2);
    read(&mut room, &none, "own kept", &x, "b1")?;
    hidden(&store, &mut room, &mut failed, &y, &z)?;

    let mut read = |room: &mut Room, reopened: bool, check: &str, id: &str, want: &str| {
        let again = if reopened {
            BTreeSet::from([(NOTES.to_owned(), id.to_owned())])
        } else {
            BTreeSet::new()
        };
        room.show(&again, &room.switched.clone())?;
        expect(
            &mut failed,
            check,
            title(&store, id)?.as_deref(),
            Some(want),
        );
        Ok::<(), String>(())
    };
    let (record, written) = queued(&store, &owned, (TITLE, "c1"), "own-c1")?;
    room.committed(0, (&record, &written));
    room.write(1, vec![edit(&owned, "a5")]);
    read(&mut room, false, "under shown", &owned, "a5")?;
    room.reject(1, 6);
    read(&mut room, false, "own under", &owned, "c1")?;
    room.write(1, vec![edit(&owned, "a6")]);
    read(&mut room, false, "other shown", &owned, "a6")?;
    let (record, written) = queued(&store, &owned, ("tag", "t2"), "own-t2")?;
    room.committed(0, (&record, &written));
    read(&mut room, false, "other kept", &owned, "a6")?;
    room.reject(1, 7);
    read(&mut room, false, "own other field", &owned, "c1")?;

    room.write(1, vec![edit(&unchanged, "a7")]);
    read(&mut room, false, "unchanged shown", &unchanged, "a7")?;
    land(&store, &[(&unchanged, "v0")], 6)?;
    room.switched.insert(unchanged.clone());
    read(&mut room, false, "landed unchanged", &unchanged, "v0")?;

    room.write(1, vec![edit(&crashed, "a8")]);
    read(&mut room, false, "crash shown", &crashed, "a8")?;
    page(&store, &[(&crashed, "u1")], 8)?;
    read(&mut room, true, "reopened", &crashed, "a8")?;
    room.reject(1, 9);
    read(&mut room, false, "crash rejected", &crashed, "u1")?;
    inserted(&store, &mut room, &mut failed)?;
    summed(&store, &mut room, &mut failed, &x)?;
    Ok(failed)
}

/// What the reading end's query reads of the audience row's `field`.
fn spaced(store: &EmbeddedStore, field: &str) -> Ran<Option<String>> {
    Ok(store
        .doc()
        .image(SPACES, &bench_trace::fixture::minted(SPACES, 0))
        .map_err(held)?
        .and_then(|row| match row {
            Value::Object(fields) => match fields.get(field) {
                Some(Value::String(text)) => Some(text.clone()),
                _ => None,
            },
            _ => None,
        }))
}

/// `audience`: the audience row is its own room's row (docs/spec/sync/peers.yaml, Projected):
/// landed online, then a co-member's offline edit of its title shows at the reading end, and the
/// reading end's own offline edit of its tag, framed into the room, is what the co-member reads.
fn audience(dir: &Path) -> Ran<Vec<String>> {
    let db = dir.join("audience.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = &Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let mut room = Room::new(store, 2);
    let failed = &mut Vec::new();
    let space = bench_trace::fixture::minted(SPACES, 0);
    page_of(store, SPACES, &[(&space, "s0")], 1)?;
    store.rooms().landed(SPACES, &space, false).map_err(held)?;
    room.write(1, vec![edit_of(SPACES, &space, "s1")]);
    expect(
        failed,
        "audience shown",
        spaced(store, TITLE)?.as_deref(),
        Some("s1"),
    );
    let (record, written) = queued_in(store, (SPACES, &space), ("tag", "a1"), "own-audience")?;
    room.committed(0, (&record, &written));
    expect(
        failed,
        "audience own",
        spaced(store, "tag")?.as_deref(),
        Some("a1"),
    );
    expect(
        failed,
        "audience framed",
        room.far_of(SPACES, &space, "tag").as_deref(),
        Some("a1"),
    );
    Ok(std::mem::take(failed))
}

/// A co-member's insert of a row this end lacks, its edit and its delete.
fn inserted(store: &EmbeddedStore, room: &mut Room, failed: &mut Vec<String>) -> Ran<()> {
    let (none, switched) = (BTreeSet::new(), BTreeSet::new());
    let w = row(7);
    room.counter += 1;
    let mut record = push(vec![edit(&w, "n1")], room.counter);
    record.inserts.push(Insert {
        table: NOTES.to_owned(),
        local_id: w.clone(),
    });
    room.framed(1, &record);
    room.show(&none, &switched)?;
    expect(failed, "inserted", title(store, &w)?.as_deref(), Some("n1"));
    room.write(1, vec![edit(&w, "n2")]);
    expect(
        failed,
        "inserted edited",
        title(store, &w)?.as_deref(),
        Some("n2"),
    );
    let hosted = row(8);
    let author = room.author(1);
    let next = room
        .ends
        .first_mut()
        .and_then(|end| {
            end.room(storage::room::Room::vector)
                .unwrap_or_default()
                .into_iter()
                .find(|(held, _)| *held == author)
        })
        .map_or(0, |(_, next)| next);
    let reference = room.ends.first_mut().and_then(|end| {
        end.room(|room| {
            room.header(author, next.saturating_sub(2))
                .map(|(header, _)| header.reference())
        })
        .flatten()
    });
    land(store, &[(&hosted, "n2")], 9)?;
    let mut marks = Marks::default();
    marks.take(&scope(), author, next.saturating_sub(1));
    if let Some(end) = room.ends.first_mut() {
        drop(
            end.land(&[(
                NOTES,
                &hosted,
                &[(
                    String::new(),
                    marks,
                    [(TITLE.to_owned(), reference), ("tag".to_owned(), reference)].to_vec(),
                    None,
                )],
            )])
            .map_err(|error| error.to_string())?,
        );
    }
    room.show(&none, &BTreeSet::from([hosted.clone()]))?;
    expect(
        failed,
        "inserted landed",
        title(store, &hosted)?.as_deref(),
        Some("n2"),
    );
    expect(
        failed,
        "inserted retired",
        title(store, &w)?.as_deref(),
        None,
    );
    room.write(
        1,
        vec![Image::Deleted {
            table: NOTES.to_owned(),
            row_id: w.clone(),
        }],
    );
    room.show(&none, &switched)?;
    expect(
        failed,
        "inserted deleted",
        title(store, &w)?.as_deref(),
        None,
    );
    Ok(())
}

/// The count `n` of row `id` as the reading end's query reads it.
fn count(store: &EmbeddedStore, id: &str) -> Ran<Option<String>> {
    Ok(store
        .doc()
        .image(NOTES, id)
        .map_err(held)?
        .and_then(|row| match row {
            Value::Object(fields) => fields.get("n").map(|n| format!("{n:?}")),
            _ => None,
        }))
}

/// A co-member's `+2` to the count `n` of row `id`, framed as the sum of its differences, then
/// rejected.
fn summed(store: &EmbeddedStore, room: &mut Room, failed: &mut Vec<String>, id: &str) -> Ran<()> {
    let add = sequence::fold::Row {
        writer: sequence::Writer([9; sequence::WRITER]),
        counter: 1,
        stamp: 0,
        frontier: sequence::fold::Frontier::default(),
        ops: vec![sequence::fold::Op {
            path: Vec::new(),
            form: sequence::fold::Form::Count { diff: 2 },
        }],
    };
    room.counter += 1;
    let mut record = push(Vec::new(), room.counter);
    record.fields.push(FieldRow {
        table: NOTES.to_owned(),
        row_id: id.to_owned(),
        field: "n".to_owned(),
        row: add.encode(),
        digest: String::new(),
        argument: None,
        expected: None,
    });
    room.framed(1, &record);
    let want = format!("{:?}", Value::Float64(2.0));
    expect(failed, "summed", count(store, id)?.as_deref(), Some(&want));
    room.reject(1, 13);
    expect(
        failed,
        "summed rejected",
        count(store, id)?.as_deref(),
        None,
    );
    Ok(())
}

/// The reading end (account 1) and two co-members (accounts 2 and 3), each a note's store whose
/// row holds none of `shape`'s field, each co-member a writer of its own; the field is optional, so
/// a co-member's first row of it files with no landing (docs/spec/fields/disclosure.yaml, Absent).
fn notes(dir: &Path, tag: &str, shape: Shape) -> Ran<Vec<Note>> {
    let mut notes = Vec::new();
    for end in 0..3_u8 {
        let at = dir.join(format!("{tag}-{end}"));
        std::fs::create_dir_all(&at).map_err(|error| error.to_string())?;
        let mut note = Note::new(&at, u32::from(end), shape)?;
        for _ in 0..end {
            note = note.cut()?;
        }
        notes.push(note);
    }
    Ok(notes)
}

/// A record of `note`'s field-log row `row`, as its commit pushes it.
fn fielded(note: &Note, row: &sequence::fold::Row, counter: u64) -> Push {
    let (table, row_id, field) = note.place();
    let mut record = push(Vec::new(), counter);
    record.fields.push(FieldRow {
        table,
        row_id,
        field,
        row: row.encode(),
        digest: String::new(),
        argument: None,
        expected: None,
    });
    record
}

/// The reading end of `notes` holding the rows `rows`, account 2's at index 0 and account 3's at
/// 1, framed in `order`: its room.
fn render(notes: &[Note], rows: &[sequence::fold::Row], order: [usize; 2]) -> Ran<Room> {
    let reader = notes.first().ok_or("queried: no reading end")?;
    let mut room = Room::new(&reader.store, 3);
    for end in order {
        let (Some(note), Some(row)) = (notes.get(end + 1), rows.get(end)) else {
            continue;
        };
        room.counter += 1;
        let record = fielded(note, row, room.counter);
        room.framed(end + 1, &record);
    }
    Ok(room)
}

/// What [`logged`] read: the first reading end's value, the second's, and the rows the first
/// asked once account 2's frame was rejected.
struct Logged {
    first: Value,
    second: Value,
    asked: usize,
}

/// `shape`'s field: account 2's write of `edits[0]` and account 3's of `edits[1]`, concurrent,
/// reaching one reading end in that order and another in the opposite; then account 2's frame
/// rejected at the first.
fn logged(dir: &Path, shape: Shape, edits: [Value; 2]) -> Ran<Logged> {
    let tag = shape.field();
    let mut first = notes(dir, &format!("{tag}-a"), shape)?;
    let second = notes(dir, &format!("{tag}-b"), shape)?;
    let mut rows = Vec::new();
    for (end, edit) in edits.into_iter().enumerate() {
        let note = first
            .get_mut(end + 1)
            .ok_or_else(|| "queried: no co-member".to_owned())?;
        let sent = note.put(edit)?;
        rows.push(
            sent.row
                .ok_or_else(|| "queried: an edit carried no row".to_owned())?,
        );
    }
    let mut room = render(&first, &rows, [0, 1])?;
    let one = first
        .first()
        .ok_or_else(|| "queried: no reading end".to_owned())?;
    let read = one.value()?;
    room.reject(1, 0);
    let asked = one.store.fields().asking(16).map_err(held)?.len();
    render(&second, &rows, [1, 0])?;
    let two = second
        .first()
        .ok_or_else(|| "queried: no reading end".to_owned())?;
    Ok(Logged {
        first: read,
        second: two.value()?,
        asked,
    })
}

/// The logged check for a list of texts.
fn fields(dir: &Path, failed: &mut Vec<String>) -> Ran<()> {
    let item = |text: &str| {
        Value::Object(Object::from([(
            "text".to_owned(),
            Value::String(text.to_owned()),
        )]))
    };
    let cases = [(
        Shape::Items,
        [Value::Array(vec![item("a")]), Value::Array(vec![item("b")])],
        ["a,b", "b,a"],
    )];
    for (shape, edits, both) in cases {
        let name = shape.field();
        let logged = logged(dir, shape, edits)?;
        let spelled = |value: &Value| match value {
            Value::Array(items) => items.iter().map(texted).collect::<Vec<_>>().join(","),
            _ => texted(value),
        };
        let (first, second) = (spelled(&logged.first), spelled(&logged.second));
        let want = both
            .iter()
            .find(|want| **want == first)
            .or_else(|| both.first())
            .copied();
        expect(
            failed,
            &format!("logged {name}"),
            Some(first.as_str()),
            want,
        );
        expect(
            failed,
            &format!("logged {name} order-free"),
            Some(second.as_str()),
            Some(first.as_str()),
        );
        expect(
            failed,
            &format!("logged {name} asked"),
            Some(if logged.asked > 0 {
                "asked"
            } else {
                "not asked"
            }),
            Some("asked"),
        );
    }
    Ok(())
}

/// A co-member's delete of `y` and move of `z` out of the room, each hiding the row; the delete's
/// rejection bringing it back.
fn hidden(
    store: &EmbeddedStore,
    room: &mut Room,
    failed: &mut Vec<String>,
    y: &str,
    z: &str,
) -> Ran<()> {
    room.write(
        1,
        vec![Image::Deleted {
            table: NOTES.to_owned(),
            row_id: y.to_owned(),
        }],
    );
    expect(failed, "deleted", title(store, y)?.as_deref(), None);
    room.reject(1, 3);
    expect(
        failed,
        "deleted rejected",
        title(store, y)?.as_deref(),
        Some("y0"),
    );

    room.write(1, vec![edit(z, "z1")]);
    expect(
        failed,
        "moved before",
        title(store, z)?.as_deref(),
        Some("z1"),
    );
    if let Some(left) = room.left.get_mut(1) {
        left.insert(z.to_owned());
    }
    room.write(1, vec![edit(z, "z2")]);
    expect(
        failed,
        "withheld held until landed",
        title(store, z)?.as_deref(),
        Some("z1"),
    );
    let mover = room.author(1);
    let departed = room
        .ends
        .get(1)
        .and_then(|end| end.room(storage::room::Room::vector))
        .unwrap_or_default()
        .into_iter()
        .find(|(author, _)| *author == mover)
        .map_or(0, |(_, past)| past.saturating_sub(1));
    withhold(store, &[(y, "y0")], z, 1)?;
    let mut marks = Marks::default();
    marks.take(&scope(), mover, departed);
    if let Some(end) = room.ends.first_mut() {
        drop(
            end.land(&[(NOTES, z, &[(String::new(), marks, Vec::new(), None)])])
                .map_err(|error| error.to_string())?,
        );
    }
    expect(failed, "withheld", title(store, z)?.as_deref(), None);
    let unstored = store.remote().doc().unstored(NOTES, z).map_err(held)?;
    expect(
        failed,
        "withheld pending",
        Some(if unstored { "withheld" } else { "readable" }),
        Some("withheld"),
    );
    Ok(())
}

/// This end's own record `mutation` patching `field` of row `id` to `title`, committed by its run:
/// the push the store queued and what its run wrote, as the core reads them to frame it.
fn queued(
    store: &EmbeddedStore,
    id: &str,
    (field, title): (&str, &str),
    mutation: &str,
) -> Ran<(Push, Writes)> {
    queued_in(store, (NOTES, id), (field, title), mutation)
}

/// [`queued`] of row `id` of `table`.
fn queued_in(
    store: &EmbeddedStore,
    (table, id): (&str, &str),
    (field, title): (&str, &str),
    mutation: &str,
) -> Ran<(Push, Writes)> {
    use storage::{RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite};
    store
        .run()
        .start(RunStart {
            device: false,
            args: Some(Value::Object(Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: mutation.to_owned(),
                function: "notes:edit".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: Vec::new(),
            }),
        })
        .map_err(held)?;
    let patch = Object::from([(field.to_owned(), Value::String(title.to_owned()))]);
    store
        .run()
        .write(
            &RunWrite::Patch {
                table: table.to_owned(),
                id: id.to_owned(),
                unset: Vec::new(),
                time: None,
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
            },
            &Value::Object(patch).encode(),
        )
        .map_err(held)?;
    let mut queued = None;
    store
        .run()
        .projected(
            RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            },
            &mut |event, mutation, written| {
                queued = event.push(mutation, written)?;
                Ok(())
            },
        )
        .map_err(held)?;
    queued.ok_or_else(|| format!("{mutation} queued no push"))
}

/// A co-member's write of `field` alone of row `id`.
fn set(id: &str, field: &str, value: &str) -> Image {
    Image::Value {
        table: NOTES.to_owned(),
        row_id: id.to_owned(),
        value: Value::Object(Object::from([(
            field.to_owned(),
            Value::String(value.to_owned()),
        )])),
        collaborative: Vec::new(),
        creation_time: 1.0,
    }
}

/// The plain field `field` of row `id` as the reading end's query reads it.
fn read(store: &EmbeddedStore, id: &str, field: &str) -> Ran<Option<String>> {
    Ok(store
        .doc()
        .image(NOTES, id)
        .map_err(held)?
        .and_then(|row| match row {
            Value::Object(fields) => match fields.get(field) {
                Some(Value::String(text)) => Some(text.clone()),
                _ => None,
            },
            _ => None,
        }))
}

/// The settlement of this end's record `push`.
fn settle(store: &EmbeddedStore, push: &Push, outcome: RemoteSettlementOutcome) -> Ran<()> {
    let rows = match &outcome {
        RemoteSettlementOutcome::Applied { .. } => SettledRows::Stamped {
            stamp: 1,
            refused: Vec::new(),
            archives: false,
        },
        RemoteSettlementOutcome::Rejected { .. } => SettledRows::Refused {
            data: None,
            reclaimed: false,
        },
    };
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: &push.mutation_id,
            expected_commit_seq: push.commit_seq,
            now_ms: 1,
            outcome,
            rows: Some(rows),
            observed: None,
        })
        .map_err(held)?;
    Ok(())
}

/// What an own record frames and settles by: the fields its run wrote, never the rest of the row
/// its after-image holds (docs/spec/sync/peers.yaml, Effects; docs/spec/sync/pages.yaml, Applied).
/// One history, the co-member account 2:
///
/// - **settled foreign**: this end's patches of `tag`, the first before the co-member's `title`
///   shows and the next over it, apply with answers not carrying the row; the co-member's frame is
///   rejected, then this end's later record of the row: the row restored is the deployment's
///   title, never the co-member's;
/// - **patch claims**: this end's patch of `title`, framed over the co-member's earlier edit of
///   `tag` it had not yet rendered, leaves `tag` the co-member's; **patch framed**: the co-member
///   reads the patched title;
/// - **own equal**: this end's write of the value the co-member's standing write set, the
///   co-member's frame then rejected: the co-member still reads this end's write.
fn written(dir: &Path) -> Ran<Vec<String>> {
    let db = dir.join("written.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let (settled, patched, equal) = (row(8), row(9), row(10));
    land(
        &store,
        &[(&settled, "s0"), (&patched, "p0"), (&equal, "q0")],
        1,
    )?;
    let mut room = Room::new(&store, 2);
    let mut failed = Vec::new();

    let (first, wrote) = queued(&store, &settled, ("tag", "t6"), "first")?;
    room.committed(0, (&first, &wrote));
    room.write(1, vec![set(&settled, TITLE, "f5")]);
    let (applied, wrote) = queued(&store, &settled, ("tag", "t7"), "applied")?;
    room.committed(0, (&applied, &wrote));
    let (later, wrote) = queued(&store, &settled, ("tag", "t8"), "later")?;
    room.committed(0, (&later, &wrote));
    for push in [&first, &applied] {
        settle(
            &store,
            push,
            RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                dropped: Vec::new(),
                schedules: Vec::new(),
                projections: Vec::new(),
                revisions: Arc::from(Vec::new()),
                committed_at: Some(10),
            },
        )?;
    }
    room.reject(1, 0);
    settle(
        &store,
        &later,
        RemoteSettlementOutcome::Rejected {
            rejection: Rejection::Rejected,
            schedules: Vec::new(),
            targets: vec![RemoteRowTarget {
                table: NOTES,
                local_document_id: settled.as_str().into(),
                retain: false,
            }],
            projections: Vec::new(),
        },
    )?;
    expect(
        &mut failed,
        "settled foreign",
        read(&store, &settled, TITLE)?.as_deref(),
        Some("s0"),
    );

    room.write(1, vec![set(&patched, "tag", "tb")]);
    let (patch, wrote) = queued(&store, &patched, (TITLE, "pa"), "patch")?;
    let framed = room.committed(0, (&patch, &wrote));
    println!("queried patch framed {framed} write(s) of the row's 2 plain fields");
    expect(
        &mut failed,
        "patch claims",
        read(&store, &patched, "tag")?.as_deref(),
        Some("tb"),
    );
    expect(
        &mut failed,
        "patch framed",
        room.far(&patched, TITLE).as_deref(),
        Some("pa"),
    );

    room.write(1, vec![set(&equal, TITLE, "e5")]);
    let (same, wrote) = queued(&store, &equal, (TITLE, "e5"), "equal")?;
    room.committed(0, (&same, &wrote));
    room.reject(1, 2);
    expect(
        &mut failed,
        "own equal",
        room.far(&equal, TITLE).as_deref(),
        Some("e5"),
    );
    expect(
        &mut failed,
        "own equal render",
        read(&store, &equal, TITLE)?.as_deref(),
        Some("e5"),
    );
    Ok(failed)
}

/// This end's record inserting space `space` and note `note`, which names it, as the notes demo's
/// `pages:create` inserts a page and its `meta`.
fn created(store: &EmbeddedStore, (space, note): (&str, &str)) -> Ran<(Push, Writes)> {
    use storage::{RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite};
    store
        .run()
        .start(RunStart {
            device: false,
            args: Some(Value::Object(Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: "refiled".to_owned(),
                function: "pages:create".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: Vec::new(),
            }),
        })
        .map_err(held)?;
    for (table, id, fields) in [
        (
            SPACES,
            space,
            Object::from([(TITLE.to_owned(), Value::String("s".to_owned()))]),
        ),
        (
            NOTES,
            note,
            Object::from([
                (TITLE.to_owned(), Value::String("n".to_owned())),
                ("space".to_owned(), Value::String(space.to_owned())),
            ]),
        ),
    ] {
        store
            .run()
            .write(
                &RunWrite::Insert {
                    table: table.to_owned(),
                    id: id.to_owned(),
                    root: true,
                },
                RunRoom {
                    read: usize::MAX,
                    written: usize::MAX,
                },
                &Value::Object(fields).encode(),
            )
            .map_err(held)?;
    }
    let mut queued = None;
    store
        .run()
        .projected(
            RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            },
            &mut |event, mutation, written| {
                queued = event.push(mutation, written)?;
                Ok(())
            },
        )
        .map_err(held)?;
    queued.ok_or_else(|| "refiled queued no push".to_owned())
}

/// **refiled**: this end's own record inserts a space and a note naming it by the id the device
/// minted, as the notes demo's `pages:create` inserts a page and its `meta`; the record frames
/// into the room, settles, which files both rows' pairs and leaves each under the id it was
/// minted under (docs/spec/storage/ids.md, First, Settled), and the session opens again and
/// renders the frame. A read of the note by its space's index at the space's minted id finds it
/// under its minted id, as `meta`'s `by_page` read does offline: a render names a row this device
/// inserted by the id the store files it under, the one the frame carries.
fn refiled(dir: &Path) -> Ran<Vec<String>> {
    use storage::{Bound, ColValue, Order, ReadSpec, RemoteIdMap};
    let db = dir.join("refiled.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    let mut indexed = schema();
    for table in &mut indexed.tables {
        if table.name == NOTES {
            let mut def = (**table).clone();
            def.columns = vec![ColumnDef {
                name: "space".to_owned(),
                field: Some("space".to_owned()),
            }];
            def.indexes = vec![IndexDef {
                name: "by_space".to_owned(),
                fields: vec!["space".to_owned()],
                columns: None,
            }];
            *table = Arc::new(def);
        }
    }
    store.migration().prepare(&indexed).map_err(held)?;
    let mut room = Room::new(&store, 2);
    let (space, note) = (bench_trace::fixture::minted(SPACES, 0), row(0));
    let (hosted_space, hosted_note) = (
        bench_trace::fixture::convex_id(800_000),
        bench_trace::fixture::convex_id(800_001),
    );
    let (record, wrote) = created(&store, (&space, &note))?;
    room.committed(0, (&record, &wrote));
    settle(
        &store,
        &record,
        RemoteSettlementOutcome::Applied {
            ids: vec![
                RemoteIdMap {
                    table: SPACES.to_owned(),
                    server_document_id: hosted_space,
                    local_document_id: space.clone(),
                },
                RemoteIdMap {
                    table: NOTES.to_owned(),
                    server_document_id: hosted_note.clone(),
                    local_document_id: note.clone(),
                },
            ],
            dropped: Vec::new(),
            schedules: Vec::new(),
            projections: Vec::new(),
            revisions: Arc::from(Vec::new()),
            committed_at: Some(10),
        },
    )?;
    room.reopen()?;
    room.show(
        &BTreeSet::from([
            (NOTES.to_owned(), note.clone()),
            (NOTES.to_owned(), hosted_note),
        ]),
        &BTreeSet::new(),
    )?;
    let (found, _) = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: NOTES.to_owned(),
            index: Some("by_space".to_owned()),
            bounds: Some(vec![Bound::Eq {
                value: ColValue::Text(space.clone()),
            }]),
            order: Order::Asc,
            page_size: Some(4),
            resume_after_key: None,
        })
        .map_err(held)?;
    let mut ids = Vec::new();
    for document in found.iter() {
        ids.push(
            document
                .id()
                .map_err(|error| error.to_string())?
                .into_owned(),
        );
    }
    let mut failed = Vec::new();
    expect(
        &mut failed,
        "refiled",
        ids.first().map(String::as_str),
        Some(note.as_str()),
    );
    expect(
        &mut failed,
        "refiled named",
        read(&store, &note, "space")?.as_deref(),
        Some(space.as_str()),
    );
    Ok(failed)
}

/// **refused own** and **refused foreign**: a refused record leaves the room's order by the real
/// path alone, its author's settle and the verdict it signs.
fn refused(dir: &Path) -> Ran<Vec<String>> {
    let db = dir.join("refused.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let (own, foreign) = (row(21), row(22));
    land(&store, &[(&own, "q0"), (&foreign, "p0")], 1)?;
    let mut room = Room::new(&store, 2);
    let mut failed = Vec::new();
    let (push, wrote) = queued(&store, &own, (TITLE, "q1"), "refused-own")?;
    room.committed(0, (&push, &wrote));
    refuse(&store, &push, &own, true)?;
    room.reject(0, 0);
    let again = BTreeSet::from([(NOTES.to_owned(), own.clone())]);
    room.show(&again, &room.switched.clone())?;
    expect(
        &mut failed,
        "refused own offline",
        title(&store, &own)?.as_deref(),
        Some("q0"),
    );
    land(&store, &[(&own, "q0")], 3)?;
    room.switched.insert(own.clone());
    room.show(&again, &room.switched.clone())?;
    expect(
        &mut failed,
        "refused own online",
        title(&store, &own)?.as_deref(),
        Some("q0"),
    );
    room.write(1, vec![edit(&foreign, "f1")]);
    room.reject(1, 0);
    land(&store, &[(&foreign, "p0")], 4)?;
    room.switched.insert(foreign.clone());
    let again = BTreeSet::from([(NOTES.to_owned(), foreign.clone())]);
    room.show(&again, &room.switched.clone())?;
    expect(
        &mut failed,
        "refused foreign online",
        title(&store, &foreign)?.as_deref(),
        Some("p0"),
    );
    let offline: BTreeSet<(String, String)> = std::mem::take(&mut room.switched)
        .into_iter()
        .map(|id| (NOTES.to_owned(), id))
        .collect();
    room.show(&offline, &room.switched.clone())?;
    expect(
        &mut failed,
        "refused foreign offline again",
        title(&store, &foreign)?.as_deref(),
        Some("p0"),
    );
    room.reopen()?;
    let rows: BTreeSet<(String, String)> = BTreeSet::new();
    room.show(&rows, &BTreeSet::new())?;
    expect(
        &mut failed,
        "refused foreign reopened",
        title(&store, &foreign)?.as_deref(),
        Some("p0"),
    );
    Ok(failed)
}

/// The settlement of this end's record `push` as rejected, its row `id` named, its revision kept
/// where `retain`.
fn refuse(store: &EmbeddedStore, push: &Push, id: &str, retain: bool) -> Ran<()> {
    settle(
        store,
        push,
        RemoteSettlementOutcome::Rejected {
            rejection: Rejection::Rejected,
            schedules: Vec::new(),
            targets: vec![RemoteRowTarget {
                table: NOTES,
                local_document_id: id.into(),
                retain,
            }],
            projections: Vec::new(),
        },
    )
}

/// The settlement of this end's record `push` as applied, its answer carrying no row.
fn apply(store: &EmbeddedStore, push: &Push) -> Ran<()> {
    settle(
        store,
        push,
        RemoteSettlementOutcome::Applied {
            ids: Vec::new(),
            dropped: Vec::new(),
            schedules: Vec::new(),
            projections: Vec::new(),
            revisions: Arc::from(Vec::new()),
            committed_at: Some(10),
        },
    )
}

/// `field` of the revision the rejection of `mutation` kept of row `id`, none where it kept none
/// (`snapshot.rs`, `refused_rev_id`; `revision.rs`, `rev_local_id`).
fn archived(store: &EmbeddedStore, mutation: &str, id: &str, field: &str) -> Ran<Option<String>> {
    let mut hasher = Hasher::new(Domain::REFUSED);
    hasher
        .bytes(mutation.as_bytes())
        .bytes(NOTES.as_bytes())
        .bytes(id.as_bytes());
    let digest = hasher.finish();
    let mut rev_id = "archive:".to_owned();
    for &byte in &digest[..16] {
        Hex::push(&mut rev_id, byte);
    }
    let mut bits = [0; 16];
    bits.copy_from_slice(&Domain::REVISION_ROW.hash(rev_id.as_bytes())[..16]);
    let row = Minted {
        table: REVISIONS,
        bits,
    }
    .text();
    let Some(Value::Object(revision)) = store.doc().image(REVISIONS, &row).map_err(held)? else {
        return Ok(None);
    };
    let Some(Value::Bytes(bytes)) = revision.get("value") else {
        return Ok(None);
    };
    Ok(match Value::decode(bytes) {
        Ok(Value::Object(row)) => match row.get(field) {
            Some(Value::String(text)) => Some(text.clone()),
            _ => None,
        },
        _ => None,
    })
}

/// The view as a function of the landed copy and the standing writes (R1-R4,
/// R7, R9), each its own history, the co-member account 2:
///
/// - **settled foreign other order**: the co-member's `title` shows first, then this end's patches
///   of `tag`, the first applied with an answer not carrying the row, the later rejected after the
///   co-member's frame is: the row is the deployment's title, the landed copy never the rendered
///   row;
/// - **archive foreign**: this end's patch of `title`, over the co-member's `tag` and outranked by
///   its later `title`, is rejected: its revision holds the landed `tag`, never the co-member's
///   (Archive); **archive own**: and this end's title; **archive shown**: the row shows the
///   co-member's;
/// - **delete over delete**: the co-member deletes a row, then this account's other device does:
///   the row stays gone, and stays gone once the co-member's delete is rejected;
/// - **crash render**: a co-member's frame kept by the reading end, which then stops before its
///   render; reopened from the frames it kept, the row shows it.
fn view(dir: &Path) -> Ran<Vec<String>> {
    let db = dir.join("view.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let (order, kept, gone) = (row(11), row(12), row(13));
    land(&store, &[(&order, "s0"), (&kept, "r0"), (&gone, "d0")], 1)?;
    let sibling = Author {
        account: 1,
        device: 2,
    };
    let mut room = Room::of(&store, &[author(1), author(2), sibling]);
    let mut failed = Vec::new();
    let switched = BTreeSet::new();

    room.write(1, vec![set(&order, TITLE, "f5")]);
    let (first, wrote) = queued(&store, &order, ("tag", "t1"), "order-first")?;
    room.committed(0, (&first, &wrote));
    let (later, wrote) = queued(&store, &order, ("tag", "t2"), "order-later")?;
    room.committed(0, (&later, &wrote));
    apply(&store, &first)?;
    room.reject(1, 0);
    refuse(&store, &later, &order, false)?;
    let again = BTreeSet::from([(NOTES.to_owned(), order.clone())]);
    room.show(&again, &switched)?;
    expect(
        &mut failed,
        "settled foreign other order",
        read(&store, &order, TITLE)?.as_deref(),
        Some("s0"),
    );

    room.write(1, vec![set(&kept, "tag", "rb")]);
    let (own, wrote) = queued(&store, &kept, (TITLE, "r7"), "archive")?;
    room.committed(0, (&own, &wrote));
    room.write(1, vec![set(&kept, TITLE, "r5")]);
    refuse(&store, &own, &kept, true)?;
    room.reject(0, 2);
    let again = BTreeSet::from([(NOTES.to_owned(), kept.clone())]);
    room.show(&again, &switched)?;
    expect(
        &mut failed,
        "archive foreign",
        archived(&store, "archive", &kept, "tag")?.as_deref(),
        Some("t"),
    );
    expect(
        &mut failed,
        "archive own",
        archived(&store, "archive", &kept, TITLE)?.as_deref(),
        Some("r7"),
    );
    expect(
        &mut failed,
        "archive shown",
        read(&store, &kept, TITLE)?.as_deref(),
        Some("r5"),
    );

    let deleted = || Image::Deleted {
        table: NOTES.to_owned(),
        row_id: gone.clone(),
    };
    room.write(1, vec![deleted()]);
    room.write(2, vec![deleted()]);
    expect(
        &mut failed,
        "delete over delete",
        title(&store, &gone)?.as_deref(),
        None,
    );
    room.reject(1, 3);
    expect(
        &mut failed,
        "delete over delete rejected",
        title(&store, &gone)?.as_deref(),
        None,
    );
    failed.extend(crashed(dir)?);
    Ok(failed)
}

/// **crash render**: see [`view`].
fn crashed(dir: &Path) -> Ran<Vec<String>> {
    let db = dir.join("crashed.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let id = row(14);
    land(&store, &[(&id, "c0")], 1)?;
    let mut room = Room::new(&store, 2);
    let mut failed = Vec::new();
    room.write(1, vec![edit(&id, "c1")]);
    room.write(1, vec![edit(&id, "c2")]);
    room.reopen()?;
    let rows: BTreeSet<(String, String)> = BTreeSet::new();
    room.show(&rows, &BTreeSet::new())?;
    expect(
        &mut failed,
        "crash render",
        title(&store, &id)?.as_deref(),
        Some("c2"),
    );
    Ok(failed)
}

/// **remarked**: a co-member's frame the landed answer decided (its marks, and a later deployment
/// write as the cell's floor), then a reopen from what the store kept: the row still shows the
/// landed copy, as an end that never reopened does (docs/spec/sync/peers.yaml, Ranked, Released).
fn remarked(dir: &Path) -> Ran<Vec<String>> {
    let db = dir.join("remarked.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let id = row(15);
    land(&store, &[(&id, "m0")], 1)?;
    let mut room = Room::new(&store, 2);
    let mut failed = Vec::new();
    room.write(1, vec![edit(&id, "m1")]);
    expect(
        &mut failed,
        "remarked placed",
        title(&store, &id)?.as_deref(),
        Some("m1"),
    );
    let author = room.author(1);
    let reference = room.ends.first_mut().and_then(|end| {
        end.room(|room| room.header(author, 0).map(|(header, _)| header.reference()))
            .flatten()
    });
    land(&store, &[(&id, "m2")], 2)?;
    let mut marks = Marks::default();
    marks.take(&scope(), author, 0);
    if let Some(end) = room.ends.first_mut() {
        drop(
            end.land(&[(
                NOTES,
                &id,
                &[(
                    String::new(),
                    marks,
                    [(TITLE.to_owned(), reference)].to_vec(),
                    None,
                )],
            )])
            .map_err(|error| error.to_string())?,
        );
    }
    let again = BTreeSet::from([(NOTES.to_owned(), id.clone())]);
    room.show(&again, &BTreeSet::new())?;
    expect(
        &mut failed,
        "remarked decided",
        title(&store, &id)?.as_deref(),
        Some("m2"),
    );
    room.reopen()?;
    let rows: BTreeSet<(String, String)> = BTreeSet::new();
    room.show(&rows.into_iter().chain(again).collect(), &BTreeSet::new())?;
    expect(
        &mut failed,
        "remarked reopened",
        title(&store, &id)?.as_deref(),
        Some("m2"),
    );
    Ok(failed)
}

/// **partial** (docs/spec/sync/peers.yaml, Ranked; docs/spec/storage/durability.md, Marker): a
/// co-member's one frame writes rows `a` and `b`, and the answer of `a` alone lands, its marks
/// deciding the frame at `a`'s unit, so the frame stays whole for `b`. After a reopen from the store,
/// `a` shows its landed copy and `b` the frame's write: only the kept landing decides it at `a`.
fn partial(dir: &Path) -> Ran<Vec<String>> {
    let db = dir.join("partial.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let (a, b) = (row(41), row(42));
    land(&store, &[(&a, "a0"), (&b, "b0")], 1)?;
    let mut room = Room::new(&store, 2);
    let mut failed = Vec::new();
    room.write(1, vec![edit(&a, "a1"), edit(&b, "b1")]);
    let author = room.author(1);
    let reference = room.ends.first_mut().and_then(|end| {
        end.room(|room| room.header(author, 0).map(|(header, _)| header.reference()))
            .flatten()
    });
    land(&store, &[(&a, "a2")], 2)?;
    let mut marks = Marks::default();
    marks.take(&scope(), author, 0);
    if let Some(end) = room.ends.first_mut() {
        drop(
            end.land(&[(
                NOTES,
                &a,
                &[(
                    String::new(),
                    marks,
                    [(TITLE.to_owned(), reference)].to_vec(),
                    None,
                )],
            )])
            .map_err(|error| error.to_string())?,
        );
    }
    let again = BTreeSet::from([(NOTES.to_owned(), a.clone())]);
    room.show(&again, &BTreeSet::new())?;
    expect(
        &mut failed,
        "partial decided",
        title(&store, &a)?.as_deref(),
        Some("a2"),
    );
    room.reopen()?;
    let rows: BTreeSet<(String, String)> = BTreeSet::new();
    room.show(&rows.into_iter().chain(again).collect(), &BTreeSet::new())?;
    expect(
        &mut failed,
        "partial reopened a",
        title(&store, &a)?.as_deref(),
        Some("a2"),
    );
    expect(
        &mut failed,
        "partial reopened b",
        title(&store, &b)?.as_deref(),
        Some("b1"),
    );
    Ok(failed)
}

/// **deleted restarted** (docs/spec/sync/peers.yaml, Room, `removal_withheld`): a co-member's
/// membership delete of a third account reaches the reading end over its link; the reading end
/// restarts from what its store kept, and its next own frame still carries the delete and never
/// crosses to the removed account.
fn restarted(dir: &Path) -> Ran<Vec<String>> {
    let db = dir.join("restarted.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let id = row(16);
    let mut room = Room::new(&store, 3);
    let mut failed = Vec::new();
    let carol = members(&room.authors)
        .get(2)
        .map_or_default(|member| member.root);
    let remover = room.author(1);
    if let (Some(end), Some(signer)) = (room.ends.get_mut(1), seal::Seed::take(seed(remover))) {
        drop(
            end.deleted(&carol, 1, &mut |digest| signer.roomed(digest))
                .map_err(|error| error.to_string())?,
        );
    }
    room.pump();
    let held_before = room.ends.first().map_or(0, |end| end.removals().len());
    room.reopen()?;
    room.write(0, vec![edit(&id, "w1")]);
    let reader = room.author(0);
    let header = room.ends.first().and_then(|end| {
        let turn = end
            .room(storage::room::Room::vector)
            .unwrap_or_default()
            .into_iter()
            .find(|(author, _)| *author == reader)
            .map_or(0, |(_, past)| past.saturating_sub(1));
        end.room(|room| {
            room.header(reader, turn)
                .map(|(header, signature)| (header.clone(), *signature))
        })
        .flatten()
        .map(|(header, _)| (turn, header.deletes.len()))
    });
    let carried = header.map_or(0, |(_, deletes)| deletes);
    let crossed = header.is_some_and(|(turn, _)| {
        room.ends.get(2).is_some_and(|carol| {
            carol
                .room(|room| {
                    room.header(reader, turn)
                        .map(|(header, signature)| (header.clone(), *signature))
                })
                .flatten()
                .is_some()
        })
    });
    let held_after = room.ends.first().map_or(0, |end| end.removals().len());
    expect(
        &mut failed,
        "deleted restarted held",
        Some(&*format!("{held_before} then {held_after}")),
        Some("1 then 1"),
    );
    expect(
        &mut failed,
        "deleted restarted carried",
        Some(&*carried.to_string()),
        Some("1"),
    );
    expect(
        &mut failed,
        "deleted restarted withheld",
        Some(if crossed { "crossed" } else { "withheld" }),
        Some("withheld"),
    );
    Ok(failed)
}

/// What a room keeps of `n` decided frames: a co-member's `n` writes of one row, every one the
/// landed answer's marks decided, then kept: the store's entries and bytes of the room, a joining
/// member's `hello` (the bodied frames and the bytes it is sent), and, after a reopen from the
/// store, its bytes again and whether the row's title shows a decided write.
struct Retained {
    entries: usize,
    bytes: usize,
    bodies: usize,
    hello: usize,
    reopened: usize,
    standing: bool,
}

fn retained(dir: &Path, n: usize) -> Ran<Retained> {
    let db = dir
        .join(format!("retained-{n}.db"))
        .to_string_lossy()
        .into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let id = row(17);
    land(&store, &[(&id, "c0")], 1)?;
    let mut room = Room::new(&store, 2);
    for at in 0..n {
        room.write(1, vec![edit(&id, &format!("a{at}"))]);
    }
    let writer = room.author(1);
    let mut marks = Marks::default();
    marks.take(
        &scope(),
        writer,
        u32::try_from(n).unwrap_or(u32::MAX).saturating_sub(1),
    );
    let end = room.ends.first_mut().ok_or("no reading end")?;
    drop(
        end.land(&[(
            NOTES,
            &id,
            &[(
                String::new(),
                marks,
                [(TITLE.to_owned(), None), ("tag".to_owned(), None)].to_vec(),
                None,
            )],
        )])
        .map_err(|error| error.to_string())?,
    );
    let kept = store.rooms().read(NAME).map_err(held)?;
    let bytes = kept.bytes();
    let joined = [author(1), author(2), author(3)];
    drop(
        end.seat(author(1), &members(&joined))
            .map_err(|error| error.to_string())?,
    );
    end.effects().for_each(drop);
    drop(
        end.linked(9, &key(author(3)))
            .map_err(|error| error.to_string())?,
    );
    drop(
        end.received(
            9,
            remote::link::room::Message::Hello {
                vector: Vec::new(),
                log: (
                    end.room(storage::room::Room::successions)
                        .unwrap_or_default(),
                    end.room(storage::room::Room::length).unwrap_or_default(),
                ),
                first: 0,
            },
        )
        .map_err(|error| error.to_string())?,
    );
    let (mut bodies, mut hello) = (0, 0);
    let effects: Vec<Out> = end.effects().collect();
    for effect in effects {
        if let Out::Send { message, .. } = effect {
            if matches!(
                *message,
                remote::link::room::Message::Frame {
                    writes: Some(_),
                    ..
                }
            ) {
                bodies += 1;
            }
            hello += end.encode(&message).len();
        }
    }
    room.reopen()?;
    let reopened = store.rooms().read(NAME).map_err(held)?.bytes();
    let standing = room
        .ends
        .first()
        .and_then(|end| end.render(NOTES, &id, TITLE).expect("render room"))
        .is_some_and(|shown| shown.standing.is_some());
    Ok(Retained {
        entries: kept.records(),
        bytes,
        bodies,
        hello,
        reopened,
        standing,
    })
}

/// The growth rows of [`retained`] at 100 and 1,000 decided frames: each count must stay within
/// twice its 1x value at 10x (flat), and no decided write stands after the reopen; then those of
/// claims across a reopen and of rejected frames.
fn grown(dir: &Path) -> Ran<Vec<String>> {
    let small = retained(dir, 100)?;
    let large = retained(dir, 1_000)?;
    let mut failed = reclaimed_rows(dir)?;
    failed.extend(rejected_grown(dir)?);
    for (name, at, grew) in [
        ("retained entries", small.entries, large.entries),
        ("retained bytes", small.bytes, large.bytes),
        ("hello bodies", small.bodies, large.bodies),
        ("hello bytes", small.hello, large.hello),
        ("reopened bytes", small.reopened, large.reopened),
    ] {
        let flat = grew <= at.max(1) * 2;
        println!(
            "queried {name} at 100 and 1000 decided frames: {at} and {grew} ({:.2}x): {}",
            f64::from(u32::try_from(grew).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(at.max(1)).unwrap_or(u32::MAX)),
            if flat { "green" } else { "red" }
        );
        if !flat {
            failed.push(name.to_owned());
        }
    }
    for (n, held) in [(100, &small), (1_000, &large)] {
        let check = format!("retained reopened {n}");
        expect(
            &mut failed,
            &check,
            Some(if held.standing {
                "a decided write"
            } else {
                "none"
            }),
            Some("none"),
        );
    }
    Ok(failed)
}

/// What one co-member's frame costs at the reading end, every member having written its own row
/// and the shared one first: the rows and cells it renders, the store's reads, writes and scans its
/// render costs and those a query's `get` of the row then costs, each summed over every keyspace.
struct Cost {
    rows: usize,
    cells: usize,
    render: [u64; 3],
    parts: String,
    read: [u64; 3],
}

fn total(counted: &std::collections::BTreeMap<String, [u64; 3]>) -> [u64; 3] {
    let mut total = [0; 3];
    for counts in counted.values() {
        for (slot, count) in total.iter_mut().zip(counts) {
            *slot += count;
        }
    }
    total
}

fn cost(dir: &Path, members: u8) -> Ran<Cost> {
    let db = dir
        .join(format!("cost-{members}.db"))
        .to_string_lossy()
        .into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let ids: Vec<String> = (0..=usize::from(members)).map(row).collect();
    let rows: Vec<(&str, &str)> = ids.iter().map(|id| (id.as_str(), "base")).collect();
    land(&store, &rows, 1)?;
    let mut room = Room::new(&store, members);
    let none = BTreeSet::new();
    for end in 1..usize::from(members) {
        let (own, shared) = (ids.get(end + 1).cloned(), ids.first().cloned());
        let images = own
            .into_iter()
            .chain(shared)
            .map(|id| edit(&id, "w"))
            .collect();
        room.write(end, images);
    }
    room.show(&none, &BTreeSet::new())?;
    let shared = ids.first().cloned().unwrap_or_default();
    room.counter += 1;
    let record = push(vec![edit(&shared, "last")], room.counter);
    let written = Writes {
        images: record.after_images.clone(),
        unset: record.unset.clone(),
    };
    room.framed_only(1, (&record, &written, &[]));
    let render = storage::operated(&mut || {
        room.pump();
        Ok(())
    })
    .map_err(held)?;
    let (rows, cells) = room.show(&none, &BTreeSet::new())?;
    let read =
        storage::operated(&mut || store.doc().image(NOTES, &shared).map(drop)).map_err(held)?;
    if title(&store, &shared)?.as_deref() != Some("last") {
        return Err(format!(
            "queried cost: the frame did not show at {members} members"
        ));
    }
    let parts = render
        .iter()
        .map(|(label, counts)| format!("{label} {counts:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Cost {
        rows,
        cells,
        render: total(&render),
        parts,
        read: total(&read),
    })
}

/// [`committed`] at 1 and 10 rows, printed: whether each made one commit.
fn commits(dir: &Path) -> bool {
    let mut flat = true;
    for rows in [1, 10] {
        match committed(dir, rows) {
            Ok(((taken, commits), moved)) => {
                flat &= commits == taken && taken <= 2;
                println!(
                    "queried commits a co-member frame of {rows} row(s): {taken} message(s) taken in {commits} commit(s), {moved} row(s) moved"
                );
            }
            Err(error) => {
                flat = false;
                println!("queried commits a co-member frame of {rows} row(s): threw {error}");
            }
        }
    }
    if !flat {
        println!(
            "queried commits: red, want one commit a message taken, the render in it, at 1 and 10 rows"
        );
    }
    flat
}

/// docs/spec/storage/durability.md, Marker; docs/spec/sync/peers.yaml, Released: the commits the
/// reading end's render of one co-member frame writing `rows` rows makes, as the core renders a
/// taken batch (its records and every row that moved in one), and the rows that moved.
fn committed(dir: &Path, rows: usize) -> Ran<((u64, u64), usize)> {
    let db = dir
        .join(format!("committed-{rows}.db"))
        .to_string_lossy()
        .into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let ids: Vec<String> = (0..rows).map(row).collect();
    let landed: Vec<(&str, &str)> = ids.iter().map(|id| (id.as_str(), "base")).collect();
    land(&store, &landed, 1)?;
    let mut room = Room::new(&store, 2);
    room.counter += 1;
    let record = push(ids.iter().map(|id| edit(id, "w")).collect(), room.counter);
    let written = Writes {
        images: record.after_images.clone(),
        unset: record.unset.clone(),
    };
    room.framed_only(1, (&record, &written, &[]));
    let reader = room.pump_counted();
    let commits = reader;
    let mut moved = 0;
    for id in &ids {
        if title(&store, id)?.as_deref() == Some("w") {
            moved += 1;
        }
    }
    if moved != rows {
        return Err(format!(
            "queried committed: {moved} of {rows} rows show the frame"
        ));
    }
    Ok((commits, moved))
}

/// docs/spec/sync/peers.yaml, Released (cost): a co-member types `keystrokes` characters into a
/// held rich text offline from the deployment, each its own record and frame, the reading end
/// rendering after each: the held records its renders offered and the store's reads, writes and
/// scans over the session, and the placed writes its renders walked.
fn typing(dir: &Path, keystrokes: usize) -> Ran<(usize, [u64; 3], u64)> {
    let (store, x) = held_store(dir, &format!("typed-{keystrokes}.db"), &[])?;
    let again = BTreeSet::from([(NOTES.to_owned(), x.clone())]);
    let none = BTreeSet::new();
    let mut room = Room::new(&store, 3);
    let mut body = Authored::new("body", 1)?;
    let mut text = String::new();
    let mut session = [0; 3];
    for _ in 0..keystrokes {
        text.push('y');
        let (counter, rows) = body.write(&rich(&text))?;
        let record = held_push(&x, "body", counter);
        let measured = storage::operated(&mut || {
            room.carried(
                1,
                &record,
                &[(body.writer, None, rows.clone(), body.field.origin())],
            );
            room.show(&again, &none)
                .map_err(storage::StorageError::Invariant)?;
            Ok(())
        })
        .map_err(held)?;
        for (slot, count) in session.iter_mut().zip(total(&measured)) {
            *slot += count;
        }
    }
    let shown = held_read(&store, &x, "body")?;
    if shown.as_ref().map(texted).as_deref() != Some(text.as_str()) {
        return Err(format!(
            "queried typed: {keystrokes} keystrokes did not show"
        ));
    }
    let rendered = room.ends.first().map_or(0, |end| end.counts.rendered);
    Ok((room.offered, session, rendered))
}

/// The quadratic gate of [`typing`]: ten times the keystrokes costs at most twice as much a
/// keystroke, in rows offered, in store reads and in the placed writes the reading end's renders
/// walked (docs/spec/sync/peers.yaml, Released).
fn typed(dir: &Path) -> Ran<Vec<String>> {
    let (small, large) = (20, 200);
    let (offered, counted, walked) = typing(dir, small)?;
    let (offered_m, counted_m, walked_m) = typing(dir, large)?;
    #[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
    let per = |count: usize, by: usize| count as f64 / by as f64;
    let wide = |count: u64| usize::try_from(count).unwrap_or(usize::MAX);
    let rows = per(offered_m, large) / per(offered, small).max(f64::MIN_POSITIVE);
    let reads =
        per(wide(counted_m[0]), large) / per(wide(counted[0]), small).max(f64::MIN_POSITIVE);
    let renders = per(wide(walked_m), large) / per(wide(walked), small).max(f64::MIN_POSITIVE);
    let green = rows <= 2.0 && reads <= 2.0 && renders <= 2.0;
    let [read, written, scanned] = counted;
    let [read_m, written_m, scanned_m] = counted_m;
    println!(
        "queried typed: {}, {small} keystrokes offer {offered} rows, reads {read}, writes {written}, \
         scans {scanned}, renders walk {walked} placed writes; {large} offer {offered_m} rows, reads \
         {read_m}, writes {written_m}, scans {scanned_m}, renders walk {walked_m}; a keystroke's rows \
         {rows:.2}x, reads {reads:.2}x, render walk {renders:.2}x",
        if green { "green" } else { "red" }
    );
    Ok(if green {
        Vec::new()
    } else {
        vec!["typed".to_owned()]
    })
}

/// The store's reads, writes and scans the reading end's render of one co-member's
/// one-character edit to a held rich text of `length` characters costs, summed over every
/// keyspace, and the keyspace that took the most: the text landed at both ends, the edit's
/// render measured.
fn edited(dir: &Path, length: usize) -> Ran<([u64; 3], String)> {
    let mut text = "x".repeat(length);
    let (store, x) = held_store(dir, &format!("cost-{length}.db"), &[("body", rich(&text))])?;
    let again = BTreeSet::from([(NOTES.to_owned(), x.clone())]);
    let none = BTreeSet::new();
    let mut room = Room::new(&store, 3);
    let mut body = Authored::seeded("body", 1, &rich(&text))?;
    text.push('y');
    let (counter, rows) = body.write(&rich(&text))?;
    let record = held_push(&x, "body", counter);
    let measured = storage::operated(&mut || {
        room.carried(
            1,
            &record,
            &[(body.writer, None, rows.clone(), body.field.origin())],
        );
        room.show(&again, &none)
            .map_err(storage::StorageError::Invariant)?;
        Ok(())
    })
    .map_err(held)?;
    let shown = held_read(&store, &x, "body")?;
    if shown.as_ref().map(texted).as_deref() != Some(text.as_str()) {
        return Err(format!(
            "queried cost: the {length}-character edit did not show"
        ));
    }
    let mut total = [0; 3];
    let mut most = (0, String::new());
    for (label, counts) in measured {
        for (slot, count) in total.iter_mut().zip(counts) {
            *slot += count;
        }
        let sum = counts.iter().sum::<u64>();
        if sum > most.0 {
            most = (sum, format!("{label} {counts:?}"));
        }
    }
    Ok((total, most.1))
}

pub(super) fn run() -> bool {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-queried-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        println!("queried: threw {error}");
        return false;
    }
    let ran = history(&dir).and_then(|mut failed| {
        fields(&dir, &mut failed)?;
        failed.extend(written(&dir)?);
        failed.extend(refiled(&dir)?);
        failed.extend(refused(&dir)?);
        failed.extend(view(&dir)?);
        failed.extend(held_rows(&dir)?);
        failed.extend(landed_reopened(&dir)?);
        failed.extend(owned_rows(&dir)?);
        failed.extend(switched_sibling(&dir)?);
        failed.extend(audience(&dir)?);
        failed.extend(costed(&dir)?);
        failed.extend(remarked(&dir)?);
        failed.extend(partial(&dir)?);
        failed.extend(restarted(&dir)?);
        failed.extend(grown(&dir)?);
        failed.extend(firstclaim()?);
        failed.extend(reranked()?);
        failed.extend(rerank_growth()?);
        Ok(failed)
    });
    let edits = [1_000, 10_000].map(|length| edited(&dir, length));
    for (length, edit) in [1_000, 10_000].iter().zip(&edits) {
        match edit {
            Ok((total, most)) => println!(
                "queried cost of a co-member's text edit at {length} characters: reads {}, writes {}, scans {}; most {most}",
                total[0], total[1], total[2]
            ),
            Err(error) => println!("queried cost at {length} characters: threw {error}"),
        }
    }
    for nodes in [1_000, 10_000] {
        match held_cost(&dir, nodes) {
            Ok((total, most)) => println!(
                "queried cost of a co-member's tree move at {nodes} nodes: reads {}, writes {}, scans {}; most {most}",
                total[0], total[1], total[2]
            ),
            Err(error) => println!("queried cost of a tree move at {nodes} nodes: threw {error}"),
        }
    }
    let (costs, flat) = ([2, 20].map(|members| cost(&dir, members)), commits(&dir));
    std::fs::remove_dir_all(&dir).ok();
    for (members, cost) in [2, 20].iter().zip(&costs) {
        match cost {
            Ok(Cost {
                rows,
                cells,
                render,
                parts,
                read,
            }) => println!(
                "queried cost at {members} members: one co-member frame rendered {rows} row(s), {cells} cell(s); its render reads {}, writes {}, scans {} ({parts}); a get of the row then reads {}, writes {}, scans {}",
                render[0], render[1], render[2], read[0], read[1], read[2]
            ),
            Err(error) => println!("queried cost at {members} members: threw {error}"),
        }
    }
    match ran {
        Ok(failed) if failed.is_empty() => {
            println!("queried: green");
            flat && costs.iter().all(Result::is_ok) && edits.iter().all(Result::is_ok)
        }
        Ok(failed) => {
            println!("queried: {} red: {}", failed.len(), failed.join(", "));
            false
        }
        Err(error) => {
            println!("queried: threw {error}");
            false
        }
    }
}

/// docs/spec/sync/peers.yaml, Superseded: one row's claims across a reopen. `m` foreign
/// undecided writes of a title, 10 own records over it, the reading end reopened from its store
/// after the fifth and given back the claims its queued pushes carry, as the core's open reads
/// them (`kernel::Rooms`): the queued pushes hold `m` claims, each foreign cell once.
fn reclaimed(dir: &Path, m: usize) -> Ran<usize> {
    let db = dir
        .join(format!("reclaimed-{m}.db"))
        .to_string_lossy()
        .into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let id = row(0);
    land(&store, &[(&id, "c0")], 1)?;
    let mut room = Room::new(&store, 2);
    for at in 0..m {
        room.write(1, vec![edit(&id, &format!("b{at}"))]);
    }
    let mut queued: Vec<(String, Vec<Claim>)> = Vec::new();
    let signer = seal::Seed::take(seed(author(1))).ok_or("no signer")?;
    for at in 0..10_usize {
        if at == 5 {
            room.reopen()?;
            if let Some(reader) = room.ends.first_mut() {
                for (push, claims) in &queued {
                    let claims: Vec<(&[u8], &[_])> = claims
                        .iter()
                        .map(|claim| (claim.header.as_slice(), claim.cells.as_slice()))
                        .collect();
                    drop(
                        reader
                            .reclaim(push, &claims)
                            .map_err(|error| error.to_string())?,
                    );
                }
            }
        }
        let record = push(vec![edit(&id, &format!("a{at}"))], 1_000 + at as u64);
        let written = Writes {
            images: record.after_images.clone(),
            unset: Vec::new(),
        };
        let stream = room.ends.get_mut(0).ok_or("no end")?;
        super::framed(stream, |event, stream| {
            frames(
                event,
                &[stream],
                (&record, &written, &[]),
                &|_, table, _, _| Ok(table == NOTES),
                &mut |_, stream, order, named| {
                    let claims = stream.claiming(order, named, &record.mutation_id);
                    queued.push((record.mutation_id.clone(), claims));
                    stream
                        .framing(order, named, Principal::default(), &mut |d| {
                            signer.roomed(d)
                        })
                        .map(|frame| frame.header.digest)
                },
            )
        });
        room.pump();
    }
    Ok(queued.iter().map(|(_, held)| held.len()).sum())
}

fn reclaimed_rows(dir: &Path) -> Ran<Vec<String>> {
    let mut failed = Vec::new();
    for m in [10, 100] {
        let made = reclaimed(dir, m)?;
        println!(
            "queried claimed reopened: 10 own records over {m} foreign, reopened after the fifth: the queued pushes hold {made} claims, {m} wanted"
        );
        if made != m {
            failed.push(format!("claimed reopened at {m}: {made} claims, want {m}"));
        }
    }
    Ok(failed)
}

/// Whether a count at 10x the session is at most twice the count at 1x, a unit each: the
/// project's quadratic gate. Both nothing holds.
fn within(small: (usize, usize), large: (usize, usize)) -> (bool, f64) {
    #[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
    let per = |(count, by): (usize, usize)| count as f64 / by.max(1) as f64;
    let (at, at_m) = (per(small), per(large));
    if at_m == 0.0 {
        return (true, 0.0);
    }
    let ratio = at_m / at.max(f64::MIN_POSITIVE);
    (ratio <= 2.0, ratio)
}

/// docs/spec/sync/peers.yaml, Superseded: two members type into one rich text offline from the
/// deployment, linked: the co-member's `k` keystrokes placed undecided at the reading end, then
/// its own `k`. A collaborative field's write is never refused (its record is never `plain`), so
/// the claims an own keystroke builds there are at most twice as many a keystroke at 10x.
fn claimed_collaborative() -> Ran<Vec<String>> {
    let mut counted = Vec::new();
    for keystrokes in [20_usize, 200] {
        let x = row(0);
        let mut text = "x".repeat(100);
        let mut room = Room::new(&memory(), 3);
        let mut theirs = Authored::seeded("body", 1, &rich(&text))?;
        for _ in 0..keystrokes {
            text.push('y');
            let (written, rows) = theirs.write(&rich(&text))?;
            let record = held_push(&x, "body", written);
            room.carried(
                1,
                &record,
                &[(theirs.writer, None, rows, theirs.field.origin())],
            );
        }
        let mut mine = "z".repeat(50);
        let mut own = Authored::seeded("body", 0, &rich(&mine))?;
        let (mut made, mut cells) = (0_usize, 0_usize);
        let signer = seal::Seed::take(seed(author(1))).ok_or("queried: no signer")?;
        for at in 0..keystrokes {
            mine.push('w');
            let (written, rows) = own.write(&rich(&mine))?;
            let mut record = held_push(&x, "body", written);
            record.mutation_id = format!("own-{at}");
            let held = [(own.writer, None, rows, own.field.origin())];
            let stream = room.ends.get_mut(0).ok_or("queried: no reading end")?;
            super::framed(stream, |event, stream| {
                frames(
                    event,
                    &[stream],
                    (&record, &Writes::default(), &held),
                    &|_, _, _, _| Ok(true),
                    &mut |_, stream, order, named| {
                        let claims = stream.claiming(order, named, &record.mutation_id);
                        made += claims.len();
                        cells += claims.iter().map(|claim| claim.cells.len()).sum::<usize>();
                        stream
                            .framing(order, named, Principal::default(), &mut |digest| {
                                signer.roomed(digest)
                            })
                            .map(|frame| frame.header.digest)
                    },
                )
            });
            room.pump();
        }
        counted.push((keystrokes, made, cells));
    }
    let [(small, made, cells), (large, made_m, cells_m)] = counted.as_slice() else {
        return Ok(vec!["claimed collaborative: unmeasured".to_owned()]);
    };
    let (green, ratio) = within((*cells, *small), (*cells_m, *large));
    println!(
        "queried claimed collaborative: {}, {small} own keystrokes over {small} foreign build {made} \
         claims of {cells} cells; {large} over {large} build {made_m} of {cells_m}; claimed cells a \
         keystroke {ratio:.2}x",
        if green { "green" } else { "red" }
    );
    Ok(if green {
        Vec::new()
    } else {
        vec![format!("claimed collaborative {ratio:.2}x")]
    })
}

/// docs/spec/sync/peers.yaml, Superseded: `k` own commits over one plain title where `m` foreign
/// records stand placed undecided: the claimed cells each commit builds, at most twice as many a
/// commit when `k` and `m` both grow tenfold, so two members typing into one plain field cost a
/// keystroke what it writes, never the session.
fn claimed_commits() -> Vec<String> {
    let mut counted = Vec::new();
    for (k, m) in [(10_usize, 10_usize), (100, 100)] {
        let mut room = Room::new(&memory(), 2);
        let id = row(0);
        for at in 0..m {
            room.write(1, vec![edit(&id, &format!("b{at}"))]);
        }
        let (mut made, mut cells) = (0_usize, 0_usize);
        let signer = seal::Seed::take(seed(author(1)));
        for at in 0..k {
            let record = push(
                vec![edit(&id, &format!("a{at}"))],
                1_000 + u64::try_from(at).unwrap_or(0),
            );
            let written = Writes {
                images: record.after_images.clone(),
                unset: Vec::new(),
            };
            if let (Some(stream), Some(signer)) = (room.ends.get_mut(0), signer.as_ref()) {
                super::framed(stream, |event, stream| {
                    frames(
                        event,
                        &[stream],
                        (&record, &written, &[]),
                        &|_, table, _, _| Ok(table == NOTES),
                        &mut |_, stream, order, named| {
                            let claims = stream.claiming(order, named, &record.mutation_id);
                            made += claims.len();
                            cells += claims.iter().map(|claim| claim.cells.len()).sum::<usize>();
                            stream
                                .framing(order, named, Principal::default(), &mut |digest| {
                                    signer.roomed(digest)
                                })
                                .map(|frame| frame.header.digest)
                        },
                    )
                });
            }
            room.pump();
        }
        counted.push((k, m, made, cells));
    }
    let [(k, m, made, cells), (k_m, m_m, made_m, cells_m)] = counted.as_slice() else {
        return vec!["claimed commits: unmeasured".to_owned()];
    };
    let (green, ratio) = within((*cells, *k), (*cells_m, *k_m));
    println!(
        "queried claimed commits: {}, {k} own commits over {m} foreign build {made} claims of \
         {cells} cells; {k_m} over {m_m} build {made_m} of {cells_m}; claimed cells a commit \
         {ratio:.2}x",
        if green { "green" } else { "red" }
    );
    if green {
        Vec::new()
    } else {
        vec![format!("claimed commits {ratio:.2}x")]
    }
}

/// The growth rows of a keystroke's stream-side work: [`typed`], [`claimed_collaborative`] and
/// [`claimed_commits`].
fn costed(dir: &Path) -> Ran<Vec<String>> {
    let mut failed = typed(dir)?;
    failed.extend(claimed_collaborative()?);
    failed.extend(claimed_commits());
    failed.extend(claimed_growth()?);
    Ok(failed)
}

/// docs/spec/sync/peers.yaml, Superseded: a co-member's edit of one plain title placed undecided,
/// then an own edit of it, `pending` times: the allocations an own commit's claims and its whole
/// framing spend over the last ten, at most twice as many at 200 as at 20, so a field two members
/// keep overwriting costs a commit what it writes, never the foreign records still placed.
fn claimed_growth() -> Ran<Vec<String>> {
    let mut failed = Vec::new();
    let [small, big] = [20, 200].map(claimed_steps);
    let (small, big) = (small?, big?);
    for (at, name) in [(0, "claims"), (1, "commit")] {
        let (small, big) = (small[at], big[at]);
        #[expect(clippy::cast_precision_loss, reason = "allocations, far below 2^52")]
        let growth = big as f64 / small.max(1) as f64;
        println!(
            "queried claimed cost {name}: {small} -> {big} allocations an own commit at 20 -> 200 \
             pending ({growth:.2}x)"
        );
        expect_true(
            &mut failed,
            &format!("claimed growth {name}"),
            growth <= 2.0,
            &format!("{small} -> {big} allocations ({growth:.2}x)"),
        );
    }
    Ok(failed)
}

/// [`claimed_growth`]'s allocations an own commit over its last ten, its claims' and its whole
/// framing's, `pending` foreign and own edits in all.
fn claimed_steps(pending: u64) -> Ran<[u64; 2]> {
    const MEASURED: u64 = 10;
    let signer = seal::Seed::take(seed(author(1))).ok_or("no signer")?;
    let id = row(0);
    let mut room = Room::new(&memory(), 2);
    let mut spent = [0_u64; 2];
    for at in 0..pending {
        room.write(1, vec![edit(&id, &format!("b{at}"))]);
        let record = push(vec![edit(&id, &format!("a{at}"))], 1_000 + at);
        let written = Writes {
            images: record.after_images.clone(),
            unset: Vec::new(),
        };
        let mut claimed = 0;
        let stream = room.ends.get_mut(0).ok_or("no end")?;
        let began = bench_trace::HEAP.thread();
        super::framed(stream, |event, stream| {
            frames(
                event,
                &[stream],
                (&record, &written, &[]),
                &|_, table, _, _| Ok(table == NOTES),
                &mut |_, stream, order, named| {
                    let before = bench_trace::HEAP.thread();
                    drop(stream.claiming(order, named, &record.mutation_id));
                    claimed += bench_trace::HEAP
                        .thread()
                        .blocks
                        .saturating_sub(before.blocks);
                    stream
                        .framing(order, named, Principal::default(), &mut |digest| {
                            signer.roomed(digest)
                        })
                        .map(|frame| frame.header.digest)
                },
            )
        });
        let commit = bench_trace::HEAP
            .thread()
            .blocks
            .saturating_sub(began.blocks);
        room.pump();
        if at >= pending - MEASURED {
            spent[0] += claimed;
            spent[1] += commit;
        }
    }
    Ok(spent.map(|spent| spent / MEASURED))
}

/// [`costed`] alone (`twin rooms costs`).
pub(super) fn costs() -> bool {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-costs-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        println!("queried costs: threw {error}");
        return false;
    }
    let ran = costed(&dir);
    std::fs::remove_dir_all(&dir).ok();
    match ran {
        Ok(failed) if failed.is_empty() => {
            println!("queried costs: green");
            true
        }
        Ok(failed) => {
            println!("queried costs: {} red: {}", failed.len(), failed.join(", "));
            false
        }
        Err(error) => {
            println!("queried costs: threw {error}");
            false
        }
    }
}

/// A co-member's `n` records on `n` distinct rows, each rejected by its author: the entries and
/// bytes the reading end keeps of the room, and the bodied frames and bytes a joiner's `hello`
/// streams.
fn rejected_kept(dir: &Path, n: usize) -> Ran<[usize; 4]> {
    let db = dir
        .join(format!("rejected-{n}.db"))
        .to_string_lossy()
        .into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&schema()).map_err(held)?;
    let ids: Vec<String> = (0..n).map(|at| row(100 + at)).collect();
    let rows: Vec<(&str, &str)> = ids.iter().map(|id| (id.as_str(), "c0")).collect();
    land(&store, &rows, 1)?;
    let mut room = Room::new(&store, 2);
    for (turn, id) in ids.iter().enumerate() {
        room.write(1, vec![edit(id, &format!("a{turn}"))]);
        room.reject(1, u32::try_from(turn).unwrap_or(u32::MAX));
    }
    let end = room.ends.first_mut().ok_or("no end")?;
    let kept = store.rooms().read(NAME).map_err(held)?;
    let bytes = kept.bytes();
    let joined = [author(1), author(2), author(3)];
    drop(
        end.seat(author(1), &members(&joined))
            .map_err(|error| error.to_string())?,
    );
    end.effects().for_each(drop);
    drop(
        end.linked(9, &key(author(3)))
            .map_err(|error| error.to_string())?,
    );
    let log = (
        end.room(storage::room::Room::successions)
            .unwrap_or_default(),
        end.room(storage::room::Room::length).unwrap_or_default(),
    );
    drop(
        end.received(
            9,
            Message::Hello {
                vector: Vec::new(),
                log,
                first: 0,
            },
        )
        .map_err(|error| error.to_string())?,
    );
    let (mut bodies, mut hello) = (0, 0);
    let effects: Vec<Out> = end.effects().collect();
    for effect in effects {
        if let Out::Send { message, .. } = effect {
            if matches!(
                *message,
                Message::Frame {
                    writes: Some(_),
                    ..
                }
            ) {
                bodies += 1;
            }
            hello += end.encode(&message).len();
        }
    }
    Ok([kept.records(), bytes, bodies, hello])
}

/// docs/spec/sync/peers.yaml, Forked, Released: a verdict decides its frame as a landing's marks
/// do, so 100 and 1,000 rejected records leave the reading end's store and a joiner's `hello`
/// within twice at 10x, the verdicts going once every seated device holds them.
fn rejected_grown(dir: &Path) -> Ran<Vec<String>> {
    let small = rejected_kept(dir, 100)?;
    let large = rejected_kept(dir, 1_000)?;
    let mut failed = Vec::new();
    for (at, name) in [
        "rejected entries",
        "rejected bytes",
        "rejected hello bodies",
        "rejected hello bytes",
    ]
    .iter()
    .enumerate()
    {
        let (one, ten) = (
            small.get(at).copied().unwrap_or(0),
            large.get(at).copied().unwrap_or(0),
        );
        let flat = ten <= one.max(1) * 2;
        println!(
            "queried {name} at 100 and 1000 rejected records: {one} and {ten}: {}",
            if flat { "green" } else { "red" }
        );
        if !flat {
            failed.push((*name).to_owned());
        }
    }
    Ok(failed)
}

/// The held fields of [`held`]'s note: a rich text, a tree of maps, a set, a map, a list of values and a count,
/// each its kind and its schema's shape.
const HELD: [(&str, storage::MergeFieldKind, Option<&str>); 6] = [
    ("body", storage::MergeFieldKind::Rich, None),
    ("pages", storage::MergeFieldKind::Tree, Some("tree")),
    ("tags", storage::MergeFieldKind::Set, None),
    ("props", storage::MergeFieldKind::Object, None),
    ("entries", storage::MergeFieldKind::List, Some("list")),
    ("tally", storage::MergeFieldKind::Count, None),
];

fn held_kind(field: &str) -> sequence::Kind {
    use sequence::Kind;
    match field {
        "body" => Kind::Rich,
        "pages" => Kind::Tree(Box::new(Kind::Map(Vec::new()))),
        "tags" => Kind::Set,
        "props" => Kind::Map(Vec::new()),
        "entries" => Kind::List(Box::new(Kind::Value)),
        _ => Kind::Count,
    }
}

fn held_empty(field: &str) -> Value {
    match field {
        "body" => rich(""),
        "props" => Value::Object(Object::new()),
        "tally" => Value::Float64(0.0),
        _ => Value::Array(Vec::new()),
    }
}

fn held_shape(kind: &str) -> Value {
    let mut shape = Object::from([("kind".to_owned(), Value::String(kind.to_owned()))]);
    if kind == "tree" {
        shape.insert(
            "item",
            Value::Object(Object::from([(
                "kind".to_owned(),
                Value::String("map".to_owned()),
            )])),
        );
    }
    Value::Object(shape)
}

fn held_schema() -> StoreSchema {
    let mut schema = schema();
    if let Some(notes) = schema.tables.first_mut() {
        let mut def = TableDef::clone(notes);
        def.merge_fields = HELD
            .iter()
            .map(|(field, kind, shape)| storage::MergeFieldDef {
                field: (*field).to_owned(),
                kind: *kind,
                optional: true,
                validator: None,
                shape: shape.map(|kind| value::Encoded::from(&held_shape(kind))),
                member: None,
            })
            .collect();
        *notes = Arc::new(def);
    }
    schema
}

/// A co-member's held field of the note: seeded from the landed empty value, written as its
/// device's writer.
struct Authored {
    field: storage::held::Field,
    writer: sequence::Writer,
    name: &'static str,
}

impl Authored {
    fn new(name: &'static str, end: usize) -> Ran<Self> {
        Self::seeded(name, end, &held_empty(name))
    }

    fn seeded(name: &'static str, end: usize, seed: &Value) -> Ran<Self> {
        let kind = held_kind(name);
        let mut field = storage::held::Field::seed(&kind, Some(seed)).map_err(held)?;
        let writer = sequence::Writer::replica(&format!("{:032x}", end + 1));
        field.write_as(writer).map_err(held)?;
        Ok(Self {
            field,
            writer,
            name,
        })
    }

    /// The field written `value`: its record's counter and its rows as a room frame spells them.
    fn write(&mut self, value: &Value) -> Ran<(i64, Vec<u8>)> {
        let version = self.field.sequence();
        let counter = self
            .field
            .write(
                value,
                version,
                (0, storage::held::Mutation::default()),
                &mut || Ok(true),
            )
            .map_err(held)?
            .ok_or("the write authored no record")?;
        let rows = self
            .field
            .framed(counter)
            .map_err(held)?
            .ok_or("a record the field frames no rows of")?;
        Ok((counter, rows))
    }

    fn read(&mut self) -> Ran<Value> {
        self.field.read().map_err(held)
    }
}

/// `end`'s held record `counter` of `field` on row `id`, its rows `rows`, as the core's commit
/// frames it: a push naming the record, framed with its writer and rows.
fn held_push(id: &str, field: &str, counter: i64) -> Push {
    let mut record = push(Vec::new(), 0);
    record.held = vec![storage::push::HeldRow {
        table: NOTES.to_owned(),
        row_id: id.to_owned(),
        name: field.to_owned(),
        field: storage::reference(NOTES, id, field),
        counter,
        argument: None,
    }];
    record
}

/// What the reading end's query reads of `field` of row `id`.
fn held_read(store: &EmbeddedStore, id: &str, field: &str) -> Ran<Option<Value>> {
    Ok(store
        .doc()
        .image(NOTES, id)
        .map_err(held)?
        .and_then(|row| match row {
            Value::Object(fields) => fields.get(field).cloned(),
            _ => None,
        }))
}

/// A tree's nodes by their `v`, each with the `v` of its parent, none for a root.
fn parents(tree: Option<&Value>) -> Vec<(i64, Option<i64>)> {
    let Some(Value::Array(nodes)) = tree else {
        return Vec::new();
    };
    let v = |node: &Value| match node {
        Value::Object(fields) => match fields.get("v") {
            Some(Value::Int64(v)) => Some(*v),
            _ => None,
        },
        _ => None,
    };
    let id = |node: &Value| match node {
        Value::Object(fields) => fields.get("_id").cloned(),
        _ => None,
    };
    let mut out: Vec<(i64, Option<i64>)> = nodes
        .iter()
        .filter_map(|node| {
            let parent = match node {
                Value::Object(fields) => fields.get("parent").cloned(),
                _ => None,
            };
            let parent = parent.and_then(|parent| {
                nodes
                    .iter()
                    .find(|other| id(other).as_ref() == Some(&parent))
                    .and_then(v)
            });
            Some((v(node)?, parent))
        })
        .collect();
    out.sort_unstable();
    out
}

/// The flat tree `nodes` with node `v` moved under node `under` (a root where none).
fn moved(nodes: &Value, v: i64, under: Option<i64>) -> Value {
    let Value::Array(nodes) = nodes else {
        return nodes.clone();
    };
    let id_of = |want: i64| {
        nodes.iter().find_map(|node| match node {
            Value::Object(fields) if fields.get("v") == Some(&Value::Int64(want)) => {
                fields.get("_id").cloned()
            }
            _ => None,
        })
    };
    let parent = under.and_then(id_of);
    Value::Array(
        nodes
            .iter()
            .map(|node| match node {
                Value::Object(fields) if fields.get("v") == Some(&Value::Int64(v)) => {
                    let mut fields = fields.clone();
                    fields.remove("parent");
                    if let Some(parent) = &parent {
                        fields.insert("parent", parent.clone());
                    }
                    Value::Object(fields)
                }
                _ => node.clone(),
            })
            .collect(),
    )
}

fn node(v: i64) -> Value {
    Value::Object(Object::from([("v".to_owned(), Value::Int64(v))]))
}

#[expect(
    clippy::use_debug,
    reason = "a harness: its report names the values it read"
)]
fn expect_value(failed: &mut Vec<String>, check: &str, got: Option<&Value>, want: &Value) {
    if got == Some(want) {
        println!("queried {check}: green");
    } else {
        println!("queried {check}: red, read {got:?}, want {want:?}");
        failed.push(check.to_owned());
    }
}

fn expect_true(failed: &mut Vec<String>, check: &str, holds: bool, read: &str) {
    if holds {
        println!("queried {check}: green");
    } else {
        println!("queried {check}: red, {read}");
        failed.push(check.to_owned());
    }
}

/// The reading end's store `file` in `dir`, holding the note whose held fields are [`HELD`],
/// landed empty, and the note's id.
fn held_store(
    dir: &Path,
    file: &str,
    landed: &[(&str, Value)],
) -> Ran<(Arc<EmbeddedStore>, String)> {
    let db = dir.join(file).to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&held_schema()).map_err(held)?;
    let x = row(0);
    let mut fields = Object::new();
    for (field, ..) in HELD {
        fields.insert(field, held_empty(field));
    }
    for (field, value) in landed {
        fields.insert(*field, value.clone());
    }
    fields.insert(TITLE, Value::String("t".to_owned()));
    fields.insert("_creationTime", Value::Float64(1.0));
    store
        .remote()
        .page()
        .write(RemotePageWrite {
            withheld: Vec::new(),
            subscription: "held".to_owned(),
            members: Membership::Whole(vec![RemoteMember {
                table: NOTES.to_owned(),
                server_document_id: x.clone(),
            }]),
            projections: vec![AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: None,
                server_document_id: x.clone(),
                plain_hash: format!("{:064x}", 1),
                row: Some(value::Shared::from(&Value::Object(fields))),
                logical_clock: Some(1),
                received_time: 1,
            }],
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 1,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
            landed: Vec::new(),
        })
        .map_err(held)?;
    store.rooms().landed(NOTES, &x, false).map_err(held)?;
    Ok((store, x))
}

/// `held`: a co-member's held records (docs/spec/sync/peers.yaml, Ranked, Placed, Released): each
/// kind's write, framed with its writer and rows, shows at the reading end offline, its tree's
/// insert and move, a set's add and remove, a map's put, a list's insert and a count's sum; its
/// rejection departs it. Then two co-members' concurrent moves of one tree, one under the other's,
/// placed in both orders at two reading fields: one view, no cycle (fields/merge.yaml, Last).
#[expect(clippy::too_many_lines, reason = "one history, its checks in order")]
fn held_rows(dir: &Path) -> Ran<Vec<String>> {
    let (store, x) = held_store(dir, "held.db", &[])?;
    let mut room = Room::new(&store, 3);
    let mut failed = Vec::new();
    let again = BTreeSet::from([(NOTES.to_owned(), x.clone())]);
    let none = BTreeSet::new();
    let send = |room: &mut Room, author: &mut Authored, value: &Value| -> Ran<(i64, Vec<u8>)> {
        let (counter, rows) = author.write(value)?;
        let record = held_push(&x, author.name, counter);
        room.carried(
            1,
            &record,
            &[(author.writer, None, rows.clone(), author.field.origin())],
        );
        room.show(&again, &none)?;
        Ok((counter, rows))
    };

    let mut pages = Authored::new("pages", 1)?;
    let inserted = Value::Array(vec![node(1), node(2)]);
    let (insert, insert_rows) = send(&mut room, &mut pages, &inserted)?;
    let shown = held_read(&store, &x, "pages")?;
    let read = parents(shown.as_ref());
    expect_true(
        &mut failed,
        "held tree insert",
        read == vec![(1, None), (2, None)],
        &format!("read {read:?}, want two roots 1 and 2"),
    );
    let at = pages.read()?;
    let (move_one, move_rows) = send(&mut room, &mut pages, &moved(&at, 2, Some(1)))?;
    let read = parents(held_read(&store, &x, "pages")?.as_ref());
    expect_true(
        &mut failed,
        "held tree move",
        read == vec![(1, None), (2, Some(1))],
        &format!("read {read:?}, want 2 under 1"),
    );

    let mut tags = Authored::new("tags", 1)?;
    let added = Value::Array(vec![Value::String("a".to_owned())]);
    send(&mut room, &mut tags, &added)?;
    expect_value(
        &mut failed,
        "held set add",
        held_read(&store, &x, "tags")?.as_ref(),
        &added,
    );
    send(&mut room, &mut tags, &Value::Array(Vec::new()))?;
    expect_value(
        &mut failed,
        "held set remove",
        held_read(&store, &x, "tags")?.as_ref(),
        &Value::Array(Vec::new()),
    );

    let mut props = Authored::new("props", 1)?;
    let put = Value::Object(Object::from([("k".to_owned(), Value::Int64(1))]));
    send(&mut room, &mut props, &put)?;
    expect_value(
        &mut failed,
        "held map put",
        held_read(&store, &x, "props")?.as_ref(),
        &put,
    );

    let mut entries = Authored::new("entries", 1)?;
    let listed = Value::Array(vec![Value::Int64(5)]);
    send(&mut room, &mut entries, &listed)?;
    expect_value(
        &mut failed,
        "held list insert",
        held_read(&store, &x, "entries")?.as_ref(),
        &listed,
    );

    let mut tally = Authored::new("tally", 1)?;
    send(&mut room, &mut tally, &Value::Float64(3.0))?;
    let summed = held_read(&store, &x, "tally")?;
    expect_true(
        &mut failed,
        "held count",
        matches!(summed, Some(Value::Float64(sum)) if (sum - 3.0).abs() < f64::EPSILON)
            || summed == Some(Value::Int64(3)),
        &format!("read {summed:?}, want 3"),
    );

    expect_true(
        &mut failed,
        "held offered once",
        room.offered == 7,
        &format!(
            "{} held records offered over 7 renders, each placing one more (7 expected, each once: Released)",
            room.offered
        ),
    );

    room.reject(1, 6);
    room.show(&again, &none)?;
    let summed = held_read(&store, &x, "tally")?;
    expect_true(
        &mut failed,
        "held rejected",
        matches!(summed, Some(Value::Float64(sum)) if sum.abs() < f64::EPSILON)
            || summed == Some(Value::Int64(0)),
        &format!("read {summed:?}, want 0 once the count's frame is rejected"),
    );

    failed.extend(converged(
        (insert, &insert_rows),
        (move_one, &move_rows),
        pages.writer,
    )?);
    Ok(failed)
}

/// `held landed reopened` (docs/spec/sync/peers.yaml, Ranked; docs/spec/storage/durability.md,
/// Cached): a co-member's held count write placed, the answer's marks deciding it, then the store
/// closed with no driver turn and opened again: a driver resuming from it reads the record
/// decided, so it leaves once the field's chunks land rather than waiting on its author's push.
fn landed_reopened(dir: &Path) -> Ran<Vec<String>> {
    let file = "landed.db";
    let (store, x) = held_store(dir, file, &[])?;
    let mut room = Room::new(&store, 3);
    let mut failed = Vec::new();
    let again = BTreeSet::from([(NOTES.to_owned(), x.clone())]);
    let mut tally = Authored::new("tally", 1)?;
    let (counter, rows) = tally.write(&Value::Float64(2.0))?;
    let record = held_push(&x, tally.name, counter);
    room.carried(
        1,
        &record,
        &[(tally.writer, None, rows, tally.field.origin())],
    );
    room.show(&again, &BTreeSet::new())?;
    let author = room.author(1);
    let turn = room
        .ends
        .first()
        .and_then(|end| end.room(storage::room::Room::vector))
        .unwrap_or_default()
        .into_iter()
        .find(|(held, _)| *held == author)
        .map_or(0, |(_, past)| past.saturating_sub(1));
    let mut marks = Marks::default();
    marks.take(&scope(), author, turn);
    if let Some(end) = room.ends.first_mut() {
        drop(
            end.land(&[(
                NOTES,
                &x,
                &[(
                    "tally".to_owned(),
                    marks,
                    vec![("tally".to_owned(), None)],
                    None,
                )],
            )])
            .map_err(|error| error.to_string())?,
        );
    }
    room.show(&again, &BTreeSet::new())?;
    drop(room);
    drop(store);
    let db = dir.join(file).to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let reopened =
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?;
    reopened.migration().prepare(&held_schema()).map_err(held)?;
    let name = storage::reference(NOTES, &x, "tally");
    let (placed, decided) = reopened
        .fields()
        .held(&[], |holds| {
            Ok(holds
                .fields
                .get(&name)
                .map_or_default(|field| (field.placed().len(), field.decided().len())))
        })
        .map_err(held)?
        .0;
    let read = format!("{placed} placed, {decided} decided");
    expect(
        &mut failed,
        "held landed reopened",
        Some(read.as_str()),
        Some("1 placed, 1 decided"),
    );
    Ok(failed)
}

/// A room rank of era 0: account `account`'s device `device`, at `depth` and `turn`.
const fn ranked(account: u32, device: u32, depth: u64, turn: u32) -> sequence::room::Rank {
    sequence::room::Rank {
        era: sequence::room::Era {
            successions: 0,
            removals: 0,
        },
        depth,
        author: Author { account, device },
        turn,
        op: 0,
    }
}

/// A count's value read as a number.
fn tallied(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Float64(sum)) => Some(*sum),
        Some(Value::Int64(sum)) => i32::try_from(*sum).ok().map(f64::from),
        _ => None,
    }
}

/// `owned`: a room row's every write places from room frames alone, ranked by its room order
/// (docs/spec/sync/peers.yaml, Ranked, Placed). A sibling device of the reading end's own account
/// writes a count, framed in the room: the reading end shows it. A record's room frame names a
/// sibling's writer by its tie, and the reading end's own by its tie: a co-member resolves both,
/// so a move of a node a sibling or the reading end inserted shows there.
#[expect(clippy::too_many_lines, reason = "one history, its checks in order")]
fn owned_rows(dir: &Path) -> Ran<Vec<String>> {
    let mut failed = Vec::new();
    let (store, x) = held_store(dir, "owned.db", &[])?;
    let sibling = Author {
        account: 1,
        device: 2,
    };
    let mut room = Room::of(&store, &[author(1), sibling, author(2)]);
    let again = BTreeSet::from([(NOTES.to_owned(), x.clone())]);
    let mut tally = Authored::new("tally", 1)?;
    let (counter, rows) = tally.write(&Value::Float64(3.0))?;
    room.carried(
        1,
        &held_push(&x, "tally", counter),
        &[(tally.writer, None, rows, tally.field.origin())],
    );
    room.show(&again, &BTreeSet::new())?;
    let read = tallied(held_read(&store, &x, "tally")?.as_ref());
    expect_true(
        &mut failed,
        "held sibling",
        read == Some(3.0),
        &format!("read {read:?}, want 3 from the sibling device's room frame"),
    );

    let principal = sequence::chunk::rank::Rank::roomed(NAME);
    let mut sibling = Authored::new("pages", 1)?;
    let (insert, inserted) = sibling.write(&Value::Array(vec![node(1), node(2)]))?;
    let mut writing = Authored::new("pages", 0)?;
    writing
        .field
        .place_room(
            sibling.writer,
            insert,
            (principal, ranked(1, 2, 1, 0)),
            (&inserted, None),
        )
        .map_err(held)?;
    let at = writing.read()?;
    let (move_one, move_rows) = writing.write(&moved(&at, 2, Some(1)))?;
    let mut reading = Authored::new("pages", 2)?;
    reading
        .field
        .place_room(
            sibling.writer,
            insert,
            (principal, ranked(1, 2, 1, 0)),
            (&inserted, None),
        )
        .map_err(held)?;
    reading
        .field
        .place_room(
            writing.writer,
            move_one,
            (principal, ranked(1, 1, 2, 0)),
            (&move_rows, None),
        )
        .map_err(held)?;
    let read = parents(Some(&reading.read()?));
    expect_true(
        &mut failed,
        "held sibling writer named",
        read == vec![(1, None), (2, Some(1))],
        &format!("read {read:?}, want 2 under 1: the move names the sibling's node by its tie"),
    );

    let read = own_ranked()?;
    expect_true(
        &mut failed,
        "held own room rank",
        read.0 == read.1,
        &format!(
            "read {:?} at the reading end, {:?} at a member: the own put ranks by its room frame",
            read.0, read.1
        ),
    );

    let mut inserting = Authored::new("pages", 0)?;
    let (insert, inserted) = inserting.write(&Value::Array(vec![node(1), node(2)]))?;
    inserting
        .field
        .room_ranked(&[insert], (principal, ranked(1, 1, 1, 0)))
        .map_err(held)?;
    let mut mover = Authored::new("pages", 1)?;
    mover
        .field
        .place_room(
            inserting.writer,
            insert,
            (principal, ranked(1, 1, 1, 0)),
            (&inserted, None),
        )
        .map_err(held)?;
    let at = mover.read()?;
    let (move_one, move_rows) = mover.write(&moved(&at, 2, Some(1)))?;
    inserting
        .field
        .place_room(
            mover.writer,
            move_one,
            (principal, ranked(2, 1, 2, 0)),
            (&move_rows, None),
        )
        .map_err(held)?;
    let read = parents(Some(&inserting.read()?));
    expect_true(
        &mut failed,
        "held own writer named",
        read == vec![(1, None), (2, Some(1))],
        &format!("read {read:?}, want 2 under 1: the move names the reading end's node by its tie"),
    );
    Ok(failed)
}

/// `switched sibling`: a sibling device's held frame reaching the reading end while its row shows
/// the answer under its own writes alone places once the device is offline and the row shows its
/// room's frames again (docs/spec/sync/peers.yaml, Released, Placed).
fn switched_sibling(dir: &Path) -> Ran<Vec<String>> {
    let mut failed = Vec::new();
    let (store, x) = held_store(dir, "switched.db", &[])?;
    let sibling = Author {
        account: 1,
        device: 2,
    };
    let mut room = Room::of(&store, &[author(1), sibling, author(2)]);
    store.rooms().landed(NOTES, &x, true).map_err(held)?;
    room.switched.insert(x.clone());
    let mut tally = Authored::new("tally", 1)?;
    let (counter, rows) = tally.write(&Value::Float64(3.0))?;
    room.carried(
        1,
        &held_push(&x, "tally", counter),
        &[(tally.writer, None, rows, tally.field.origin())],
    );
    room.show(&BTreeSet::new(), &room.switched.clone())?;
    room.switched.clear();
    room.show(&BTreeSet::new(), &BTreeSet::new())?;
    let read = tallied(held_read(&store, &x, "tally")?.as_ref());
    expect_true(
        &mut failed,
        "switched sibling",
        read == Some(3.0),
        &format!("read {read:?}, want 3 from the frame that reached the switched row"),
    );
    Ok(failed)
}

/// `reranked`: an own record whose room rank lands above a co-member's frame the reading end
/// placed while the record held none reads as a member placing both in rank order reads
/// (docs/spec/fields/held.yaml, Reranked; docs/spec/sync/peers.yaml, Ranked).
fn reranked() -> Ran<Vec<String>> {
    let mut failed = Vec::new();
    let principal = sequence::chunk::rank::Rank::roomed(NAME);
    let marked = |v: f64| {
        let mut mark = Object::with_capacity(4);
        mark.insert("from", Value::Float64(0.0));
        mark.insert("key", Value::String("b".to_owned()));
        mark.insert("to", Value::Float64(5.0));
        mark.insert("value", Value::Float64(v));
        Value::Object(Object::from([
            ("marks".to_owned(), Value::Array(vec![Value::Object(mark)])),
            ("text".to_owned(), Value::String("hello".to_owned())),
        ]))
    };
    let (reading, member) = framed_over(
        ("body", &rich("hello")),
        &marked(1.0),
        &marked(2.0),
        (principal, ranked(1, 1, 2, 0)),
        (principal, ranked(2, 1, 1, 0)),
    )?;
    expect_true(
        &mut failed,
        "reranked mark",
        reading == member,
        &format!("read {reading:?}, a member placing both {member:?}: the own mark ranks above"),
    );
    let text = |v: &str| Value::String(v.to_owned());
    let (reading, member) = framed_over(
        ("entries", &Value::Array(vec![text("a"), text("b")])),
        &Value::Array(vec![text("b"), text("a")]),
        &Value::Array(vec![text("a")]),
        (principal, ranked(1, 1, 2, 0)),
        (principal, ranked(2, 1, 1, 0)),
    )?;
    expect_true(
        &mut failed,
        "reranked move over a drop",
        reading == member,
        &format!("read {reading:?}, a member placing both {member:?}: the own move ranks above"),
    );
    for (name, own) in [
        (
            "props",
            Value::Object(Object::from([("k".to_owned(), Value::Int64(1))])),
        ),
        ("body", rich("hello")),
    ] {
        let mut reading = Authored::new(name, 0)?;
        let (mine, _) = reading.write(&own)?;
        let mut opened = reopened(&mut reading.field, name)?;
        opened.write_as(reading.writer).map_err(held)?;
        opened
            .room_ranked(&[mine], (principal, ranked(1, 1, 2, 0)))
            .map_err(held)?;
        let tightened = |field: &storage::held::Field| match field {
            storage::held::Field::Kinds(held) => held.folds.tightened,
            storage::held::Field::Text(_) => 0,
        };
        let before = tightened(&opened);
        let first = opened.read().map_err(held)?;
        let again = opened.read().map_err(held)?;
        let refolded = tightened(&opened) - before;
        expect_true(
            &mut failed,
            &format!("reranked reopened {name}"),
            first == own && again == own && refolded == 0,
            &format!(
                "read {first:?} then {again:?}, refolded {refolded} by the reads after the rank; want {own:?} twice and 0"
            ),
        );
    }
    let key = |name: &str, v: i64| Object::from([(name.to_owned(), Value::Int64(v))]);
    let mut reading = Authored::new("props", 0)?;
    let (first, _) = reading.write(&Value::Object(key("a", 1)))?;
    let mut both = key("a", 1);
    both.insert("b", Value::Int64(2));
    let both = Value::Object(both);
    let (second, _) = reading.write(&both)?;
    reading
        .field
        .room_ranked(&[first, second], (principal, ranked(1, 1, 2, 0)))
        .map_err(held)?;
    let ranked_both = reading.read()?;
    let read = reopened(&mut reading.field, "props")?
        .read()
        .map_err(held)?;
    expect_true(
        &mut failed,
        "reranked two records at one rank",
        ranked_both == both && read == both,
        &format!("read {ranked_both:?}, then {read:?} reopened; want {both:?} both times"),
    );
    Ok(failed)
}

/// `rerank growth`: the quadratic gate (AGENTS.md, Principle 7) over a held device's own writes
/// each room-ranked as a send burst ranks them, a co-member's frame over the same names placed
/// between each write and its rank, and every other rank naming two counters: the counted
/// allocations a step (write, place, rank) at 20 and 200 records pending, red where a count, a
/// map or a rich text's marks grows more than twofold (docs/spec/fields/held.yaml, Reranked;
/// docs/spec/sync/peers.yaml, Ranked, Placed).
fn rerank_growth() -> Ran<Vec<String>> {
    let mut failed = Vec::new();
    for name in ["tally", "props", "body"] {
        let [small, big] = [20, 200].map(|pending| reranked_steps(name, pending));
        let (small, big) = (
            small.map_err(|error| format!("{name}: {error}"))?,
            big.map_err(|error| format!("{name}: {error}"))?,
        );
        #[expect(clippy::cast_precision_loss, reason = "allocations, far below 2^52")]
        let growth = big as f64 / small.max(1) as f64;
        println!(
            "queried rerank cost {name}: {small} -> {big} allocations a step at 20 -> 200 pending ({growth:.2}x)"
        );
        expect_true(
            &mut failed,
            &format!("rerank growth {name}"),
            growth <= 2.0,
            &format!("{small} -> {big} allocations a step at 20 -> 200 pending ({growth:.2}x)"),
        );
    }
    Ok(failed)
}

/// [`rerank_growth`]'s allocations a step over its last ten steps, `pending` steps in all.
fn reranked_steps(name: &'static str, pending: u32) -> Ran<u64> {
    const MEASURED: u32 = 10;
    let principal = sequence::chunk::rank::Rank::roomed(NAME);
    let value = |by: i64, at: u32| -> Value {
        let at = i64::from(at);
        match name {
            "tally" => Value::Null,
            "props" => Value::Object(Object::from([(
                format!("k{}", at % 4),
                Value::Int64(by * 1000 + at),
            )])),
            _ => {
                let mut mark = Object::with_capacity(4);
                mark.insert("from", Value::Float64(0.0));
                mark.insert("key", Value::String("b".to_owned()));
                mark.insert("to", Value::Float64(5.0));
                mark.insert(
                    "value",
                    Value::Float64(f64::from(i32::try_from(by * 1000 + at).unwrap_or(i32::MAX))),
                );
                Value::Object(Object::from([
                    ("marks".to_owned(), Value::Array(vec![Value::Object(mark)])),
                    ("text".to_owned(), Value::String("hello".to_owned())),
                ]))
            }
        }
    };
    let seed = if name == "body" {
        rich("hello")
    } else {
        held_empty(name)
    };
    let mut reading = Authored::seeded(name, 0, &seed)?;
    let mut other = Authored::seeded(name, 2, &seed)?;
    let mut held = None;
    let mut spent = 0;
    for at in 0..pending {
        let next = |field: &mut Authored, by: i64| -> Ran<Value> {
            if name != "tally" {
                return Ok(value(by, at));
            }
            Ok(Value::Float64(
                tallied(Some(&field.read()?)).unwrap_or(0.0) + 1.0,
            ))
        };
        let theirs = next(&mut other, 2)?;
        let (theirs, rows) = other.write(&theirs)?;
        let mine = next(&mut reading, 1)?;
        let began = bench_trace::HEAP.thread();
        let (mine, _) = reading.write(&mine)?;
        reading
            .field
            .place_room(
                other.writer,
                theirs,
                (principal, ranked(2, 1, u64::from(2 * at + 1), at)),
                (&rows, None),
            )
            .map_err(held_error)?;
        let counters: Vec<i64> = held.take().into_iter().chain([mine]).collect();
        if at % 2 == 0 {
            held = counters.last().copied();
        } else {
            reading
                .field
                .room_ranked(
                    &counters,
                    (principal, ranked(1, 1, u64::from(2 * at + 2), at)),
                )
                .map_err(held_error)?;
        }
        if at >= pending - MEASURED {
            spent += bench_trace::HEAP
                .thread()
                .blocks
                .saturating_sub(began.blocks);
        }
    }
    Ok(spent / u64::from(MEASURED))
}

fn held_error(error: storage::StorageError) -> String {
    held(error)
}

/// `field` as its flush stores it, opened again: its view stale until a read folds it.
fn reopened(field: &mut storage::held::Field, name: &str) -> Ran<storage::held::Field> {
    let flush = field.flush().map_err(held)?;
    let stored = storage::held::Stored {
        head: flush.head,
        docs: flush
            .docs
            .into_iter()
            .filter_map(|(at, doc, inc, bytes)| Some((at, doc, inc, bytes?)))
            .collect(),
        records: flush
            .records
            .into_iter()
            .filter_map(|(dot, bytes)| Some((dot, bytes?)))
            .collect(),
    };
    storage::held::Field::open(&held_kind(name), &stored).map_err(held)
}

/// The reading end's own unframed write `own` of the field seeded `seed`, then a co-member's
/// frame writing `theirs` at `their_rank` placed there, then the own record ranked `own_rank`:
/// what the reading end reads, and what a member placing both reads.
fn framed_over(
    (name, seed): (&'static str, &Value),
    own: &Value,
    theirs: &Value,
    own_rank: storage::held::Roomed,
    their_rank: storage::held::Roomed,
) -> Ran<(Value, Value)> {
    let mut reading = Authored::seeded(name, 0, seed)?;
    let mut other = Authored::seeded(name, 2, seed)?;
    let (put, put_rows) = other.write(theirs)?;
    let (mine, mine_rows) = reading.write(own)?;
    reading
        .field
        .place_room(other.writer, put, their_rank, (&put_rows, None))
        .map_err(held)?;
    reading.field.room_ranked(&[mine], own_rank).map_err(held)?;
    let mut member = Authored::seeded(name, 3, seed)?;
    member
        .field
        .place_room(other.writer, put, their_rank, (&put_rows, None))
        .map_err(held)?;
    member
        .field
        .place_room(reading.writer, mine, own_rank, (&mine_rows, None))
        .map_err(held)?;
    Ok((reading.read()?, member.read()?))
}

/// The reading end's own put of a map key, its record ranked by its room frame, beside a
/// co-member's concurrent put of the key ranked above it: what the reading end reads, and what a
/// member placing both reads.
fn own_ranked() -> Ran<(Option<Value>, Option<Value>)> {
    let principal = sequence::chunk::rank::Rank::roomed(NAME);
    let key = |value: i64| Value::Object(Object::from([("k".to_owned(), Value::Int64(value))]));
    let mut reading = Authored::new("props", 0)?;
    let (own, own_rows) = reading.write(&key(1))?;
    let own_rank = (principal, ranked(1, 1, 2, 0));
    reading.field.room_ranked(&[own], own_rank).map_err(held)?;
    let mut other = Authored::new("props", 2)?;
    let (put, put_rows) = other.write(&key(2))?;
    let put_rank = (principal, ranked(3, 1, 2, 0));
    reading
        .field
        .place_room(other.writer, put, put_rank, (&put_rows, None))
        .map_err(held)?;
    let mut member = Authored::new("props", 3)?;
    member
        .field
        .place_room(reading.writer, own, own_rank, (&own_rows, None))
        .map_err(held)?;
    member
        .field
        .place_room(other.writer, put, put_rank, (&put_rows, None))
        .map_err(held)?;
    let value = |read: Value| match read {
        Value::Object(fields) => fields.get("k").cloned(),
        _ => None,
    };
    Ok((value(reading.read()?), value(member.read()?)))
}

/// Two co-members' concurrent moves, end 1's of node 2 under node 1 and end 2's of node 1 under
/// node 2, placed at two reading fields in opposite orders: both read one tree, with no cycle
/// (docs/spec/fields/merge.yaml, Last; sync/peers.yaml, Ranked).
#[expect(
    clippy::use_debug,
    reason = "a harness: its report names the values it read"
)]
fn converged(
    (insert, insert_rows): (i64, &[u8]),
    (move_one, move_rows): (i64, &[u8]),
    first: sequence::Writer,
) -> Ran<Vec<String>> {
    use sequence::room::{Author as By, Era, Rank};
    let principal = sequence::chunk::rank::Rank::roomed(NAME);
    let rank = |account: u32, depth: u64, turn: u32| Rank {
        era: Era::default(),
        depth,
        author: By { account, device: 1 },
        turn,
        op: 0,
    };
    let (inserted, one) = (rank(2, 1, 0), rank(2, 2, 1));
    let mut other = Authored::new("pages", 2)?;
    other
        .field
        .place_room(first, insert, (principal, inserted), (insert_rows, None))
        .map_err(held)?;
    let at = other.read()?;
    let (move_two, two_rows) = other.write(&moved(&at, 1, Some(2)))?;
    let two = rank(3, 2, 0);
    let records = [
        (first, insert, inserted, insert_rows.to_vec()),
        (first, move_one, one, move_rows.to_vec()),
        (other.writer, move_two, two, two_rows),
    ];
    let mut views = Vec::new();
    for order in [[0, 1, 2], [0, 2, 1]] {
        let mut reading = Authored::new("pages", 3)?;
        for at in order {
            if let Some((writer, counter, rank, rows)) = records.get(at) {
                reading
                    .field
                    .place_room(*writer, *counter, (principal, *rank), (rows, None))
                    .map_err(held)?;
            }
        }
        views.push(parents(Some(&reading.read()?)));
    }
    let mut failed = Vec::new();
    let one_view = views.first() == views.get(1);
    let acyclic = views
        .first()
        .is_some_and(|view| view.len() == 2 && view.iter().any(|(_, parent)| parent.is_none()));
    expect_true(
        &mut failed,
        "held tree concurrent moves",
        one_view && acyclic,
        &format!("read {views:?}, want one view with a root in both orders"),
    );
    if one_view && acyclic {
        println!(
            "queried held tree concurrent moves: both orders read {:?}",
            views.first()
        );
    }
    Ok(failed)
}

/// The store's reads, writes and scans the reading end's render of one co-member's tree move costs
/// over a landed tree of `nodes` nodes, and the keyspace that took the most: the co-member's field
/// and the reading end's seeded from one landed value, the move's render measured.
fn held_cost(dir: &Path, nodes: usize) -> Ran<([u64; 3], String)> {
    let db = dir
        .join(format!("held-cost-{nodes}.db"))
        .to_string_lossy()
        .into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = Arc::new(
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?,
    );
    store.migration().prepare(&held_schema()).map_err(held)?;
    let x = row(0);
    let tree = Value::Array(
        (0..nodes)
            .map(|v| node(i64::try_from(v).unwrap_or(0)))
            .collect(),
    );
    let mut fields = Object::new();
    for (field, ..) in HELD {
        fields.insert(field, held_empty(field));
    }
    fields.insert("pages", tree.clone());
    fields.insert("_creationTime", Value::Float64(1.0));
    store
        .remote()
        .page()
        .write(RemotePageWrite {
            withheld: Vec::new(),
            subscription: "held".to_owned(),
            members: Membership::Whole(vec![RemoteMember {
                table: NOTES.to_owned(),
                server_document_id: x.clone(),
            }]),
            projections: vec![AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: None,
                server_document_id: x.clone(),
                plain_hash: format!("{:064x}", 1),
                row: Some(value::Shared::from(&Value::Object(fields))),
                logical_clock: Some(1),
                received_time: 1,
            }],
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 1,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
            landed: Vec::new(),
        })
        .map_err(held)?;
    store.rooms().landed(NOTES, &x, false).map_err(held)?;
    let mut room = Room::new(&store, 2);
    let again = BTreeSet::from([(NOTES.to_owned(), x.clone())]);
    let mut pages = Authored::seeded("pages", 1, &tree)?;
    let mut measured = std::collections::BTreeMap::new();
    for (step, (v, under)) in [(1, Some(0)), (3, Some(2))].into_iter().enumerate() {
        let at = pages.read()?;
        let (counter, rows) = pages.write(&moved(&at, v, under))?;
        let record = held_push(&x, "pages", counter);
        let counts = storage::operated(&mut || {
            room.carried(
                1,
                &record,
                &[(pages.writer, None, rows.clone(), pages.field.origin())],
            );
            if let Some(end) = room.ends.first_mut() {
                drop(end.again(&again).expect("room event"));
            }
            Ok(())
        })
        .map_err(held)?;
        if step == 1 {
            measured = counts;
        }
    }
    let read = parents(held_read(&store, &x, "pages")?.as_ref());
    if !read.contains(&(3, Some(2))) || !read.contains(&(1, Some(0))) {
        return Err(format!(
            "queried held cost: the moves did not show at {nodes} nodes"
        ));
    }
    let most = measured
        .iter()
        .max_by_key(|(_, counts)| counts.iter().sum::<u64>())
        .map_or_default(|(label, counts)| format!("{label} {counts:?}"));
    Ok((total(&measured), most))
}

/// One own record over the title of `id`, framed and claimed at the reading end as its commit
/// does: its push's mutation id and how many claims it made.
fn claim_one(room: &mut Room, at: u64, id: &str, signer: &seal::Seed) -> Ran<(String, usize)> {
    let record = push(vec![edit(id, &format!("r{at}"))], 1_000 + at);
    let written = Writes {
        images: record.after_images.clone(),
        unset: Vec::new(),
    };
    let mut made = 0;
    let stream = room.ends.get_mut(0).ok_or("no end")?;
    super::framed(stream, |event, stream| {
        frames(
            event,
            &[stream],
            (&record, &written, &[]),
            &|_, table, _, _| Ok(table == NOTES),
            &mut |_, stream, order, named| {
                made += stream.claiming(order, named, &record.mutation_id).len();
                stream
                    .framing(order, named, Principal::default(), &mut |digest| {
                        signer.roomed(digest)
                    })
                    .map(|frame| frame.header.digest)
            },
        )
    });
    room.pump();
    Ok((record.mutation_id, made))
}

/// docs/spec/sync/peers.yaml, Superseded: a foreign write A of a title stands placed; own records
/// R1, R2, R3 overwrite it in turn. R1's push carries the one claim of A, R2's none while R1 is
/// queued, for the deployment passes a claim that stands for no record on to the next that
/// overwrites the cell blind; R1 refused, the end frees its claim and R3 carries it again, so the
/// pushes queued hold each foreign cell once while its claimant waits.
fn firstclaim() -> Ran<Vec<String>> {
    let signer = seal::Seed::take(seed(author(1))).ok_or("no signer")?;
    let id = row(0);
    let mut room = Room::new(&memory(), 2);
    room.write(1, vec![edit(&id, "A")]);
    let (first, one) = claim_one(&mut room, 1, &id, &signer)?;
    let (_, two) = claim_one(&mut room, 2, &id, &signer)?;
    drop(
        room.ends
            .get_mut(0)
            .ok_or("no end")?
            .settled(&first, true)
            .map_err(|error| error.to_string())?,
    );
    let (_, three) = claim_one(&mut room, 3, &id, &signer)?;
    println!(
        "queried firstclaim: R1 claims {one}, R2 claims {two} while R1 is queued, R1 refused, R3 claims {three}"
    );
    Ok(if [one, two, three] == [1, 0, 1] {
        Vec::new()
    } else {
        vec!["firstclaim".to_owned()]
    })
}
