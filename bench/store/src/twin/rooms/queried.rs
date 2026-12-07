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
//!   value, framed from the record's real after-image, frames none of that value as its own, so
//!   the co-member's rejection takes the row back to this end's;
//! - **landed unchanged**: the deployment's copy landing unchanged (the hash the store holds) on a
//!   row showing a co-member's value lands and shows that copy;
//! - **crash rejected**: a crash between an answer's page and the core's landing of its row, the
//!   row rendered again at the reopen, and the co-member's frame then rejected: the row shows that
//!   answer, never what it held before it;
//!
//! and **cost**: the rows and cells one co-member's frame renders, at 2 and 20 members.
//!
//! `main` reads the row with the render step skipped, as main's core did: the co-member's edit
//! never reaches the read.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use remote::link::room::{Author, Device, Lease, Member, Named, Out, Principal, Stream, frames};
use storage::push::{Image, Push, Runtime};
use storage::{
    AuthoritativeRow, EmbeddedStore, Membership, RemoteMember, RemotePageWrite, StoreSchema,
    TableDef, TablePlacement,
};
use value::{Object, Value};

use super::super::Out as Ran;
use super::super::deployment::held;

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
        let account = u8::try_from(end + 1).unwrap_or(0);
        let left = self.left.get(end).cloned().unwrap_or_default();
        if let Some(stream) = self.ends.get_mut(end)
            && let Some(signer) = seal::Seed::take(vec![account; 32])
        {
            frames(
                &mut [stream],
                &record,
                &|_, table, id, _| table == NOTES && !left.contains(id),
                &mut |_, stream, named| {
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
    own(&store, &x, (TITLE, "b1"), "own")?;
    room.write(0, vec![edit(&x, "b1")]);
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
    room.write(0, own(&store, &owned, (TITLE, "c1"), "own-c1")?);
    room.write(1, vec![edit(&owned, "a5")]);
    read(&mut room, false, "under shown", &owned, "a5")?;
    room.reject(1, 6);
    read(&mut room, false, "own under", &owned, "c1")?;
    room.write(1, vec![edit(&owned, "a6")]);
    read(&mut room, false, "other shown", &owned, "a6")?;
    room.write(0, own(&store, &owned, ("tag", "t2"), "own-t2")?);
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
    Ok(failed)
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

/// This end's own record `mutation` patching `field` of row `id`, as its run commits it: the
/// after-images its queued push holds, which the core frames.
fn own(
    store: &EmbeddedStore,
    id: &str,
    (field, title): (&str, &str),
    mutation: &str,
) -> Ran<Vec<Image>> {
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
        .push(mutation)
        .map_err(held)?
        .map(|push| push.after_images)
        .filter(|images| !images.is_empty())
        .ok_or_else(|| format!("{mutation} queued no after-image"))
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
    let ran = history(&dir, false);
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
            costs.iter().all(Result::is_ok)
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
