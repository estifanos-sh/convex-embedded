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

use remote::link::room::{Author, Device, Member, Named, Out, Principal, Scope, Stream};
use storage::{EmbeddedStore, StorageError, Value};

use super::store::{NOTES, note, notes};

const ROWS: usize = 4;
const PLAIN: &str = "title";
const MERGED: &str = "tags";
const LINK: u32 = 1;

/// The wire tag of a `rejected` and the tag its statement opens with.
const REJECTED: u64 = 11;
const STATED: u8 = 3;

fn author(device: u8) -> Author {
    Author {
        account: u32::from(device),
        device: 1,
    }
}

fn seed(device: u8) -> seal::Seed {
    seal::Seed::fresh(&mut seal::Entropy::new([device; 32]))
}

/// One member's device in the room, and what its links refused.
struct Peer {
    device: u8,
    path: String,
    stream: Option<Stream>,
    refused: BTreeSet<&'static str>,
}

impl Peer {
    fn open(dir: &Path, case: &str, device: u8) -> Result<Self, StorageError> {
        let mut peer = Self {
            device,
            path: crate::fixture::fresh(dir, &format!("withdrawn-{case}-{device}")),
            stream: None,
            refused: BTreeSet::new(),
        };
        peer.reopen()?;
        Ok(peer)
    }

    /// Closes the device's store and stream, if it holds them, and opens both over what it kept.
    fn reopen(&mut self) -> Result<(), StorageError> {
        if let Some(stream) = self.stream.take() {
            let store = stream.store();
            drop(stream);
            store.wal().fence_write()?;
        }
        let inputs = crate::fixture::inputs::Inputs::open(&self.path)?;
        let store = Arc::new(EmbeddedStore::open(
            &self.path,
            "selector",
            "identity",
            inputs.entropy,
            crate::KEY,
            inputs.now,
        )?);
        store.migration().prepare(&notes())?;
        let members: Vec<Member> = (1..=3)
            .map(|device| Member {
                root: [device; 32],
                admitted: [device; 32],
                devices: vec![Device {
                    key: seed(device).key(),
                    author: author(device),
                }],
            })
            .collect();
        let merged = BTreeMap::from([(NOTES.to_owned(), BTreeSet::from([MERGED.to_owned()]))]);
        let scope = Scope::Audience {
            audience: "room".to_owned(),
        };
        let mut stream = Stream::new(
            (store, scope),
            [0; 32],
            seed(self.device).key(),
            author(self.device),
            seed(self.device).bytes(),
            &members,
            (merged, std::rc::Rc::new(|_, _, _, _| Ok(true))),
        );
        drop(stream.restore(None)?);
        self.stream = Some(stream);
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

/// The units that stand against what the author's verdict lists.
struct Strays {
    heard: u64,
    reopened: u64,
    late: u64,
    altered: u64,
}

/// The first device writes one frame, the second takes it and then the verdict listing the units of
/// each row at `places`, reopens, and hands both to the third; and a verdict naming one unit fewer
/// than its author signed is told a device holding the same frame.
fn frame(dir: &Path, case: &str, rows: usize, places: &[u32]) -> Result<Strays, StorageError> {
    let case = format!("{case}-{rows}");
    let mut writer = Peer::open(dir, &case, 1)?;
    let mut member = Peer::open(dir, &case, 2)?;
    let framed = writer
        .stream()?
        .frame(
            (&writes(rows), true),
            Principal {
                writer: sequence::Writer::keyed(&seed(1).key(), &[1; 32]).0,
                commit: [1; 32],
                counter: 1,
            },
            &mut |digest| seed(1).roomed(digest),
        )?
        .ok_or_else(|| StorageError::Invariant("the room took no frame".to_owned()))?;
    member.meets(&mut writer)?;
    let none = BTreeSet::new();
    if member.strays(rows, &none)? != 0 || !member.refused.is_empty() {
        return Err(StorageError::Invariant(
            "the frame does not stand before its verdict".to_owned(),
        ));
    }
    let (turn, digest) = (framed.header.turn, framed.header.digest);
    let listed: Vec<u32> = (0..rows)
        .filter_map(|at| u32::try_from(2 * at).ok())
        .flat_map(|first| places.iter().map(move |place| first + place))
        .collect();
    let withdrawn: BTreeSet<u32> = listed.iter().copied().collect();
    let shorter = listed.split_last().map_or(&[][..], |(_, rest)| rest);

    let mut deceived = Peer::open(dir, &format!("{case}-altered"), 2)?;
    deceived.meets(&mut writer)?;
    deceived.hears(&rejected(turn, &digest, shorter, &listed))?;
    drop(deceived.sends()?);
    let altered = deceived.strays(rows, &none)? + u64::from(deceived.refused.is_empty());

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
    })
}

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
    bench_trace::verdict(Ok(pass), "a verdict takes back other than what it lists")
}
