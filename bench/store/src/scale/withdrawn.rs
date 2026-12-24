//! `scale withdrawn`: a frame of `n` rows, each a plain field and a collaborative one, whose
//! author's signed `rejected` lists units of it, read in the bytes a link brings
//! (docs/spec/sync/peers.yaml, Withdrawn, Listed).
#![expect(
    clippy::arc_with_non_send_sync,
    reason = "a harness reaches its store on one thread; a room's stream holds it by `Arc`"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use remote::link::room::{
    Author, Device, Era, Member, Message, Named, Out, Principal, Scope, Stream,
};
use storage::room::Frame;
use storage::{EmbeddedStore, StorageError, Value};

use super::store::{NOTES, note, notes, put, settle};

const ROWS: usize = 4;
const PLAIN: &str = "title";
const MERGED: &str = "tags";
const LINK: u32 = 1;
/// The device whose frame every case writes, and another device of its account.
const WRITER: u8 = 1;
const SIBLING: u8 = 4;
const PUSH: &str = "framed";
/// The title the deployment answers for each of the frame's rows, folded over the frame's own.
const ANSWERED: &str = "answered";

/// The wire tag of a `rejected` and the tag its statement opens with.
const REJECTED: u64 = 11;
const STATED: u8 = 3;

fn author(device: u8) -> Author {
    if device == SIBLING {
        Author {
            account: u32::from(WRITER),
            device: 2,
        }
    } else {
        Author {
            account: u32::from(device),
            device: 1,
        }
    }
}

fn seed(device: u8) -> seal::Seed {
    seal::Seed::fresh(&mut seal::Entropy::new([device; 32]))
}

/// The room's accounts and their devices, the writer's removed from its own if `dropped`.
fn members(dropped: bool) -> Vec<Member> {
    (1..=3)
        .map(|account| {
            let writes = account == WRITER;
            let seated = std::iter::once(account)
                .filter(|_| !(writes && dropped))
                .chain(writes.then_some(SIBLING));
            Member {
                root: [account; 32],
                admitted: [account; 32],
                devices: seated
                    .map(|device| Device {
                        key: seed(device).key(),
                        author: author(device),
                    })
                    .collect(),
                removed: (writes && dropped)
                    .then(|| author(WRITER))
                    .into_iter()
                    .collect(),
            }
        })
        .collect()
}

/// One member's device in the room, and what its links refused.
struct Peer {
    device: u8,
    path: String,
    stream: Option<Stream>,
    refused: BTreeSet<&'static str>,
    /// The room's accounts as the logs the device read last seat them.
    roster: Vec<Member>,
}

impl Peer {
    fn open(dir: &Path, case: &str, device: u8) -> Result<Self, StorageError> {
        Self::seated(dir, case, device, members(false))
    }

    /// [`Peer::open`], over the logs that seat `roster`.
    fn seated(
        dir: &Path,
        case: &str,
        device: u8,
        roster: Vec<Member>,
    ) -> Result<Self, StorageError> {
        let mut peer = Self {
            device,
            path: crate::fixture::fresh(dir, &format!("withdrawn-{case}-{device}")),
            stream: None,
            refused: BTreeSet::new(),
            roster,
        };
        peer.reopen()?;
        Ok(peer)
    }

    /// Closes the device's store and stream, if it holds them, and opens both over what it kept.
    fn reopen(&mut self) -> Result<(), StorageError> {
        self.reopened(false)
    }

    /// [`Peer::reopen`], its store emptied first if `emptied` (docs/spec/storage/end.md, Corrupt).
    fn reopened(&mut self, emptied: bool) -> Result<(), StorageError> {
        if let Some(stream) = self.stream.take() {
            let store = stream.store();
            drop(stream);
            store.wal().fence_write()?;
        }
        let inputs = crate::fixture::inputs::Inputs::open(&self.path)?;
        let open = if emptied {
            EmbeddedStore::open_emptied
        } else {
            EmbeddedStore::open
        };
        let store = Arc::new(open(
            &self.path,
            "selector",
            "identity",
            inputs.entropy,
            crate::KEY,
            inputs.now,
        )?);
        store.migration().prepare(&texts())?;
        let merged = BTreeMap::from([(NOTES.to_owned(), BTreeSet::from([MERGED.to_owned()]))]);
        let scope = Scope::Audience {
            audience: "room".to_owned(),
        };
        let mut stream = Stream::new(
            (store, scope),
            [0; 32],
            seed(self.device).key(),
            self.author(),
            seed(self.device).bytes(),
            &self.roster,
            (merged, std::rc::Rc::new(|_, _, _, _| Ok(true))),
        );
        drop(stream.restore(None)?);
        self.stream = Some(stream);
        Ok(())
    }

