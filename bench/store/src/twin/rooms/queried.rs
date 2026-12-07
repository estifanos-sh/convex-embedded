//! `twin rooms queried`: what a member's reads show of a co-member's room writes
//! (docs/spec/sync/peers.yaml, Released, Ranked, Departed; docs/spec/fields/disclosure.yaml,
//! Withheld). Two accounts' room streams (`remote::link::room`) exchange real wire frames, each
//! signed by its device key; the reading end holds a real store whose rows its room renders into
//! (`Stream::shown`, `storage` `rooms().show`, as the core's `Rooms::show` writes them each turn),
//! and every check reads the row as a query's `get` reads it (`doc().image`), and a withheld row as
//! its run finds it (`remote().doc().unstored`). The checks, in one history:
//!
//! - **shown**: a co-member's offline edit shows in the reading end's row;
//! - **switched**: the row's answer landing online shows the answer, no foreign cell;
//! - **replaced**: offline again, the undecided frame shows again over that answer;
//! - **ranked**: a later frame of the co-member stands over its earlier one;
//! - **rejected**: its author's `rejected` takes a frame back, the earlier frame standing again,
//!   then the answer once none stands;
//! - **own**: this end's own later write stands over the co-member's, and stays when the
//!   co-member's frame is decided;
//! - **deleted**: a co-member's delete hides the row, its rejection brings it back;
//! - **withheld**: a co-member's move out of the room withholds the row: no read finds it and a
//!   run naming it is refused `EMBEDDED_PENDING` offline;
//! - **own under**: this end's own write, outranked by a later co-member frame, shows again at
//!   that frame's rejection (Superseded), not the rejected value;
//! - **own other field**: this end's own write of another field of a row showing a co-member's
//!   value, framed from what its run wrote, frames none of that value as its own, so the
//!   co-member's rejection takes the row back to this end's;
//! - **landed unchanged**: the deployment's copy landing unchanged (the hash the store holds) on a
//!   row showing a co-member's value lands and shows that copy;
//! - **crash rejected**: a crash between an answer's page and the core's landing of its row, the
//!   row rendered again at the reopen, and the co-member's frame then rejected: the row shows that
//!   answer, never what it held before it;
//!
//! - **inserted**: a co-member's insert of a row the reading end lacks shows the row whole, its
//!   later edit overlays it, the insert landing under its hosted id (an answer whose unit names
//!   the insert's frame as a source) retires the row its minted id showed, so it never shows
//!   twice, and its delete takes it away;
//! - **waiting**: a co-member's field-log row of a field the reading end has not landed waits,
//!   and files once the field's feed lands it, no cell of the room moving;
//! - **summed**: a co-member's count adds its sum over what the row holds, and its rejection takes
//!   it back (fields/conflicts.yaml, Exact);
//! - **logged** (rich text and a list): a co-member's field-log row files as its writer's pending
//!   row and renders with the field (Placed); two co-members' concurrent rows reaching two reading
//!   ends in opposite orders render one value holding both (fields/conflicts.yaml, Siblings); a
//!   rejected frame's row is asked of the deployment's log (fields/log.yaml, Spent);
//! - **settled foreign**, **patch claims**, **patch framed**, **own equal**: an own record frames
//!   and settles by what its run wrote, never the rest of its row (`written`);
//!
//! and **cost**: the rows and cells one co-member's frame renders, at 2 and 20 members, and the
//! store reads, writes and scans one co-member's one-character text edit costs at 1x and 10x the
//! document's length.
//!
//! `main` reads the row with the render step skipped, as main's core did: the co-member's edit
//! never reaches the read.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use remote::link::room::{Author, Device, Lease, Member, Named, Out, Principal, Stream, frames};
use sequence::room::Marks;
use storage::push::{FieldRow, Image, Insert, Push, Runtime};
use storage::{
    AuthoritativeRow, EmbeddedStore, Membership, Rejection, RemoteMember, RemotePageWrite,
    RemoteRowTarget, RemoteSettlementOutcome, RemoteSettlementWrite, SettledRows, StoreSchema,
    TableDef, TablePlacement, Writes,
};
use value::{Object, Value};