    /// The place the logs the device read give its key.
    fn author(&self) -> Author {
        let key = seed(self.device).key();
        self.roster
            .iter()
            .flat_map(|member| &member.devices)
            .find(|device| device.key == key)
            .map_or_else(|| author(self.device), |device| device.author)
    }

    /// Reads the logs that seat `roster`.
    fn reads(&mut self, roster: Vec<Member>) -> Result<(), StorageError> {
        self.roster = roster;
        let (me, roster) = (self.author(), self.roster.clone());
        drop(self.stream()?.seat(me, &roster, None)?);
        Ok(())
    }

    fn stream(&mut self) -> Result<&mut Stream, StorageError> {
        self.stream
            .as_mut()
            .ok_or_else(|| StorageError::Invariant("the device is closed".to_owned()))
    }

    fn hears(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        drop(self.stream()?.bytes(LINK, bytes)?);
        Ok(())
    }

    /// The bytes the device's stream sends on its one link.
    fn sends(&mut self) -> Result<Vec<Vec<u8>>, StorageError> {
        let stream = self.stream()?;
        let outs: Vec<Out> = stream.effects().collect();
        let refused: Vec<&'static str> = outs.iter().filter_map(Out::refusal).collect();
        let sent = outs
            .iter()
            .filter_map(|out| match out {
                Out::Send { message, .. } => Some(stream.encode(message)),
                _ => None,
            })
            .collect();
        self.refused.extend(refused);
        Ok(sent)
    }

    /// Links the device to `far` and carries what each sends the other until neither sends.
    fn meets(&mut self, far: &mut Self) -> Result<(), StorageError> {
        drop(self.stream()?.linked(LINK, &seed(far.device).key())?);
        drop(far.stream()?.linked(LINK, &seed(self.device).key())?);
        loop {
            let (sent, answered) = (self.sends()?, far.sends()?);
            if sent.is_empty() && answered.is_empty() {
                return Ok(());
            }
            for bytes in sent {
                far.hears(&bytes)?;
            }
            for bytes in answered {
                self.hears(&bytes)?;
            }
        }
    }

    /// Ends the device's link to `far`, whose bytes in flight never arrive.
    fn parts(&mut self, far: &mut Self) -> Result<(), StorageError> {
        self.stream()?.unlinked(LINK);
        far.stream()?.unlinked(LINK);
        drop(self.sends()?);
        drop(far.sends()?);
        Ok(())
    }

    /// The units whose write stands on this device or not against `withdrawn`, the units taken back.
    fn strays(&mut self, rows: usize, withdrawn: &BTreeSet<u32>) -> Result<u64, StorageError> {
        let stream = self.stream()?;
        let mut strays = 0;
        for (op, write) in (0_u32..).zip(&writes(rows)) {
            let stands = stream
                .render(&write.table, &write.row, &write.field)?
                .is_some_and(|rendered| rendered.standing.is_some());
            strays += u64::from(stands == withdrawn.contains(&op));
        }
        Ok(strays)
    }
}

/// `rows` rows' writes, a plain field's and then a collaborative field's of each.
fn writes(rows: usize) -> Vec<Named> {
    let field = sequence::fold::Row {
        writer: sequence::Writer([7; 17]),
        counter: 1,
        stamp: 1,
        frontier: sequence::fold::Frontier::default(),
        ops: Vec::new(),
    };
    (0..rows)
        .flat_map(|at| {
            [
                (PLAIN, false, Value::String("reset".to_owned())),
                (MERGED, true, Value::Bytes(field.encode())),
            ]
            .map(|(field, own, value)| Named {
                table: NOTES.to_owned(),
                row: note(at),
                field: field.to_owned(),
                own,
                effect: storage::room::Effect::Reset,
                motion: storage::room::Motion::Stay,
                value: Some(value),
            })
        })
        .collect()
}

/// The bytes of the author's `rejected` of its frame `digest`, naming `listed` and signed over
/// `signed`.
fn rejected(turn: u32, digest: &[u8; 32], listed: &[u32], signed: &[u32]) -> Vec<u8> {
    let units = |out: &mut value::Writer, units: &[u32]| {
        out.list(units, &mut |out, unit| out.u32(*unit));
    };
    let mut statement = value::Writer::new();
    statement.byte(STATED);
    statement.raw(digest);
    units(&mut statement, signed);
    let mut body = value::Writer::new();
    body.u64(REJECTED);
    body.u32(author(1).account);
    body.u32(author(1).device);
    body.u32(turn);
    units(&mut body, listed);
    body.raw(&seed(1).said(&statement.finish()));
    let body = body.finish();
    let mut out = value::Writer::new();
    out.count(body.len());
    out.raw(&body);
    out.finish()
}

fn principal() -> Principal {
    Principal {
        writer: sequence::Writer::keyed(&seed(WRITER).key(), &[1; 32]).0,
        commit: [1; 32],
        counter: 1,
    }
}

/// The writer's device and the frame of `rows` rows it wrote.
fn written(dir: &Path, case: &str, rows: usize) -> Result<(Peer, Frame), StorageError> {
    let mut writer = Peer::open(dir, case, WRITER)?;
    let framed = framed(&mut writer, rows)?;
    Ok((writer, framed))
}

fn framed(writer: &mut Peer, rows: usize) -> Result<Frame, StorageError> {
    writer
        .stream()?
        .frame((&writes(rows), true), principal(), &mut |digest| {
            seed(WRITER).roomed(digest)
        })?
        .ok_or_else(|| StorageError::Invariant("the room took no frame".to_owned()))
}

fn stands(peer: &mut Peer, rows: usize) -> Result<(), StorageError> {
    if peer.strays(rows, &BTreeSet::new())? == 0 && peer.refused.is_empty() {
        Ok(())
    } else {
        Err(StorageError::Invariant(
            "the frame does not stand before its verdict".to_owned(),
        ))
    }
}

fn whole(rows: usize) -> BTreeSet<u32> {
    (0_u32..).zip(&writes(rows)).map(|(op, _)| op).collect()
}

/// A member acknowledges one verdict of a frame, and its author signs a second while it is away.
fn acknowledged(dir: &Path, rows: usize) -> Result<u64, StorageError> {
    let case = format!("acknowledged-{rows}");
    let (mut writer, frame) = written(dir, &case, rows)?;
    let (turn, digest) = (frame.header.turn, frame.header.digest);
    let mut near = Peer::open(dir, &case, 2)?;
    let mut far = Peer::open(dir, &case, 3)?;
    near.meets(&mut writer)?;
    near.hears(&rejected(turn, &digest, &[1], &[1]))?;
    near.parts(&mut writer)?;
    far.meets(&mut near)?;
    far.parts(&mut near)?;
    if far.strays(rows, &BTreeSet::from([1]))? != 0 {
        return Err(StorageError::Invariant(
            "the first verdict did not reach the member".to_owned(),
        ));
    }
    near.meets(&mut writer)?;
    near.hears(&rejected(turn, &digest, &[0], &[0]))?;
    near.parts(&mut writer)?;
    far.meets(&mut near)?;
    far.strays(rows, &BTreeSet::from([0, 1]))
}

/// A frame waiting on the room's log hears a verdict of every unit, then the log and the frame
/// again.
fn ahead(dir: &Path, rows: usize) -> Result<u64, StorageError> {
    let case = format!("ahead-{rows}");
    let mut writer = Peer::open(dir, &case, WRITER)?;
    let mut member = Peer::open(dir, &case, 2)?;
    member.meets(&mut writer)?;
    let grow = |peer: &mut Peer| -> Result<(), StorageError> {
        drop(peer.stream()?.order(None, |room, landings| {
            room.extend(Era::default(), [9; 32], landings);
        })?);
        Ok(())
    };
    grow(&mut writer)?;
    let frame = framed(&mut writer, rows)?;
    let spelled = writer.stream()?.spell(&frame)?;
    let bytes = writer.stream()?.encode(&Message::Frame {
        header: frame.header.clone(),
        signature: frame.signature,
        writes: Some(spelled),
    });
    member.hears(&bytes)?;
    let all = whole(rows);
    if member.strays(rows, &all)? != 0 {
        return Err(StorageError::Invariant(
            "the frame does not wait on its log".to_owned(),
        ));
    }
    let listed: Vec<u32> = all.iter().copied().collect();
    member.hears(&rejected(
        frame.header.turn,
        &frame.header.digest,
        &listed,
        &listed,
    ))?;
    grow(&mut member)?;
    let arrived = member.strays(rows, &all)?;
    member.hears(&bytes)?;
    Ok(arrived + member.strays(rows, &all)? + u64::from(!member.refused.is_empty()))
}

/// What the writer's device met between its record's answer and the turn that signs its verdict.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ended {
    Unanswered,
    Applied,
    Closed,
    Reseated,
    Unmade,
    Refused,
    Emptied,
    Cleared,
}