use super::super::Out as Ran;
use super::super::deployment::held;
use super::super::shown::{Note, Shape, rich, texted};

const ROOM: [u8; 32] = [7; 32];
const NAME: &str = "s1";
const NOTES: &str = "notes";
const TITLE: &str = "title";

struct All;

impl Lease for All {
    fn covers(&self, _: u32, _: &[Named]) -> bool {
        true
    }
}

fn key(account: u8) -> [u8; 32] {
    seal::Seed::take(vec![account; 32]).map_or([account; 32], |seed| seed.key())
}

const fn author(account: u8) -> Author {
    Author {
        account: account as u32,
        device: 1,
    }
}

fn members(accounts: u8) -> Vec<Member> {
    (1..=accounts)
        .map(|account| Member {
            root: [100 + account; 32],
            admitted: [200 + account; 32],
            devices: vec![Device {
                key: key(account),
                author: author(account),
            }],
        })
        .collect()
}

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![Arc::new(TableDef {
            name: NOTES.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })],
    }
}

fn row(at: usize) -> String {
    bench_trace::fixture::minted(NOTES, at)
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
        store.rooms().landed(NOTES, id).map_err(held)?;
    }
    Ok(())
}

/// The page [`land`] writes, without the core's landing of its rows after it: the store as a
/// crash between the two leaves it.
fn page(store: &EmbeddedStore, rows: &[(&str, &str)], clock: i64) -> Ran<()> {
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
    store
        .remote()
        .page()
        .write(RemotePageWrite {
            withheld: Vec::new(),
            subscription: format!("s{clock}"),
            members: Membership::Whole(
                rows.iter()
                    .map(|(id, _)| RemoteMember {
                        table: NOTES.to_owned(),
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
    Image::Value {
        table: NOTES.to_owned(),
        row_id: id.to_owned(),
        value: image(title),
        collaborative: Vec::new(),
        creation_time: 1.0,
    }
}

/// The ends' streams, end 0 the reading device, and the rows each moved out of the room.
struct Room {
    ends: Vec<Stream>,
    left: Vec<BTreeSet<String>>,
    counter: u64,
    /// The rows whose answer landed online, which show no foreign cell.
    switched: BTreeSet<String>,
}

impl Room {
    fn new(accounts: u8) -> Self {
        let members = members(accounts);
        let mut ends: Vec<Stream> = (1..=accounts)
            .map(|account| {
                Stream::new(
                    NAME,
                    ROOM,
                    key(account),
                    author(account),
                    &[account; 32],
                    &members,
                )
            })
            .collect();
        for (at, end) in ends.iter_mut().enumerate() {
            for other in 1..=accounts {
                if usize::from(other) != at + 1 {
                    end.linked(u32::from(other), &key(other));
                }
            }
        }
        let count = ends.len();
        Self {
            ends,
            left: vec![BTreeSet::new(); count],
            counter: 0,
            switched: BTreeSet::new(),
        }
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
        let account = u8::try_from(end + 1).unwrap_or(0);
        let mut framed = 0;
        let left = self.left.get(end).cloned().unwrap_or_default();
        if let Some(stream) = self.ends.get_mut(end)
            && let Some(signer) = seal::Seed::take(vec![account; 32])
        {
            frames(
                &mut [stream],
                (record, written),
                &|_, table, id, _| table == NOTES && !left.contains(id),
                &mut |_, stream, named| {
                    framed += named.len();
                    stream
                        .frame(
                            named,
                            Principal::default(),
                            &mut |digest| signer.roomed(digest),
                            &All,
                        )
                        .header
                        .digest
                },
            );
        }
        self.pump();
        framed
    }

    fn pump(&mut self) {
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
                return;
            }
            for (from, link, bytes) in sent {
                let to = usize::try_from(link).unwrap_or(usize::MAX).wrapping_sub(1);
                let at = u32::try_from(from + 1).unwrap_or(0);
                if let Some(end) = self.ends.get_mut(to) {
                    end.bytes(at, &bytes, &All);
                }
            }
        }
    }

    /// The reading end's renders written into `store`'s rows, `again` rendered whole and
    /// `switched` showing no foreign cell, as the core writes them each turn: the rows and cells
    /// rendered.
    fn show(
        &mut self,
        store: &EmbeddedStore,
        again: &BTreeSet<(String, String)>,
        switched: &BTreeSet<String>,
    ) -> Ran<(usize, usize)> {
        let Some(end) = self.ends.first_mut() else {
            return Ok((0, 0));
        };
        let (mut rows, mut cells) = (0, 0);
        for (table, id, shown) in end.shown(again) {
            rows += 1;
            cells += shown.len();
            let shown = if switched.contains(&id) {
                shown
                    .into_iter()
                    .map(|(field, _)| (field, storage::room::Shown::Base))
                    .collect()
            } else {
                shown
            };
            store.rooms().show(&table, &id, &shown).map_err(held)?;
        }
        Ok((rows, cells))
    }

    fn author(end: usize) -> Author {
        author(u8::try_from(end + 1).unwrap_or(0))
    }

    /// `end`'s `rejected` verdict of its frame at `turn`, as `end` itself takes it.
    fn rejected(&mut self, end: usize, turn: u32) {
        if let Some(own) = self.ends.get_mut(end) {
            own.order().reject(Self::author(end), turn);
        }
    }

    /// What the co-member (end 1) reads of `field` of row `id`: the value of the reading end's
    /// write standing there, none where none does.
    fn far(&mut self, id: &str, field: &str) -> Option<String> {
        let again = BTreeSet::from([(NOTES.to_owned(), id.to_owned())]);
        let end = self.ends.get_mut(1)?;
        end.shown(&again)
            .into_iter()
            .filter(|(_, row, _)| row == id)
            .flat_map(|(_, _, cells)| cells)
            .find_map(|(at, shown)| match shown {
                storage::room::Shown::Value(Some(Value::String(text))) if at == field => Some(text),
                _ => None,
            })
    }

    /// `end`'s `rejected` verdict of its frame at `turn`, as the reading end takes it.
    fn reject(&mut self, end: usize, turn: u32) {
        if let Some(reading) = self.ends.first_mut() {
            reading.order().reject(Self::author(end), turn);
        }
    }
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

fn history(dir: &Path, main: bool) -> Ran<Vec<String>> {
    let db = dir.join("queried.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store =
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?;
    store.migration().prepare(&schema()).map_err(held)?;
    let (x, y, z) = (row(0), row(1), row(2));
    let (owned, unchanged, crashed) = (row(3), row(4), row(5));
    land(&store, &[(&x, "base"), (&y, "y0"), (&z, "z0")], 1)?;
    land(&store, &[(&owned, "w0")], 5)?;
    land(&store, &[(&unchanged, "v0")], 6)?;
    land(&store, &[(&crashed, "u0")], 7)?;
    let mut room = Room::new(2);
    let mut failed = Vec::new();
    let none = BTreeSet::new();
    let mut read =
        |room: &mut Room, again: &BTreeSet<(String, String)>, check: &str, id: &str, want: &str| {
            if !main {
                room.show(&store, again, &room.switched.clone())?;
            }
            expect(
                &mut failed,
                check,
                title(&store, id)?.as_deref(),
                Some(want),
            );
            Ok::<(), String>(())
        };

    room.write(1, vec![edit(&x, "a1")]);
    if main {
        let read = title(&store, &x)?;
        if read.as_deref() != Some("a1") {
            failed.push("main shown".to_owned());
        }
        return Ok(failed);
    }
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
        room.show(&store, &again, &room.switched.clone())?;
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
    room.show(store, &none, &switched)?;
    expect(failed, "inserted", title(store, &w)?.as_deref(), Some("n1"));
    room.write(1, vec![edit(&w, "n2")]);
    room.show(store, &none, &switched)?;
    expect(
        failed,
        "inserted edited",
        title(store, &w)?.as_deref(),
        Some("n2"),
    );
    let hosted = row(8);
    let author = Room::author(1);
    let next = room
        .ends
        .first_mut()
        .and_then(|end| {
            end.order()
                .vector()
                .into_iter()
                .find(|(held, _)| *held == author)
        })
        .map_or(0, |(_, next)| next);
    let reference = room.ends.first_mut().and_then(|end| {
        end.order()
            .header(author, next.saturating_sub(2))
            .map(|(header, _)| header.reference())
    });
    land(store, &[(&hosted, "n2")], 9)?;
    let mut marks = Marks::default();
    marks.take(author, next.saturating_sub(1));
    if let Some(end) = room.ends.first_mut() {
        end.land(
            NOTES,
            &hosted,
            "",
            &[(TITLE.to_owned(), reference), ("tag".to_owned(), reference)],
            marks,
        );
    }
    room.show(store, &none, &BTreeSet::from([hosted.clone()]))?;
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
    room.show(store, &none, &switched)?;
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
    let (none, switched) = (BTreeSet::new(), BTreeSet::new());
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
    room.show(store, &none, &switched)?;
    let want = format!("{:?}", Value::Float64(2.0));
    expect(failed, "summed", count(store, id)?.as_deref(), Some(&want));
    room.reject(1, 13);
    room.show(store, &none, &switched)?;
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
fn render(
    notes: &[Note],
    rows: &[sequence::fold::Row],
    order: [usize; 2],
    main: bool,
) -> Ran<Room> {
    let mut room = Room::new(3);
    for end in order {
        let (Some(note), Some(row)) = (notes.get(end + 1), rows.get(end)) else {
            continue;
        };
        room.counter += 1;
        let record = fielded(note, row, room.counter);
        room.framed(end + 1, &record);
    }
    if !main && let Some(reader) = notes.first() {
        room.show(&reader.store, &BTreeSet::new(), &BTreeSet::new())?;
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
fn logged(dir: &Path, main: bool, shape: Shape, edits: [Value; 2]) -> Ran<Logged> {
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
    let mut room = render(&first, &rows, [0, 1], main)?;
    let one = first
        .first()
        .ok_or_else(|| "queried: no reading end".to_owned())?;
    let read = one.value()?;
    room.reject(1, 0);
    if !main {
        room.show(&one.store, &BTreeSet::new(), &BTreeSet::new())?;
    }
    let asked = one.store.fields().asking(16).map_err(held)?.len();
    render(&second, &rows, [1, 0], main)?;
    let two = second
        .first()
        .ok_or_else(|| "queried: no reading end".to_owned())?;
    Ok(Logged {
        first: read,
        second: two.value()?,
        asked,
    })
}

/// A co-member's field-log row of a field the reading end has not landed: it waits, and files
/// once the field's feed lands it, though no cell of the room moves.
fn waiting(dir: &Path, failed: &mut Vec<String>) -> Ran<()> {
    let shape = Shape::Rich;
    let mut notes = notes(dir, "waiting", shape)?;
    let (table, id, field) = notes
        .first()
        .ok_or_else(|| "queried: no reading end".to_owned())?
        .place();
    let sent = notes
        .get_mut(1)
        .ok_or_else(|| "queried: no co-member".to_owned())?
        .put(rich("hi"))?;
    let row = sent
        .row
        .ok_or_else(|| "queried: an edit carried no row".to_owned())?;
    let reader = notes
        .first_mut()
        .ok_or_else(|| "queried: no reading end".to_owned())?;
    reader.paged_with(&field, shape.empty())?;
    let mut room = Room::new(2);
    room.counter += 1;
    let record = fielded(
        notes
            .get(1)
            .ok_or_else(|| "queried: no co-member".to_owned())?,
        &row,
        room.counter,
    );
    room.framed(1, &record);
    let reader = notes
        .first_mut()
        .ok_or_else(|| "queried: no reading end".to_owned())?;
    room.show(&reader.store, &BTreeSet::new(), &BTreeSet::new())?;
    let before = texted(&reader.value()?);
    let fields = reader.store.fields();
    fields.changed().map_err(held)?;
    fields
        .grant_all(&[(table, id, field, "cap".to_owned(), 5)])
        .map_err(held)?;
    reader.landed_at(5)?;
    let after = texted(&reader.value()?);
    expect(failed, "waiting unlanded", Some(before.as_str()), Some(""));
    expect(failed, "waiting landed", Some(after.as_str()), Some("hi"));
    Ok(())
}

/// The logged checks for rich text and a list.
fn fields(dir: &Path, main: bool, failed: &mut Vec<String>) -> Ran<()> {
    let item = |text: &str| {
        Value::Object(Object::from([(
            "text".to_owned(),
            Value::String(text.to_owned()),
        )]))
    };
    let cases = [
        (
            Shape::Rich,
            [rich("world"), rich("say")],
            ["worldsay", "sayworld"],
        ),
        (
            Shape::Items,
            [Value::Array(vec![item("a")]), Value::Array(vec![item("b")])],
            ["a,b", "b,a"],
        ),
    ];
    for (shape, edits, both) in cases {
        let name = shape.field();
        let logged = logged(dir, main, shape, edits)?;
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
    let (none, switched) = (BTreeSet::new(), BTreeSet::new());
    room.write(
        1,
        vec![Image::Deleted {
            table: NOTES.to_owned(),
            row_id: y.to_owned(),
        }],
    );
    room.show(store, &none, &switched)?;
    expect(failed, "deleted", title(store, y)?.as_deref(), None);
    room.reject(1, 3);
    room.show(store, &none, &switched)?;
    expect(
        failed,
        "deleted rejected",
        title(store, y)?.as_deref(),
        Some("y0"),
    );

    room.write(1, vec![edit(z, "z1")]);
    room.show(store, &none, &switched)?;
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
    room.show(store, &none, &switched)?;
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
                table: NOTES.to_owned(),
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
    store
        .run()
        .finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })
        .map_err(held)?;
    store
        .remote()
        .envelope()
        .written(mutation)
        .map_err(held)?
        .ok_or_else(|| format!("{mutation} queued no push"))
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
            mutation_id: push.mutation_id.clone(),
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
    let store =
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?;
    store.migration().prepare(&schema()).map_err(held)?;
    let (settled, patched, equal) = (row(8), row(9), row(10));
    land(
        &store,
        &[(&settled, "s0"), (&patched, "p0"), (&equal, "q0")],
        1,
    )?;
    let mut room = Room::new(2);
    let mut failed = Vec::new();
    let (none, switched) = (BTreeSet::new(), BTreeSet::new());

    let (first, wrote) = queued(&store, &settled, ("tag", "t6"), "first")?;
    room.committed(0, (&first, &wrote));
    room.write(1, vec![set(&settled, TITLE, "f5")]);
    room.show(&store, &none, &switched)?;
    let (applied, wrote) = queued(&store, &settled, ("tag", "t7"), "applied")?;
    room.committed(0, (&applied, &wrote));
    let (later, wrote) = queued(&store, &settled, ("tag", "t8"), "later")?;
    room.committed(0, (&later, &wrote));
    room.show(&store, &none, &switched)?;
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
    room.show(&store, &none, &switched)?;
    settle(
        &store,
        &later,
        RemoteSettlementOutcome::Rejected {
            rejection: Rejection::Rejected,
            schedules: Vec::new(),
            targets: vec![RemoteRowTarget {
                table: NOTES.to_owned(),
                local_document_id: settled.clone(),
                retain: false,
            }],
            projections: Vec::new(),
        },
    )?;
    room.show(&store, &none, &switched)?;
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
    room.show(&store, &none, &switched)?;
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
    room.show(&store, &none, &switched)?;
    let (same, wrote) = queued(&store, &equal, (TITLE, "e5"), "equal")?;
    room.committed(0, (&same, &wrote));
    room.show(&store, &none, &switched)?;
    room.reject(1, 2);
    room.rejected(1, 2);
    room.show(&store, &none, &switched)?;
    expect(
        &mut failed,
        "own equal",
        room.far(&equal, TITLE).as_deref(),
        Some("e5"),
    );
    Ok(failed)
}

/// The rows and cells one co-member's frame renders at the reading end, every member having
/// written its own row and the shared one first.
fn cost(dir: &Path, members: u8) -> Ran<(usize, usize)> {
    let db = dir
        .join(format!("cost-{members}.db"))
        .to_string_lossy()
        .into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store =
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?;
    store.migration().prepare(&schema()).map_err(held)?;
    let ids: Vec<String> = (0..=usize::from(members)).map(row).collect();
    let rows: Vec<(&str, &str)> = ids.iter().map(|id| (id.as_str(), "base")).collect();
    land(&store, &rows, 1)?;
    let mut room = Room::new(members);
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
    room.show(&store, &none, &BTreeSet::new())?;
    if let Some(shared) = ids.first() {
        room.write(1, vec![edit(shared, "last")]);
    }
    room.show(&store, &none, &BTreeSet::new())
}

/// The store's reads, writes and scans the reading end's render of one co-member's
/// one-character edit to a rich text of `length` characters costs, summed over every keyspace, and
/// the keyspace that took the most: the text's first row rendered before, the edit's measured.
fn edited(dir: &Path, length: usize) -> Ran<([u64; 3], String)> {
    let mut notes = notes(dir, &format!("cost-{length}"), Shape::Rich)?;
    let mut text = "x".repeat(length);
    let mut room = Room::new(3);
    let mut rendered = Vec::new();
    for edit in 0..2 {
        if edit == 1 {
            text.push('y');
        }
        let note = notes
            .get_mut(1)
            .ok_or_else(|| "queried: no co-member".to_owned())?;
        let sent = note.put(rich(&text))?;
        let row = sent
            .row
            .ok_or_else(|| "queried: an edit carried no row".to_owned())?;
        room.counter += 1;
        let record = fielded(note, &row, room.counter);
        room.framed(1, &record);
        let reader = notes
            .first()
            .ok_or_else(|| "queried: no reading end".to_owned())?;
        rendered = room
            .ends
            .first_mut()
            .map_or_default(|end| end.shown(&BTreeSet::new()));
        if edit == 0 {
            for (table, id, shown) in &rendered {
                reader.store.rooms().show(table, id, shown).map_err(held)?;
            }
        }
    }
    let reader = notes
        .first()
        .ok_or_else(|| "queried: no reading end".to_owned())?;
    let counted = storage::operated(&mut || {
        for (table, id, shown) in &rendered {
            reader.store.rooms().show(table, id, shown)?;
        }
        Ok(())
    })
    .map_err(held)?;
    if texted(&reader.value()?) != text {
        return Err(format!(
            "queried cost: the {length}-character edit did not show"
        ));
    }
    let mut total = [0; 3];
    let mut most = (0, String::new());
    for (label, counts) in counted {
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
    let main = std::fs::create_dir_all(dir.join("main"))
        .map_err(|error| error.to_string())
        .and_then(|()| history(&dir.join("main"), true));
    if let Ok(failed) = &main {
        println!(
            "queried main (no render step): {}",
            if failed.is_empty() {
                "shows"
            } else {
                "the co-member's edit never reaches the read (the red main held)"
            }
        );
    }
    let main_fields = std::fs::create_dir_all(dir.join("main-fields"))
        .map_err(|error| error.to_string())
        .and_then(|()| {
            let mut failed = Vec::new();
            fields(&dir.join("main-fields"), true, &mut failed).map(|()| failed)
        });
    if let Ok(failed) = &main_fields {
        println!(
            "queried main fields (no render step): {} of 6 red",
            failed.len()
        );
    }
    let ran = history(&dir, false).and_then(|mut failed| {
        fields(&dir, false, &mut failed)?;
        failed.extend(written(&dir)?);
        waiting(&dir, &mut failed)?;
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
    let costs = [2, 20].map(|members| cost(&dir, members));
    std::fs::remove_dir_all(&dir).ok();
    for (members, cost) in [2, 20].iter().zip(&costs) {
        match cost {
            Ok((rows, cells)) => println!(
                "queried cost at {members} members: one co-member frame rendered {rows} row(s), {cells} cell(s)"
            ),
            Err(error) => println!("queried cost at {members} members: threw {error}"),
        }
    }
    match ran {
        Ok(failed) if failed.is_empty() => {
            println!("queried: green");
            costs.iter().all(Result::is_ok) && edits.iter().all(Result::is_ok)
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