/// The writer's record is queued with its frame, a member takes the frame, and the record's answer
/// commits at the writer, whose app then dies: the units that stand at the member wrongly once the
/// writer is open and linked again.
fn died(dir: &Path, rows: usize, ended: Ended) -> Result<u64, StorageError> {
    let name = match ended {
        Ended::Unanswered => "unanswered",
        Ended::Applied => "applied",
        Ended::Closed => "closed",
        Ended::Reseated => "reseated",
        Ended::Unmade => "unmade",
        Ended::Refused => "refused",
        Ended::Emptied => "emptied",
        Ended::Cleared => "cleared",
    };
    let case = format!("{name}-{rows}");
    let (mut writer, frame) = written(dir, &case, rows)?;
    let room = writer.stream()?.name().to_owned();
    let store = writer.stream()?.store();
    let seq = put(&store, PUSH, 0)?;
    let mut header = value::Writer::new();
    frame.header.encode(&mut header);
    store.unframed(&room, PUSH.as_bytes(), &header.finish())?;
    let mut member = Peer::open(dir, &case, 2)?;
    member.meets(&mut writer)?;
    member.parts(&mut writer)?;
    stands(&mut member, rows)?;
    let refusal = storage::RemoteSettlementOutcome::Rejected {
        rejection: storage::Rejection::Rejected,
        schedules: Vec::new(),
        targets: Vec::new(),
        projections: Vec::new(),
    };
    let unmade = if ended == Ended::Unmade { rows / 2 } else { 0 };
    if ended == Ended::Closed {
        drop(writer.stream.take());
    }
    match ended {
        Ended::Unanswered => {}
        Ended::Applied | Ended::Closed | Ended::Reseated | Ended::Unmade => settle(
            &store,
            PUSH,
            seq,
            storage::RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                dropped: (0..unmade)
                    .map(|at| storage::RemoteRowTarget {
                        table: NOTES,
                        local_document_id: note(at).into(),
                        retain: false,
                    })
                    .collect(),
                schedules: Vec::new(),
                projections: Vec::new(),
                revisions: std::sync::Arc::from(Vec::new()),
                committed_at: None,
            },
        )?,
        Ended::Cleared => {
            store.identity().clear(&[])?;
            settle(&store, PUSH, seq, refusal)?;
        }
        Ended::Refused | Ended::Emptied => settle(&store, PUSH, seq, refusal)?,
    }
    drop(store);
    if ended == Ended::Reseated {
        drop(writer.stream()?.restore(None)?);
    } else {
        writer.reopened(ended == Ended::Emptied)?;
    }
    member.meets(&mut writer)?;
    let taken = match ended {
        Ended::Unanswered | Ended::Applied | Ended::Closed | Ended::Reseated | Ended::Unmade => {
            whole(unmade)
        }
        Ended::Refused | Ended::Emptied | Ended::Cleared => whole(rows),
    };
    member.strays(rows, &taken)
}

/// Reads, on `peer`, the log that removed the writer's device from its account, its sibling seated.
fn drops(peer: &mut Peer) -> Result<(), StorageError> {
    peer.reads(members(true))
}

/// The author's account removes its device while a member holds its undecided frame.
fn dropped(dir: &Path, rows: usize) -> Result<u64, StorageError> {
    let case = format!("dropped-{rows}");
    let (mut writer, _) = written(dir, &case, rows)?;
    let mut member = Peer::open(dir, &case, 2)?;
    member.meets(&mut writer)?;
    member.parts(&mut writer)?;
    stands(&mut member, rows)?;
    drops(&mut member)?;
    let strays = member.strays(rows, &whole(rows))?;
    member.reopen()?;
    Ok(strays + member.strays(rows, &whole(rows))?)
}

/// The deployment applied the removed device's frame, and a member's own read brings its rows after
/// the removal or before it: the rows whose title the member shows other than as the deployment
/// answered, at once and once it reopens, and the refusals it keeps.
fn returned(dir: &Path, rows: usize) -> Result<u64, StorageError> {
    let mut faults = 0;
    for (name, early) in [("after", false), ("before", true)] {
        let case = format!("returned-{name}-{rows}");
        let (mut writer, _) = written(dir, &case, rows)?;
        let mut member = Peer::open(dir, &case, 2)?;
        member.meets(&mut writer)?;
        member.parts(&mut writer)?;
        stands(&mut member, rows)?;
        if early {
            reads(&mut member, rows)?;
            drops(&mut member)?;
        } else {
            drops(&mut member)?;
            reads(&mut member, rows)?;
        }
        faults += unread(&mut member, rows)?;
        member.reopen()?;
        faults += unread(&mut member, rows)?;
    }
    Ok(faults)
}

/// The room's accounts, the writer's as its verified log `log` seats and vacates its devices.
fn logged(log: &seal::Log) -> Vec<Member> {
    let at = |from: u64| Author {
        account: u32::from(WRITER),
        device: u32::try_from(from + 1).unwrap_or(u32::MAX),
    };
    let mut roster = members(false);
    for member in roster.iter_mut().filter(|one| one.root == [WRITER; 32]) {
        member.devices = log
            .devices()
            .filter_map(|key| {
                Some(Device {
                    key: *key,
                    author: at(log.seated(key)?),
                })
            })
            .collect();
        member.removed = log.vacated().map(at).collect();
    }
    roster
}

/// The writer's account removes its device, whose frame of every row a member holds undecided, and
/// links the same key again, which writes half the rows: the units that stand wrongly at a member
/// that read each log, one that read the last alone and one the first linked, over a reopen too.
fn relinked(dir: &Path, rows: usize) -> Result<u64, StorageError> {
    let case = format!("relinked-{rows}");
    let failed = |error: seal::SealError| StorageError::Invariant(format!("the log: {error:?}"));
    let device = seal::Device::new(seed(WRITER).bytes()).map_err(failed)?;
    let [linked, removed, again] = super::seal::relinked(device).map_err(failed)?;
    let mut writer = Peer::seated(dir, &case, WRITER, logged(&linked))?;
    let before = writer.author();
    framed(&mut writer, rows)?;
    let mut near = Peer::seated(dir, &case, 2, logged(&linked))?;
    let mut far = Peer::seated(dir, &case, 3, logged(&linked))?;
    for member in [&mut near, &mut far] {
        member.meets(&mut writer)?;
        member.parts(&mut writer)?;
        stands(member, rows)?;
    }
    near.reads(logged(&removed))?;
    let mut strays = near.strays(rows, &whole(rows))?;
    for peer in [&mut writer, &mut near, &mut far] {
        peer.reads(logged(&again))?;
    }
    strays += u64::from(writer.author() == before);
    let half = rows / 2;
    let kept = writes(half);
    let second = Principal {
        counter: 2,
        ..principal()
    };
    writer
        .stream()?
        .frame((&kept, true), second, &mut |digest| {
            seed(WRITER).roomed(digest)
        })?
        .ok_or_else(|| StorageError::Invariant("the room took no second frame".to_owned()))?;
    near.meets(&mut writer)?;
    near.parts(&mut writer)?;
    far.meets(&mut near)?;
    far.parts(&mut near)?;
    let taken: BTreeSet<u32> = whole(rows).difference(&whole(half)).copied().collect();
    for member in [&mut near, &mut far] {
        strays += member.strays(rows, &taken)?;
        member.reopen()?;
        strays += member.strays(rows, &taken)?;
        strays += u64::from(!member.refused.is_empty());
    }
    Ok(strays)
}

/// Lands, at `peer`, the page of its own read that answers the frame's rows.
fn reads(peer: &mut Peer, rows: usize) -> Result<(), StorageError> {
    lands(peer, rows, (PLAIN, &Value::String(ANSWERED.to_owned())), 1)
}

/// Lands, at `peer`, its own read's answer `clock` of the frame's rows, each holding one field.
fn lands(
    peer: &mut Peer,
    rows: usize,
    (field, value): (&str, &Value),
    clock: i64,
) -> Result<(), StorageError> {
    let projections = (0..rows)
        .map(|at| {
            let mut row = value::Object::new();
            row.insert("_creationTime", Value::Float64(1.0));
            row.insert(field, value.clone());
            storage::AuthoritativeRow {
                pairs: storage::Packed::default(),
                table: NOTES.to_owned(),
                local_document_id: Some(note(at)),
                server_document_id: bench_trace::fixture::numbered_id(10_001, at),
                plain_hash: format!("h{at}-{clock}"),
                row: Some(value::Shared::from(&Value::Object(row))),
                logical_clock: Some(clock),
                received_time: 1,
            }
        })
        .collect();
    super::late::page(&peer.stream()?.store(), projections)
}

/// The schema of a table whose merged field is a collaborative text.
fn texts() -> storage::StoreSchema {
    let mut schema = notes();
    for table in schema.tables.iter_mut().filter(|table| table.name == NOTES) {
        let mut def = (**table).clone();
        def.merge_fields = vec![storage::MergeFieldDef {
            field: MERGED.to_owned(),
            kind: storage::MergeFieldKind::Text,
            optional: true,
            validator: None,
            shape: None,
            member: None,
        }];
        *table = Arc::new(def);
    }
    schema
}

/// `store`'s own unanswered call inserting its rows, each with the collaborative text `text`.
fn texted(store: &EmbeddedStore, rows: usize, text: &Value) -> Result<i64, StorageError> {
    store.run().start(storage::RunStart {
        device: false,
        args: Some(Value::Object(value::Object::new())),
        call: None,
        push: Some(storage::RunPush {
            mutation_id: PUSH.to_owned(),
            function: "notes:put".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    let room = storage::RunRoom {
        read: usize::MAX,
        written: usize::MAX,
        audience: None,
    };
    let mut fields = value::Object::new();
    fields.insert(MERGED, text.clone());
    let fields = Value::Object(fields).encode();
    for at in 0..rows {
        let insert = storage::RunWrite::Insert {
            table: NOTES.to_owned(),
            id: note(at),
            root: true,
        };
        store.run().write(&insert, room, &fields)?;
    }
    let finished = store.run().finish(storage::RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: storage::RunEffects::default(),
        changes: false,
    })?;
    Ok(finished.commit_seq)
}

/// A member's frame unsets a collaborative text as the plain value an envelope is, which only the
/// row it lands on tells apart (docs/spec/sync/peers.yaml, Checked): the links it closed, the texts
/// it took, its writes that stand nowhere, and the envelopes landing under it that still show. No
/// kernel runs here: `again` stands in for its `Rooms::landed`, which draws a landed row's frames.
fn unset(dir: &Path, rows: usize) -> Result<u64, StorageError> {
    let case = format!("unset-{rows}");
    let (mut writer, mut member) = (Peer::open(dir, &case, WRITER)?, Peer::open(dir, &case, 2)?);
    let store = member.stream()?.store();
    let kept = Value::String("kept".to_owned());
    let inserted = texted(&store, rows, &kept)?;
    let taken: Vec<Named> = (0..rows)
        .map(|at| Named {
            table: NOTES.to_owned(),
            row: note(at),
            field: MERGED.to_owned(),
            own: false,
            effect: storage::room::Effect::Reset,
            motion: storage::room::Motion::Stay,
            value: None,
        })
        .collect();
    drop(
        writer
            .stream()?
            .frame((&taken, false), principal(), &mut |digest| {
                seed(WRITER).roomed(digest)
            })?,
    );
    member.meets(&mut writer)?;
    let mut wrong = member.refused.len() as u64;
    for at in 0..rows {
        let stands = member
            .stream()?
            .render(NOTES, &note(at), MERGED)?
            .is_some_and(|rendered| rendered.standing.is_some());
        let shown = store.doc().image(NOTES, &note(at))?;
        let text = shown.as_ref().and_then(|row| row.get(MERGED));
        wrong += u64::from(!stands) + u64::from(text != Some(&kept));
    }
    lands(&mut member, rows, (MERGED, &Value::Bytes(vec![7; 64])), 1)?;
    let ids = (0..rows)
        .map(|at| storage::RemoteIdMap {
            table: NOTES.to_owned(),
            server_document_id: bench_trace::fixture::numbered_id(10_001, at),
            local_document_id: note(at),
        })
        .collect();
    let applied = storage::RemoteSettlementOutcome::Applied {
        ids,
        dropped: Vec::new(),
        schedules: Vec::new(),
        projections: Vec::new(),
        revisions: Arc::from(Vec::new()),
        committed_at: None,
    };
    settle(&store, PUSH, inserted, applied)?;
    let met = (0..rows).map(|at| (NOTES.to_owned(), note(at))).collect();
    drop(member.stream()?.again(&met)?);
    for at in 0..rows {
        let shown = store.doc().image(NOTES, &note(at))?;
        wrong += u64::from(shown.as_ref().is_none_or(|row| row.get(MERGED).is_some()));
    }
    Ok(wrong)
}

/// The rows whose title `peer` shows other than as its own read answered it, and its refusals.
fn unread(peer: &mut Peer, rows: usize) -> Result<u64, StorageError> {
    let stream = peer.stream()?;
    let store = stream.store();
    let mut unread = u64::try_from(stream.rejections()).unwrap_or(u64::MAX);
    for at in 0..rows {
        let shown = store.doc().image(NOTES, &note(at))?;
        let title = shown.as_ref().and_then(|row| row.get(PLAIN));
        unread += u64::from(title.and_then(Value::as_str) != Some(ANSWERED));
    }
    Ok(unread)
}

/// One member hears the author's verdict and then its device's removal, another the removal first,
/// and the two link: the links the verdict parts.
fn crossed(dir: &Path, rows: usize) -> Result<u64, StorageError> {
    let case = format!("crossed-{rows}");
    let (mut writer, frame) = written(dir, &case, rows)?;
    let mut near = Peer::open(dir, &case, 2)?;
    let mut far = Peer::open(dir, &case, 3)?;
    for member in [&mut near, &mut far] {
        member.meets(&mut writer)?;
        member.parts(&mut writer)?;
        stands(member, rows)?;
    }
    drops(&mut far)?;
    let listed: Vec<u32> = whole(rows).into_iter().collect();
    near.meets(&mut writer)?;
    near.hears(&rejected(
        frame.header.turn,
        &frame.header.digest,
        &listed,
        &listed,
    ))?;
    near.parts(&mut writer)?;
    far.meets(&mut near)?;
    Ok(u64::from(!far.refused.is_empty()) + u64::from(!near.refused.is_empty()))
}

/// Another device of the author's account carried the frame's record and heard it refused: the
/// units that stand there, at once and once it reopens, and those it takes back at a member.
fn carried(dir: &Path, rows: usize) -> Result<u64, StorageError> {
    let case = format!("carried-{rows}");
    let (mut writer, _) = written(dir, &case, rows)?;
    let mut member = Peer::open(dir, &case, 2)?;
    let mut sibling = Peer::open(dir, &case, SIBLING)?;
    for peer in [&mut member, &mut sibling] {
        peer.meets(&mut writer)?;
        peer.parts(&mut writer)?;
        stands(peer, rows)?;
    }
    let stream = sibling.stream()?;
    let store = stream.store();
    let mut reading = stream.reading();
    drop(store.rooms().event(|event| {
        reading.lend_in(event, |stream, order| {
            stream.refused(order, principal(), &mut |said| seed(SIBLING).said(said));
        })
    })?);
    let landing = reading.finish();
    stream.publish(landing);
    drop(store);
    let mut strays = sibling.strays(rows, &whole(rows))?;
    sibling.reopen()?;
    strays += sibling.strays(rows, &whole(rows))?;
    member.meets(&mut sibling)?;
    Ok(strays + member.strays(rows, &BTreeSet::new())?)
}

/// The units that stand against what the author's verdict lists.
struct Strays {
    heard: u64,
    reopened: u64,
    late: u64,
    altered: u64,
    added: u64,
    ordered: u64,
    kept: u64,
    relayed: u64,
}

/// Two members hold the writer's frame and hear two verdicts its author signed of it, `listed` and
/// `other`: both of them, each in its own order, then over a reopen; and two more hear one each and
/// link. Each shows the frame but for the units either verdict lists.
fn paired(
    dir: &Path,
    (case, rows): (&str, usize),
    writer: &mut Peer,
    (turn, digest): (u32, &[u8; 32]),
    (listed, other): (&[u32], &[u32]),
) -> Result<(u64, u64, u64), StorageError> {
    let withdrawn: BTreeSet<u32> = listed.iter().chain(other).copied().collect();
    let (one, two) = (
        rejected(turn, digest, listed, listed),
        rejected(turn, digest, other, other),
    );
    let mut told = |name: &str, device: u8, verdicts: &[&[u8]]| -> Result<Peer, StorageError> {
        let mut peer = Peer::open(dir, &format!("{case}-{name}"), device)?;
        peer.meets(writer)?;
        for verdict in verdicts {
            peer.hears(verdict)?;
        }
        drop(peer.sends()?);
        Ok(peer)
    };
    let mut both = [
        told("ordered", 2, &[&one, &two])?,
        told("ordered", 3, &[&two, &one])?,
    ];
    let mut single = [told("relayed", 2, &[&one])?, told("relayed", 3, &[&two])?];
    let (mut ordered, mut kept, mut relayed) = (0, 0, 0);
    for peer in &mut both {
        ordered += peer.strays(rows, &withdrawn)?;
        peer.reopen()?;
        kept += peer.strays(rows, &withdrawn)?;
    }
    let [near, far] = &mut single;
    near.reopen()?;
    far.reopen()?;
    near.meets(far)?;
    for peer in &mut single {
        relayed += peer.strays(rows, &withdrawn)?;
    }
    Ok((ordered, kept, relayed))
}

/// The first device writes one frame, the second takes it and then the verdict listing the units of
/// each row at `places`, reopens, and hands both to the third; and a verdict naming one unit fewer
/// or one more than its author signed is told a device holding the same frame.
fn frame(dir: &Path, case: &str, rows: usize, places: &[u32]) -> Result<Strays, StorageError> {
    let case = format!("{case}-{rows}");
    let (mut writer, framed) = written(dir, &case, rows)?;
    let mut member = Peer::open(dir, &case, 2)?;
    member.meets(&mut writer)?;
    stands(&mut member, rows)?;
    let none = BTreeSet::new();
    let (turn, digest) = (framed.header.turn, framed.header.digest);
    let listed: Vec<u32> = (0..rows)
        .filter_map(|at| u32::try_from(2 * at).ok())
        .flat_map(|first| places.iter().map(move |place| first + place))
        .collect();
    let withdrawn: BTreeSet<u32> = listed.iter().copied().collect();
    let shorter = listed.split_last().map_or(&[][..], |(_, rest)| rest);

    let mut longer = withdrawn.clone();
    longer.extend((0..=u32::MAX).find(|unit| !withdrawn.contains(unit)));
    let longer: Vec<u32> = longer.into_iter().collect();
    let mut deceive = |name: &str, named: &[u32]| -> Result<u64, StorageError> {
        let mut deceived = Peer::open(dir, &format!("{case}-{name}"), 2)?;
        deceived.meets(&mut writer)?;
        deceived.hears(&rejected(turn, &digest, named, &listed))?;
        drop(deceived.sends()?);
        Ok(deceived.strays(rows, &none)? + u64::from(deceived.refused.is_empty()))
    };
    let altered = deceive("altered", shorter)?;
    let added = deceive("added", &longer)?;
    let (ordered, kept, relayed) = paired(
        dir,
        (&case, rows),
        &mut writer,
        (turn, &digest),
        (&listed, &[0]),
    )?;

    member.hears(&rejected(turn, &digest, &listed, &listed))?;
    drop(member.sends()?);
    let heard = member.strays(rows, &withdrawn)?;
    member.reopen()?;
    let reopened = member.strays(rows, &withdrawn)?;
    let mut late = Peer::open(dir, &case, 3)?;
    late.meets(&mut member)?;
    Ok(Strays {
        heard,
        reopened,
        late: late.strays(rows, &withdrawn)?,
        altered,
        added,
        ordered,
        kept,
        relayed,
    })
}

/// A case's units that stand wrongly over its rows.
type Case = fn(&Path, usize) -> Result<u64, StorageError>;

/// What each case holds and the units, links or messages it counts against it.
const CASES: [(&str, Case); 16] = [
    (
        "withdrawn acknowledged: a member that acknowledged one verdict of a frame receives the other at its next link",
        acknowledged,
    ),
    (
        "withdrawn ahead: a frame withdrawn whole while it waits on its log stays withdrawn once the log and the frame arrive",
        ahead,
    ),
    (
        "withdrawn died: a refused frame falls at a member once its author, killed between the refusal and the signing, opens again",
        |dir, rows| died(dir, rows, Ended::Refused),
    ),
    (
        "withdrawn died: a frame whose record no answer reached stands once its author opens again",
        |dir, rows| died(dir, rows, Ended::Unanswered),
    ),
    (
        "withdrawn died: a frame whose record applied stands once its author opens again",
        |dir, rows| died(dir, rows, Ended::Applied),
    ),
    (
        "withdrawn died: a frame whose record applied while its room was closed stands once the room opens",
        |dir, rows| died(dir, rows, Ended::Closed),
    ),
    (
        "withdrawn reseated: a frame whose record applied stands once its author's open room is seated again before it hears so",
        |dir, rows| died(dir, rows, Ended::Reseated),
    ),
    (
        "withdrawn unmade: the rows an applied record's run did not make fall at a member, and no other, once their author, killed between the answer and the signing, opens again",
        |dir, rows| died(dir, rows, Ended::Unmade),
    ),
    (
        "withdrawn dropped: an undecided frame falls at a member once its author's account removes the author's device",
        dropped,
    ),
    (
        "withdrawn returned: the rows of an applied frame show as the member's own read answers them once its author's device is removed",
        returned,
    ),
    (
        "withdrawn relinked: a device's frames before its removal fall at every member and those its key writes once linked again stand",
        relinked,
    ),
    (
        "withdrawn crossed: a member that read the removal of a frame's author keeps its link to one that sends it the author's verdict",
        crossed,
    ),
    (
        "withdrawn emptied: a refused frame falls at a member though its author's store emptied before it signed",
        |dir, rows| died(dir, rows, Ended::Emptied),
    ),
    (
        "withdrawn cleared: a refused frame falls at a member though its author's partition cleared with the room closed",
        |dir, rows| died(dir, rows, Ended::Cleared),
    ),
    (
        "withdrawn carried: a device that carried a refused record takes its frame back on itself, also reopened, and at no member",
        carried,
    ),
    (
        "withdrawn unset: a member's unset of a collaborative text closes no link and leaves the text, and takes an envelope that lands under it",
        unset,
    ),
];

pub fn run(dir: &Path) -> Result<(), StorageError> {
    let mut pass = true;
    for (case, places) in [("fields", &[1][..]), ("whole", &[0, 1][..])] {
        let small = frame(dir, case, ROWS, places)?;
        let large = frame(dir, case, 10 * ROWS, places)?;
        for (what, small, large) in [
            ("a member hears its verdict", small.heard, large.heard),
            ("that member reopens", small.reopened, large.reopened),
            ("a member away hears both from it", small.late, large.late),
            (
                "a relayer leaves a unit out of its verdict",
                small.altered,
                large.altered,
            ),
            (
                "a relayer adds a unit to its verdict",
                small.added,
                large.added,
            ),
            (
                "two members hear two verdicts of it in either order",
                small.ordered,
                large.ordered,
            ),
            (
                "the members that heard two verdicts reopen",
                small.kept,
                large.kept,
            ),
            (
                "two members that heard one verdict each link",
                small.relayed,
                large.relayed,
            ),
        ] {
            pass &= super::none(
                "P5",
                &format!(
                    "withdrawn {case}: a frame stands but for the units its author's verdict lists, once {what}"
                ),
                "units",
                u64::try_from(ROWS).unwrap_or(u64::MAX),
                small,
                large,
            );
        }
    }
    for (what, case) in CASES {
        let (small, large) = (case(dir, ROWS)?, case(dir, 10 * ROWS)?);
        let rows = u64::try_from(ROWS).unwrap_or(u64::MAX);
        pass &= super::none("P5", what, "units", rows, small, large);
    }
    bench_trace::verdict(Ok(pass), "a verdict takes back other than what it lists")
}
