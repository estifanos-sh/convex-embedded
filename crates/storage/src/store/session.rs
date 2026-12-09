//! A session's frames in the store (docs/spec/sync/peers.yaml): the queuing commit's frame and
//! the cells of what it set, the stamp given at send, placement of other members' frames, and the
//! release, retraction and close that take their cells back off.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::SAFE;
use value::{Object, Value, Writer};

use super::{CommitOptions, CommitResult, CommitSource, RowKey, StorageError, Txn};
use crate::keyspace::session::{
    Base, Cell, Chain, Clock, Did, Head, Member, Prior, ROW, Rank, Signature, Turn,
};
use crate::outbox::{Frame as OutboxFrame, Signer};
use crate::push::{Frame, HeldRow, HeldWrite, Image, Need};
use crate::types::{IdMap, IdMappingContent};

/// What one placement did, counted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placed {
    /// The commit the placement made, when it changed a row.
    pub commit: Option<CommitResult>,
    /// Frames placed, and frames skipped as the member's own or as already placed.
    pub frames: usize,
    pub skipped: usize,
    /// Fields whose write took the field, and fields an earlier write by the order kept.
    pub won: usize,
    pub lost: usize,
    /// Writes to a row the member does not hold yet, kept as cells its insert takes.
    pub waiting: usize,
    /// Frames at an `(author, turn)` the member holds another frame at, by their chains
    /// (docs/spec/sync/peers.yaml, Chain).
    pub forked: Vec<(u32, Turn)>,
    /// Field-log rows filed, those of them a wait woke among them, and rows left waiting on a row
    /// the member does not hold yet.
    pub fields: usize,
    pub waits: usize,
    /// The rows, `(table, id)`, whose field the filed rows moved, and the revisions the rows the
    /// log flipped kept (docs/spec/fields/log.yaml, Flipped).
    pub rendered: Vec<(String, String)>,
    pub flipped: Vec<crate::types::RetainedRevision>,
    /// The held records placed, each pending on its author's push (docs/spec/sync/peers.yaml,
    /// Released).
    pub held: Vec<PlacedHeld>,
}

/// A held record another member's frame placed: its field's reference, its author, its dot in
/// the field (its writer's slot and its counter), the writer and record its author pushes it in,
/// as the frame named them, and the frame's counter under that writer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedHeld {
    pub field: String,
    pub author: u32,
    pub dot: crate::held::Dot,
    pub writer: sequence::Writer,
    pub record: u64,
    pub frame: u64,
}

/// docs/spec/sync/peers.yaml, Ranked: a room record its room decided at its held field's cell:
/// its field's reference and its dot, and whether a landing's marks decided it, or a switched row
/// held it out, so it leaves once the field's chunks read at or past that landing land, or a
/// verdict, a `Remove`, a conviction or a cut took it back, so it left at once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftHeld {
    pub field: String,
    pub dot: crate::held::Dot,
    pub landed: bool,
}

/// docs/spec/sync/peers.yaml, Released, Ranked: what a room's render of a row did: whether the
/// row moved, the room records it placed in held fields and those it saw leave, which the
/// driver's held state takes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub moved: bool,
    pub placed: Vec<PlacedHeld>,
    pub left: Vec<LeftHeld>,
}

/// What a frame's sender said its author's chain stood at before it, where the member may not
/// hold the frame before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Given {
    pub author: u32,
    pub turn: Turn,
    pub prior: Prior,
}

/// docs/spec/fields/conflicts.yaml, Front: the held fields of the partition `identity` this
/// process knows landed at or past the store's registration, each kept in the store too
/// (`session_landed`), so a gate reads each from the store once.
#[derive(Default)]
pub(super) struct Landed {
    identity: Arc<str>,
    opened: FxHashSet<String>,
    /// The held fields whose chunk read the deployment refused at or past the registration,
    /// which open their gates while the store stays open and are kept nowhere
    /// (docs/spec/sync/peers.yaml, Stamp).
    refused: FxHashSet<String>,
}

/// What the store knows of the partition's session, kept beside its head.
#[derive(Clone, Copy)]
pub(super) enum Peers {
    Unread,
    Closed,
    Open(u32),
}

/// A row as a placement, retraction or close leaves it, read once and written once.
struct Staged {
    fields: Object,
    created: f64,
    present: bool,
    held: bool,
    changed: bool,
}

/// The rows one commit of the session stages, by table and id, and the frames it read.
#[derive(Default)]
struct Rows(FxHashMap<(String, String), Staged>, Frames);

/// The frames one commit read, by author and turn, each decoded once; none for one the store
/// does not hold.
#[derive(Default)]
struct Frames(FxHashMap<(u32, Turn), Option<Indexed>>);

/// A frame as a commit takes rows from it: the places of its value images by the table and the
/// row each writes, and the fields each image unsets by its place.
struct Indexed {
    frame: Frame,
    rows: FxHashMap<String, FxHashMap<String, Vec<usize>>>,
    unset: FxHashMap<usize, Vec<String>>,
}

impl Indexed {
    fn new(frame: Frame) -> Self {
        let mut rows: FxHashMap<String, FxHashMap<String, Vec<usize>>> = FxHashMap::default();
        for (at, image) in frame.images.iter().enumerate() {
            if let Image::Value { table, row_id, .. } = image {
                rows.entry(table.clone())
                    .or_default()
                    .entry(row_id.clone())
                    .or_default()
                    .push(at);
            }
        }
        let mut unset: FxHashMap<usize, Vec<String>> = FxHashMap::default();
        for each in &frame.unset {
            if let Ok(at) = usize::try_from(each.image) {
                unset
                    .entry(at)
                    .or_default()
                    .extend(each.fields.iter().cloned());
            }
        }
        Self { frame, rows, unset }
    }

    /// Each value image of the row `table` and `id` name, in frame order, with the fields it
    /// unsets.
    fn images(&self, table: &str, id: &str) -> impl Iterator<Item = (&Value, &[String])> + '_ {
        self.rows
            .get(table)
            .and_then(|rows| rows.get(id))
            .into_iter()
            .flatten()
            .filter_map(|at| match self.frame.images.get(*at) {
                Some(Image::Value { value, .. }) => {
                    Some((value, self.unset.get(at).map_or(&[][..], Vec::as_slice)))
                }
                _ => None,
            })
    }
}

/// The fields each image of a frame unsets, by the place of the image.
struct Unsets<'f>(FxHashMap<usize, Vec<&'f str>>);

impl<'f> Unsets<'f> {
    fn new(frame: &'f Frame) -> Self {
        let mut by_image: FxHashMap<usize, Vec<&str>> = FxHashMap::default();
        for unset in &frame.unset {
            if let Ok(at) = usize::try_from(unset.image) {
                by_image
                    .entry(at)
                    .or_default()
                    .extend(unset.fields.iter().map(String::as_str));
            }
        }
        Self(by_image)
    }

    /// The fields image `at` sets, each with the value it sets, and those it removes.
    fn written(&self, at: usize, value: &'f Value) -> Vec<(&'f str, Option<&'f Value>)> {
        #[cfg(feature = "counters")]
        crate::COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut fields: Vec<(&str, Option<&Value>)> =
            value.as_object().map_or_else(Vec::new, |object| {
                object
                    .entries()
                    .map(|(name, value)| (&**name, Some(value)))
                    .collect()
            });
        if let Some(names) = self.0.get(&at) {
            fields.extend(names.iter().map(|name| (*name, None)));
        }
        fields
    }
}

/// The rows a frame inserts, by table and id.
struct Inserts<'f>(FxHashSet<(&'f str, &'f str)>);

impl<'f> Inserts<'f> {
    fn new(frame: &'f Frame) -> Self {
        Self(
            frame
                .inserts
                .iter()
                .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
                .collect(),
        )
    }

    fn holds(&self, table: &str, row_id: &str) -> bool {
        #[cfg(feature = "counters")]
        crate::COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.0.contains(&(table, row_id))
    }
}

/// What a member decided of a record (docs/spec/sync/peers.yaml, Released).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decided {
    /// A verdict named it rejected, with its author's signature of that verdict where the member
    /// holds it.
    Rejected(Option<Signature>),
    /// The hosted id of each row its run inserted, `(table, minted, hosted)`.
    Inserted(Vec<(String, String, String)>),
}

/// The frame's held writes, each naming its row by the place of the image that writes it.
/// Each held row of a frame as it carries it, `framed` giving each row's ops spelled
/// (docs/spec/sync/peers.yaml, Placed).
pub(super) fn held(
    images: &[Image],
    rows: &[HeldRow],
    framed: Vec<Vec<u8>>,
) -> Result<Vec<HeldWrite>, StorageError> {
    let mut places: FxHashMap<(&str, &str), usize> = FxHashMap::default();
    for (at, image) in images.iter().enumerate() {
        if let Image::Value { table, row_id, .. } = image {
            places.entry((table, row_id)).or_insert(at);
        }
    }
    rows.iter()
        .zip(framed)
        .map(|(row, rows)| {
            let image = places
                .get(&(&*row.table, &*row.row_id))
                .ok_or_else(unimaged)?;
            Ok(HeldWrite {
                image: u32::try_from(*image).map_err(|_| unimaged())?,
                name: row.name.clone(),
                counter: row.counter,
                argument: row.argument.clone(),
                rows,
            })
        })
        .collect()
}

/// Moves each cell `frame` shows from the order `was` to `now`, every one its images name that
/// still shows it.
fn reorder(
    keys: &mut crate::keyspace::Keys<'_>,
    identity: &str,
    frame: &Frame,
    was: Rank,
    now: Rank,
) -> Result<(), StorageError> {
    let (inserts, unsets) = (Inserts::new(frame), Unsets::new(frame));
    for (at, image) in frame.images.iter().enumerate() {
        let (table, row_id, fields) = match image {
            Image::Value {
                table,
                row_id,
                value,
                ..
            } => {
                let mut fields = unsets.written(at, value);
                if inserts.holds(table, row_id) {
                    fields.push((ROW, None));
                }
                (table, row_id, fields)
            }
            Image::Deleted { table, row_id } => (table, row_id, vec![(ROW, None)]),
        };
        for (field, _) in fields {
            if let Some(mut cell) = keys.session_cell(identity, table, row_id, field)?
                && cell.order == was
            {
                cell.order = now;
                keys.session_cell_write(identity, table, row_id, field, &cell)?;
            }
        }
    }
    Ok(())
}

/// Each held record `frame` names, as `(table, row, field, counter, rows)`.
fn held_writes(frame: &Frame) -> Vec<(String, String, String, i64, Vec<u8>)> {
    frame
        .held
        .iter()
        .filter_map(|write| {
            let at = usize::try_from(write.image).ok()?;
            let Image::Value { table, row_id, .. } = frame.images.get(at)? else {
                return None;
            };
            Some((
                table.clone(),
                row_id.clone(),
                write.name.clone(),
                write.counter,
                write.rows.clone(),
            ))
        })
        .collect()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unimaged() -> StorageError {
    StorageError::Invariant("a held write names a row its frame writes no image of".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn closed() -> StorageError {
    StorageError::Invariant("no session is open".to_owned())
}

impl Txn<'_> {
    /// The open session's head, `None` while none is open: what decides whether a queuing commit
    /// writes a frame, so a store with no session writes nothing of one.
    pub(super) fn session_head(&self) -> Result<Option<Head>, StorageError> {
        Ok(self.session_clock()?.head())
    }

    fn session_clock(&self) -> Result<Clock, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| keys.session_clock(&identity))
    }

    fn session_clock_write(&self, clock: Clock) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.session_clock_write(&identity, clock))
    }

    /// docs/spec/sync/peers.yaml, Stamp: the clock past `stamp`, the greatest of this principal's
    /// floors and of every mark landed chunks carried, so every frame it stamps after outranks
    /// what it landed. The store keeps the clock whether or not a session is open, so a landing
    /// before an open, or between a close and the next, still teaches it
    /// (`lean/Embedded/Front.lean`, `after_clear`).
    pub(super) fn session_absorb(&self, stamp: u64) -> Result<(), StorageError> {
        if stamp == 0 {
            return Ok(());
        }
        let clock = self.session_clock()?;
        if clock.stamp < stamp {
            self.session_clock_write(Clock { stamp, ..clock })?;
        }
        Ok(())
    }

    /// The open session's member index, read from its head once a partition.
    pub(super) fn session_member(&self) -> Result<Option<u32>, StorageError> {
        match self.store().peers.read() {
            Peers::Open(me) => return Ok(Some(me)),
            Peers::Closed => return Ok(None),
            Peers::Unread => {}
        }
        let me = self.session_head()?.map(|head| head.me);
        self.store()
            .peers
            .write(me.map_or(Peers::Closed, Peers::Open));
        Ok(me)
    }

    fn session_head_write(&self, head: Head) -> Result<(), StorageError> {
        let clock = self.session_clock()?;
        self.session_clock_write(Clock {
            member: Member::Open {
                me: head.me,
                unstamped: clock.unstamped(),
            },
            stamp: head.stamp,
            ..clock
        })
    }

    /// Opens a session in which this member is `me`, its clock the store's; a session already
    /// open keeps its state, and one open as [`Rank::UNASSIGNED`] gives every frame it queued
    /// meanwhile, none of them sent, the index `me` (docs/spec/sync/peers.yaml, Members).
    pub(super) fn session_open(&self, me: u32) -> Result<(), StorageError> {
        self.atomic(|| {
            let clock = self.session_clock()?;
            if clock.me() == Some(me) {
                return Ok(());
            }
            if clock.me() == Some(Rank::UNASSIGNED) {
                self.session_assign(me)?;
            }
            self.session_clock_write(Clock {
                member: Member::Open {
                    me,
                    unstamped: clock.unstamped(),
                },
                ..clock
            })
        })?;
        self.store().peers.write(Peers::Open(me));
        Ok(())
    }

    /// Moves each frame queued under [`Rank::UNASSIGNED`] to the author `me`, with the cells that
    /// show it: what it touches is those frames and their cells.
    fn session_assign(&self, me: u32) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            for (mut frame, _) in
                keys.session_frames(&identity, Rank::UNASSIGNED, Turn::default())?
            {
                let unsent = Rank {
                    stamp: frame.stamp,
                    author: Rank::UNASSIGNED,
                    turn: frame.turn(),
                };
                let call = keys.session_call(&identity, Rank::UNASSIGNED, frame.turn())?;
                keys.session_frame_delete(&identity, Rank::UNASSIGNED, frame.turn())?;
                frame.author = me;
                keys.session_frame_write(&identity, &frame, call.as_deref(), None, &mut |_| None)?;
                reorder(
                    keys,
                    &identity,
                    &frame,
                    unsent,
                    Rank {
                        author: me,
                        ..unsent
                    },
                )?;
            }
            Ok(())
        })
    }

    /// The rows the run read that a session's insert placed, each named by the record that
    /// inserted it (docs/spec/sync/peers.yaml, Carried).
    pub(super) fn session_needs(
        &self,
        me: u32,
        read: &BTreeMap<String, BTreeSet<Arc<str>>>,
    ) -> Result<Vec<Need>, StorageError> {
        let identity = self.identity_key.read();
        let mut needs = BTreeSet::new();
        for (table, ids) in read {
            for id in ids {
                let cell = self
                    .driver
                    .keys(&mut |keys| keys.session_cell(&identity, table, id, ROW))?;
                if let Some(cell) = cell
                    && cell.did == Did::Inserted
                    && cell.order.author != me
                {
                    needs.insert((cell.order.author, cell.order.turn));
                }
            }
        }
        Ok(needs
            .into_iter()
            .map(|(author, turn)| Need {
                author,
                draw: turn.draw,
                counter: turn.counter,
            })
            .collect())
    }

    /// docs/spec/sync/peers.yaml, Stamp: the frame the current writer's record `counter` takes,
    /// under the writer's draw, past every draw the store's earlier writers took, so neither a
    /// rotation nor a cut numbers one twice (docs/spec/sync/reclaim.yaml, Peered).
    pub(super) fn session_turn(&self, counter: u64) -> Result<Turn, StorageError> {
        let replica = self.fields_replica()?;
        Ok(Turn::new(
            replica.draw,
            replica.base - replica.drawn + counter + 1,
        ))
    }

    /// docs/spec/sync/peers.yaml, Stamp: the frame the queued record committed at `commit_seq`
    /// as record `counter` of its writer took at its commit: a retired writer's under the draw it
    /// framed in, never the current one's (docs/spec/sync/reclaim.yaml, Fresh).
    pub(super) fn session_framed(
        &self,
        commit_seq: i64,
        counter: u64,
    ) -> Result<Turn, StorageError> {
        let retired = self
            .read_replica_for_identity(&self.identity_key.read())?
            .and_then(|replica| replica.retired_of(commit_seq).copied());
        match retired {
            Some(retired) => Ok(Turn::new(retired.draw, retired.from + counter + 1)),
            None => self.session_turn(counter),
        }
    }

    /// docs/spec/sync/peers.yaml, Effects: the queuing commit's frame, kept unsent, and a cell of
    /// each field it sets keyed at its stamp (a waiting frame's moves at its send), its base what the
    /// field held before the session first wrote it (`before`, by image, what the run found the
    /// fields it set holding, where no cell holds it).
    /// A row it inserts keeps its insert's cell; a row it deletes keeps only the delete's: its
    /// delete is final.
    pub(super) fn session_queued(
        &self,
        frame: &Frame,
        mutation: &str,
        before: &[Option<Object>],
    ) -> Result<usize, StorageError> {
        let identity = self.identity_key.read();
        let order = Rank {
            stamp: frame.stamp,
            author: frame.author,
            turn: frame.turn(),
        };
        self.driver.keys(&mut |keys| {
            let (bytes, _) =
                keys.session_frame_write(&identity, frame, Some(mutation), None, &mut |_| None)?;
            let (inserts, unsets) = (Inserts::new(frame), Unsets::new(frame));
            for (at, image) in frame.images.iter().enumerate() {
                match image {
                    Image::Value {
                        table,
                        row_id,
                        value,
                        creation_time,
                        ..
                    } => {
                        let inserted = inserts.holds(table, row_id);
                        if inserted {
                            keys.session_cell_write(
                                &identity,
                                table,
                                row_id,
                                ROW,
                                &Cell {
                                    order,
                                    did: Did::Inserted,
                                    base: Base::Absent,
                                    created: *creation_time,
                                    deletes: Vec::new(),
                                },
                            )?;
                        }
                        let placed = inserted
                            || keys
                                .session_cell(&identity, table, row_id, ROW)?
                                .is_some_and(|cell| cell.did == Did::Inserted);
                        let prior = before.get(at).and_then(Option::as_ref);
                        for (field, _) in unsets.written(at, value) {
                            let base = match keys.session_cell(&identity, table, row_id, field)? {
                                Some(cell) => cell.base,
                                None if placed => Base::Inserted,
                                None => prior
                                    .and_then(|fields| fields.get(field))
                                    .cloned()
                                    .map_or(Base::Absent, Base::Held),
                            };
                            keys.session_cell_write(
                                &identity,
                                table,
                                row_id,
                                field,
                                &Cell {
                                    order,
                                    did: Did::Wrote,
                                    base,
                                    created: 0.0,
                                    deletes: Vec::new(),
                                },
                            )?;
                        }
                    }
                    Image::Deleted { table, row_id } => {
                        for (field, cell) in keys.session_row_cells(&identity, table, row_id)? {
                            keys.session_cell_delete(&identity, table, row_id, &field)?;
                            if field == ROW {
                                keys.session_unfiled_release(
                                    &identity,
                                    table,
                                    row_id,
                                    (cell.did, cell.order.author),
                                )?;
                            }
                        }
                        keys.session_cell_write(
                            &identity,
                            table,
                            row_id,
                            ROW,
                            &Cell {
                                order,
                                did: Did::Deleted,
                                base: Base::Absent,
                                created: 0.0,
                                deletes: Vec::new(),
                            },
                        )?;
                    }
                }
            }
            Ok(bytes)
        })
    }

    /// docs/spec/sync/peers.yaml, Signed: marks this member's frame `counter` sent, chained after
    /// the frame before it and signed by `sign`, and answers the frame as it goes on a link; a
    /// frame already sent keeps its chain and signature, and one whose stamp waits on its gate
    /// answers none (`session_stamped`). The outbox keeps the identity the frame took beside the call it frames, whichever send signs
    /// it (docs/spec/storage/outbox.md, Framed).
    pub(super) fn session_send(
        &self,
        counter: Turn,
        sign: &mut dyn FnMut(&[u8]) -> Signature,
    ) -> Result<Option<Frame>, StorageError> {
        self.atomic(|| {
            if !self.session_stamped(counter, false)? {
                return Ok(None);
            }
            let head = self.session_head()?.ok_or_else(closed)?;
            let identity = self.identity_key.read();
            let root = self.replica_root()?;
            let mut chained = None;
            let mut call = None;
            let sent = self.driver.keys(&mut |keys| {
                let Some(frame) = keys.session_frame(&identity, head.me, counter)? else {
                    return Ok(None);
                };
                if keys
                    .session_signature(&identity, head.me, counter)?
                    .is_some()
                {
                    return Ok(Some(frame));
                }
                let prior = match counter.before() {
                    Some(before) => match keys.session_chained(&identity, head.me, before)? {
                        Some((_, chain)) => chain.map(Prior::After),
                        None => Some(Prior::First),
                    },
                    None => Some(Prior::First),
                };
                call = keys.session_call(&identity, head.me, counter)?;
                let (_, chain) = keys.session_frame_write(
                    &identity,
                    &frame,
                    call.as_deref(),
                    prior,
                    &mut |bytes| Some(sign(bytes)),
                )?;
                chained = chain;
                Ok(Some(frame))
            })?;
            if let (Some(frame), Some(chain)) = (sent.as_ref(), chained) {
                self.held_chained(&held_writes(frame), chain)?;
            }
            if let (Some(frame), Some(chain), Some(id)) = (sent.as_ref(), chained, call) {
                let line = self
                    .replica_record()?
                    .drew(frame.draw, self.fields_replica()?.draw);
                self.driver.outbox_stage(OutboxFrame::Framed {
                    id,
                    framing: Signer {
                        writer: frame.author,
                        frame: frame.counter,
                        stamp: frame.stamp,
                        line,
                        root,
                        chain,
                    },
                })?;
            }
            Ok(sent)
        })
    }

    /// docs/spec/fields/conflicts.yaml, Front: the driver took up the deployment's query set at
    /// `version`, after the landing's commit raised the clock past what the chunks carry, the
    /// chunks of each held field `current` names answered there. Once the store is registered and
    /// `version` is at or past it, each such field's gate opens for good: it is kept in the store,
    /// read again at a reopen, so it holds offline.
    pub(super) fn session_current(
        &self,
        version: u64,
        current: &mut dyn Iterator<Item = &str>,
    ) -> Result<(), StorageError> {
        let clock = self.session_clock()?;
        if clock
            .registered
            .is_none_or(|registered| version < registered)
        {
            return Ok(());
        }
        let identity = self.identity_key.read();
        let mut landed = self.store().landed.lock();
        if landed.identity != identity {
            *landed = Landed {
                identity: Arc::clone(&identity),
                ..Landed::default()
            };
        }
        for name in current {
            if landed.opened.contains(name) {
                continue;
            }
            self.driver.keys(&mut |keys| {
                if !keys.session_landed(&identity, name)? {
                    keys.session_landed_write(&identity, name)?;
                }
                Ok(())
            })?;
            landed.opened.insert(name.to_owned());
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Stamp: the deployment refused the chunk read of each held field
    /// `refused` names in its query set at `version`. Once the store is registered and `version`
    /// is at or past it, each such field's gate opens until the store closes, kept nowhere, for no
    /// chunk raised the clock: a reopen shuts it again until its chunks land.
    pub(super) fn session_refused(
        &self,
        version: u64,
        refused: &mut dyn Iterator<Item = &str>,
    ) -> Result<(), StorageError> {
        let clock = self.session_clock()?;
        if clock
            .registered
            .is_none_or(|registered| version < registered)
        {
            return Ok(());
        }
        let identity = self.identity_key.read();
        let mut landed = self.store().landed.lock();
        if landed.identity != identity {
            *landed = Landed {
                identity: Arc::clone(&identity),
                ..Landed::default()
            };
        }
        for name in refused {
            landed.refused.insert(name.to_owned());
        }
        Ok(())
    }

    /// docs/spec/fields/conflicts.yaml, Front: a push answer that settled a record of the store
    /// committed at `ts`, at or after the commit that registered it; the first named is kept.
    pub(super) fn session_registered(&self, ts: u64) -> Result<(), StorageError> {
        let clock = self.session_clock()?;
        if clock.registered.is_none() {
            self.session_clock_write(Clock {
                registered: Some(ts),
                ..clock
            })?;
        }
        Ok(())
    }

    /// docs/spec/fields/conflicts.yaml, Front: the held fields of `writes`, as `(table, row,
    /// field)`, whose records can meet a mark: of every kind but a text, whose fold keeps no
    /// floor and reads no rank. Each is named where the store files its field, under its row's
    /// hosted id once a settlement refiled it (docs/spec/storage/ids.md, Settled), as the
    /// landing or refusal of its chunk read names it.
    pub(super) fn session_marked<'w>(
        &self,
        writes: impl Iterator<Item = (&'w str, &'w str, &'w str)>,
    ) -> Result<Vec<String>, StorageError> {
        let mut names = Vec::new();
        for (table, row, field) in writes {
            if !matches!(self.fields_kind(table, field)?, sequence::Kind::Text) {
                let row = self.fields_row_now(table, row)?;
                names.push(super::reference(table, &row, field));
            }
        }
        Ok(names)
    }

    /// docs/spec/fields/conflicts.yaml, Front: of the held fields `names` a frame writes, those
    /// its gate waits on: every one while the store is unregistered, and otherwise each whose
    /// chunks have not landed at or past the registration (`lean/Embedded/Front.lean`,
    /// `sent_gated`).
    fn session_shut(&self, clock: Clock, names: Vec<String>) -> Result<Vec<String>, StorageError> {
        if clock.registered.is_none() {
            return Ok(names);
        }
        let identity = self.identity_key.read();
        let mut landed = self.store().landed.lock();
        if landed.identity != identity {
            *landed = Landed {
                identity: Arc::clone(&identity),
                ..Landed::default()
            };
        }
        let mut shut = Vec::new();
        for name in names {
            if landed.opened.contains(&name) || landed.refused.contains(&name) {
                continue;
            }
            if self
                .driver
                .keys(&mut |keys| keys.session_landed(&identity, &name))?
            {
                landed.opened.insert(name);
            } else {
                shut.push(name);
            }
        }
        Ok(shut)
    }

    /// docs/spec/sync/peers.yaml, Stamp: whether the queuing commit's stamp is its frame's, for a
    /// frame writing the held fields `names` that can meet a mark: no own frame before it waits,
    /// and its gate is open.
    pub(super) fn session_queue_gated(&self, names: Vec<String>) -> Result<bool, StorageError> {
        let clock = self.session_clock()?;
        Ok(clock.unstamped().is_none() && self.session_shut(clock, names)?.is_empty())
    }

    /// docs/spec/sync/peers.yaml, Stamp: own frame `counter` waits on its gate at `WAITING`,
    /// and every own frame after it.
    pub(super) fn session_waits(&self, counter: Turn) -> Result<(), StorageError> {
        let clock = self.session_clock()?;
        match clock.member {
            Member::Open {
                me,
                unstamped: None,
            } => self.session_clock_write(Clock {
                member: Member::Open {
                    me,
                    unstamped: Some(counter),
                },
                ..clock
            }),
            Member::Open {
                unstamped: Some(_), ..
            } => Ok(()),
            Member::Closed => Err(closed()),
        }
    }

    /// The first own frame that waits, and the held fields its gate waits on.
    fn session_waiting_gate(&self) -> Result<Option<(Frame, Vec<String>)>, StorageError> {
        let clock = self.session_clock()?;
        let Member::Open {
            me,
            unstamped: Some(from),
        } = clock.member
        else {
            return Ok(None);
        };
        let identity = self.identity_key.read();
        let Some(frame) = self.driver.keys(&mut |keys| {
            keys.session_frame_after(
                &identity,
                me,
                Turn::new(from.draw, from.counter.saturating_sub(1)),
            )
        })?
        else {
            return Ok(None);
        };
        let writes = held_writes(&frame);
        let names = self.session_marked(
            writes
                .iter()
                .map(|(table, row, field, _, _)| (table.as_str(), row.as_str(), field.as_str())),
        )?;
        let shut = self.session_shut(clock, names)?;
        Ok(Some((frame, shut)))
    }

    /// docs/spec/fields/conflicts.yaml, Front: the held fields the gate of this member's first
    /// waiting frame waits on, whose chunks the driver holds open until they land.
    pub(super) fn session_gate(&self) -> Result<Vec<String>, StorageError> {
        Ok(self
            .session_waiting_gate()?
            .map_or_default(|(_, shut)| shut))
    }

    /// docs/spec/sync/peers.yaml, Stamp: whether own frame `counter` holds its stamp. The own
    /// frames that wait take theirs in counter order through `counter`, each one past the clock,
    /// at the first send of one, a link's or a push's (`push`), while the gate of each is open;
    /// the push that registers the store waits on nothing and stamps each as it goes
    /// (`lean/Embedded/Front.lean`, `registering_goes`). A waiting frame ranks at `WAITING`,
    /// above every stamp, and the stamp it takes is above every stamp the member placed and
    /// every mark and floor it landed, so each cell and held record of it moves to the stamp
    /// keeping its place (`restamp_keeps`).
    pub(super) fn session_stamped(&self, counter: Turn, push: bool) -> Result<bool, StorageError> {
        self.atomic(|| {
            let registering = push && self.session_clock()?.registered.is_none();
            loop {
                let clock = self.session_clock()?;
                let Member::Open {
                    me,
                    unstamped: Some(from),
                } = clock.member
                else {
                    return Ok(true);
                };
                if counter < from {
                    return Ok(true);
                }
                let Some((mut frame, shut)) = self.session_waiting_gate()? else {
                    self.session_clock_write(Clock {
                        member: Member::Open {
                            me,
                            unstamped: None,
                        },
                        ..clock
                    })?;
                    return Ok(true);
                };
                if frame.turn() > counter {
                    if frame.turn() != from {
                        self.session_clock_write(Clock {
                            member: Member::Open {
                                me,
                                unstamped: Some(frame.turn()),
                            },
                            ..clock
                        })?;
                    }
                    return Ok(true);
                }
                if !registering && !shut.is_empty() {
                    if frame.turn() != from {
                        self.session_clock_write(Clock {
                            member: Member::Open {
                                me,
                                unstamped: Some(frame.turn()),
                            },
                            ..clock
                        })?;
                    }
                    return Ok(false);
                }
                let was = Rank {
                    stamp: frame.stamp,
                    author: me,
                    turn: frame.turn(),
                };
                let stamp = (clock.stamp + 1).min(SAFE);
                frame.stamp = stamp;
                let identity = self.identity_key.read();
                self.driver.keys(&mut |keys| {
                    let call = keys.session_call(&identity, me, frame.turn())?;
                    keys.session_frame_write(
                        &identity,
                        &frame,
                        call.as_deref(),
                        None,
                        &mut |_| None,
                    )?;
                    reorder(keys, &identity, &frame, was, Rank { stamp, ..was })
                })?;
                self.held_restamped(&held_writes(&frame), stamp)?;
                let clock = self.session_clock()?;
                self.session_clock_write(Clock {
                    stamp: clock.stamp.max(stamp),
                    member: Member::Open {
                        me,
                        unstamped: Some(frame.turn().after()),
                    },
                    ..clock
                })?;
            }
        })
    }

    /// docs/spec/sync/peers.yaml, Stamp: the next stamp, one past the clock, written in the commit
    /// that takes it: a queuing commit's for its frame, or a link note's.
    pub(super) fn session_stamp(&self) -> Result<u64, StorageError> {
        let mut head = self.session_head()?.ok_or_else(closed)?;
        head.stamp = (head.stamp + 1).min(SAFE);
        self.session_head_write(head)?;
        Ok(head.stamp)
    }

    /// docs/spec/sync/peers.yaml, Tree: gives a link note the next stamp, in its own commit.
    pub(super) fn session_note(&self) -> Result<u64, StorageError> {
        self.atomic(|| self.session_stamp())
    }

    /// docs/spec/sync/peers.yaml, Stamp: this member's last own frame that holds its stamp, as
    /// `(counter, stamp)`: the one before the waiting frames, every one after it above every stamp.
    pub(super) fn session_sent(&self) -> Result<Option<(Turn, u64)>, StorageError> {
        let clock = self.session_clock()?;
        let Some(me) = clock.me() else {
            return Ok(None);
        };
        let identity = self.identity_key.read();
        let before = clock.unstamped().unwrap_or(Turn::MAX);
        Ok(self
            .driver
            .keys(&mut |keys| keys.session_frame_before(&identity, me, before))?
            .map(|frame| (frame.turn(), frame.stamp)))
    }

    /// The vector: each author's last counter this member holds, its own last queued.
    pub(super) fn session_vector(&self) -> Result<Vec<(u32, Turn)>, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| keys.session_vector(&identity))
    }

    pub(super) fn session_frame(
        &self,
        author: u32,
        counter: Turn,
    ) -> Result<Option<Frame>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.session_frame(&identity, author, counter))
    }

    /// The frame of `author` this member holds before `before`, the last in turn order.
    pub(super) fn session_frame_before(
        &self,
        author: u32,
        before: Turn,
    ) -> Result<Option<Frame>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.session_frame_before(&identity, author, before))
    }

    /// The row `table` and `id` name as this commit stages it, read the first time it asks.
    fn session_staged<'r>(
        &self,
        rows: &'r mut FxHashMap<(String, String), Staged>,
        table: &str,
        id: &str,
    ) -> Result<&'r mut Staged, StorageError> {
        let key = (table.to_owned(), id.to_owned());
        if !rows.contains_key(&key) {
            let runtime = self.store().runtime(table)?;
            let held = self.documents(&runtime, |documents| documents.read(id))?;
            let staged = match held {
                Some(doc) => Staged {
                    fields: runtime.layout.data.decode(doc.data())?,
                    created: doc.creation_time(),
                    present: true,
                    held: true,
                    changed: false,
                },
                None => Staged {
                    fields: Object::new(),
                    created: 0.0,
                    present: false,
                    held: false,
                    changed: false,
                },
            };
            rows.insert(key.clone(), staged);
        }
        rows.get_mut(&key)
            .ok_or_else(|| StorageError::Invariant("a staged row went missing".to_owned()))
    }

    /// Writes every row `rows` changed, without the store clock observing their creation times:
    /// a placed row carries its author's, which never moves this member's `Date.now`
    /// (docs/spec/sync/peers.yaml, Stamp).
    fn session_commit(&self, rows: Rows) -> Result<Option<CommitResult>, StorageError> {
        let mut written = Vec::new();
        for ((table, id), staged) in rows.0 {
            if !staged.changed {
                continue;
            }
            let runtime = self.store().runtime(&table)?;
            if staged.present {
                let encoded = Value::Object(staged.fields).encode();
                let doc = runtime.layout.data.doc(&encoded, staged.created, &[])?;
                self.documents(&runtime, |documents| {
                    documents.write(&id, doc, !staged.held)
                })?;
            } else if staged.held {
                self.documents(&runtime, |documents| documents.delete(&id).map(drop))?;
            } else {
                continue;
            }
            written.push(RowKey {
                table,
                document_id: id,
            });
        }
        if written.is_empty() {
            return Ok(None);
        }
        written.sort_by(|left, right| {
            (&left.table, &left.document_id).cmp(&(&right.table, &right.document_id))
        });
        self.write_commit(
            written,
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
        .map(Some)
    }

    /// `author`'s frames this member holds past `after`, in counter order, with their chains.
    pub(super) fn session_frames(
        &self,
        author: u32,
        after: Turn,
    ) -> Result<Vec<(Frame, Option<Chain>)>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.session_frames(&identity, author, after))
    }

    /// The author's signature of its frame `counter`, where this member holds the frame signed.
    pub(super) fn session_signature(
        &self,
        author: u32,
        counter: Turn,
    ) -> Result<Option<Signature>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.session_signature(&identity, author, counter))
    }

    /// The author's chain through its frame `counter`, where this member holds the frame and
    /// knows the chain.
    pub(super) fn session_chain(
        &self,
        author: u32,
        counter: Turn,
    ) -> Result<Option<Chain>, StorageError> {
        let identity = self.identity_key.read();
        Ok(self
            .driver
            .keys(&mut |keys| keys.session_chained(&identity, author, counter))?
            .and_then(|(_, chain)| chain))
    }

    /// docs/spec/sync/peers.yaml, Placed: places `frames` in one commit, each author's chain
    /// through them taken from the frame before it where held, else from what `given` says.
    pub(super) fn session_place(
        &self,
        frames: &[Frame],
        given: &[Given],
        signatures: &[Signature],
    ) -> Result<Placed, StorageError> {
        self.atomic(|| {
            let mut head = self.session_head()?.ok_or_else(closed)?;
            let mut rows = Rows::default();
            let mut placed = Placed::default();
            let priors: FxHashMap<(u32, Turn), Prior> = given
                .iter()
                .map(|given| ((given.author, given.turn), given.prior))
                .collect();
            let mut readied = Vec::new();
            for (at, frame) in frames.iter().enumerate() {
                let prior = priors.get(&(frame.author, frame.turn())).copied();
                let signature = signatures.get(at).copied();
                if let Some(ready) = self.session_frame_place(
                    &mut head,
                    &mut rows,
                    &mut placed,
                    frame,
                    (prior, signature),
                )? {
                    readied.push((frame, ready));
                }
            }
            self.session_head_write(head)?;
            placed.commit = self.session_commit(rows)?;
            for (frame, ready) in &readied {
                for commit in self.session_held_place(frame, ready, &mut placed.held)? {
                    placed.rendered.extend(
                        commit
                            .rows
                            .iter()
                            .map(|row| (row.table.clone(), row.document_id.clone())),
                    );
                }
            }
            readied.retain(|(frame, _)| !frame.fields.is_empty());
            self.fields_place(&readied, &mut placed)?;
            Ok(placed)
        })
    }

    /// Skips a frame only where the member holds it, so an author's frames reaching it out of
    /// counter order each place; one held whose chain differs from the arriving one's is forked,
    /// unless this member authored the one it holds (docs/spec/sync/peers.yaml, Signed). Answers
    /// the rows its writes placed on now, the frame held with the author's signature beside it,
    /// or none where it skipped the frame.
    fn session_frame_place(
        &self,
        head: &mut Head,
        rows: &mut Rows,
        placed: &mut Placed,
        frame: &Frame,
        (given, signature): (Option<Prior>, Option<Signature>),
    ) -> Result<Option<Vec<(String, String)>>, StorageError> {
        let identity = self.identity_key.read();
        let prior = match given {
            Some(prior) => Some(prior),
            None => match frame.turn().before() {
                None => Some(Prior::First),
                Some(before) => self
                    .driver
                    .keys(&mut |keys| keys.session_chained(&identity, frame.author, before))?
                    .and_then(|(_, chain)| chain)
                    .map(Prior::After),
            },
        };
        let holds = self
            .driver
            .keys(&mut |keys| keys.session_chained(&identity, frame.author, frame.turn()))?;
        if let Some((held, chain)) = holds {
            placed.skipped += 1;
            let forked = match (chain, prior) {
                (Some(chain), Some(prior)) => {
                    let mut out = Writer::new();
                    frame.encode(&mut out);
                    prior.chain(&out.finish()) != chain
                }
                _ => held != *frame,
            };
            if forked && frame.author != head.me {
                placed.forked.push((frame.author, frame.turn()));
            }
            return Ok(None);
        }
        if frame.author == head.me {
            placed.skipped += 1;
            return Ok(None);
        }
        self.driver.keys(&mut |keys| {
            keys.session_frame_write(&identity, frame, None, prior, &mut |_| signature)
                .map(drop)
        })?;
        head.stamp = head.stamp.max(frame.stamp);
        placed.frames += 1;
        drop(identity);
        let mut ready = Vec::new();
        for row in touched(frame) {
            if self.session_row_ready(frame, (&row.0, &row.1))? {
                ready.push(row);
            } else {
                placed.waits += 1;
            }
        }
        self.session_images_place(rows, placed, frame, &ready)?;
        Ok(Some(ready))
    }

    /// docs/spec/sync/peers.yaml, Placed: whether `frame`'s writes to `row` place now: its
    /// author's frame before it on the row placed, one seek (`lean/Embedded/Snapshot.lean`,
    /// `chained_iff`), and each field row it writes there files. Else the frame waits on the row,
    /// on the first field row it cannot file where its author's frame before it placed, so a
    /// frame writing only plain fields waits on nothing but that frame (`plain_at_once`).
    fn session_row_ready(&self, frame: &Frame, row: (&str, &str)) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let (author, turn) = (frame.author, frame.turn());
        let behind = self.driver.keys(&mut |keys| {
            keys.session_row_next(&identity, author, row, (turn, lsm::Order::Desc))
        })?;
        drop(identity);
        let lacks = match behind {
            Some(_) => None,
            None => match self.fields_lacks(frame, row)? {
                None => return Ok(true),
                lacks => lacks,
            },
        };
        if let Some((place, wait)) = lacks {
            self.fields_waits(&place, wait, (author, turn))?;
        }
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.session_row_wait_write(&identity, author, row, turn))?;
        Ok(false)
    }

    /// docs/spec/sync/peers.yaml, Placed: a wait `frame`'s writes to `row` stood on moved, so they
    /// place, in their own commit, where they still wait, their author's frame before them on the
    /// row placed and each field row they write there files; their author's next frame waiting on
    /// the row is tried in turn (`lean/Embedded/Snapshot.lean`, `turned_prefix`).
    pub(in crate::store) fn session_row_retry(
        &self,
        (author, turn): (u32, Turn),
        row: (&str, &str),
        woken: &mut super::fields::Woken,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let (waits, behind) = self.driver.keys(&mut |keys| {
            Ok((
                keys.session_row_waits(&identity, author, row, turn)?,
                keys.session_row_next(&identity, author, row, (turn, lsm::Order::Desc))?,
            ))
        })?;
        if !waits || behind.is_some() {
            return Ok(());
        }
        let Some(frame) = self
            .driver
            .keys(&mut |keys| keys.session_frame(&identity, author, turn))?
        else {
            return self
                .driver
                .keys(&mut |keys| keys.session_row_wait_delete(&identity, author, row, turn));
        };
        drop(identity);
        if let Some((place, wait)) = self.fields_lacks(&frame, row)? {
            return self.fields_waits(&place, wait, (author, turn));
        }
        self.session_row_placed(&frame, row, woken)
    }

    /// `frame`'s writes to `row`, which waited, placed: its plain values in a commit of their own
    /// and its field rows filed, and its author's next frame waiting on the row tried.
    fn session_row_placed(
        &self,
        frame: &Frame,
        row: (&str, &str),
        woken: &mut super::fields::Woken,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let (author, turn) = (frame.author, frame.turn());
        let next = self.driver.keys(&mut |keys| {
            keys.session_row_wait_delete(&identity, author, row, turn)?;
            keys.session_row_next(&identity, author, row, (turn, lsm::Order::Asc))
        })?;
        drop(identity);
        let owned = (row.0.to_owned(), row.1.to_owned());
        let mut rows = Rows::default();
        let mut placed = Placed::default();
        self.session_images_place(&mut rows, &mut placed, frame, std::slice::from_ref(&owned))?;
        if let Some(commit) = self.session_commit(rows)? {
            woken.commits.push(commit);
            woken.rows.push(owned.clone());
        }
        self.fields_row_file(frame, row, woken)?;
        for commit in
            self.session_held_place(frame, std::slice::from_ref(&owned), &mut woken.held)?
        {
            woken.rows.extend(
                commit
                    .rows
                    .iter()
                    .map(|row| (row.table.clone(), row.document_id.clone())),
            );
            woken.commits.push(commit);
        }
        if let Some(next) = next {
            woken.parts.push_back(((author, next), owned));
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Placed: `frame`'s held records of `rows`, whose writes place
    /// now, placed in their fields, each pending on its author's push (Released) and added to
    /// `held`; answers the commits that showed the views they moved.
    fn session_held_place(
        &self,
        frame: &Frame,
        rows: &[(String, String)],
        held: &mut Vec<PlacedHeld>,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let mut records = held_writes(frame);
        records.retain(|(table, row, ..)| {
            rows.iter().any(|(placed, id)| placed == table && id == row)
        });
        let Some(writer) = frame
            .writer
            .as_deref()
            .and_then(|writer| <[u8; sequence::WRITER]>::try_from(writer).ok())
            .map(sequence::Writer)
        else {
            return Ok(Vec::new());
        };
        if records.is_empty() {
            return Ok(Vec::new());
        }
        let me = self.session_head()?.ok_or_else(closed)?.me;
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.session_author_write(&identity, &writer, super::fields::authored(frame))
        })?;
        drop(identity);
        let chain = self
            .session_chain(frame.author, frame.turn())?
            .unwrap_or_default();
        let (committed, records) = self.held_place(
            me,
            (frame.author, writer),
            (frame.counter, frame.push, frame.stamp, chain),
            &records,
        )?;
        held.extend(records.into_iter().map(|(field, dot)| PlacedHeld {
            field,
            author: frame.author,
            dot,
            writer,
            record: frame.push,
            frame: frame.counter,
        }));
        Ok(committed)
    }

    /// docs/spec/sync/peers.yaml, Released: `frame`'s record was rejected, so its writes waiting
    /// on each row never place, and its author's next frame waiting there is tried.
    fn session_row_dropped(
        &self,
        frame: &Frame,
        woken: &mut super::fields::Woken,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let (author, turn) = (frame.author, frame.turn());
        for row in touched(frame) {
            let next = self.driver.keys(&mut |keys| {
                if !keys.session_row_waits(&identity, author, (&row.0, &row.1), turn)? {
                    return Ok(None);
                }
                keys.session_row_wait_delete(&identity, author, (&row.0, &row.1), turn)?;
                keys.session_row_next(&identity, author, (&row.0, &row.1), (turn, lsm::Order::Asc))
            })?;
            if let Some(next) = next {
                woken.parts.push_back(((author, next), row));
            }
        }
        Ok(())
    }

    /// `frame`'s plain writes to each of `ready`, staged in `rows`, but those of a row a room's
    /// render stands on, which its room's frames alone place (docs/spec/sync/peers.yaml, Ranked).
    fn session_images_place(
        &self,
        rows: &mut Rows,
        placed: &mut Placed,
        frame: &Frame,
        ready: &[(String, String)],
    ) -> Result<(), StorageError> {
        if ready.is_empty() {
            return Ok(());
        }
        let order = Rank {
            stamp: frame.stamp,
            author: frame.author,
            turn: frame.turn(),
        };
        let (inserts, unsets) = (Inserts::new(frame), Unsets::new(frame));
        for (at, image) in frame.images.iter().enumerate() {
            let (table, row_id) = image.row();
            if !ready
                .iter()
                .any(|(ready_table, ready_row)| ready_table == table && ready_row == row_id)
                || self.room_rowed(table, row_id)?
            {
                continue;
            }
            match image {
                Image::Deleted { table, row_id } => {
                    self.session_delete_place(rows, order, table, row_id)?;
                }
                Image::Value {
                    table,
                    row_id,
                    value,
                    creation_time,
                    ..
                } => {
                    let insert = inserts.holds(table, row_id);
                    let fields = unsets.written(at, value);
                    self.session_value_place(
                        rows,
                        placed,
                        order,
                        (table, row_id),
                        &fields,
                        insert.then_some(*creation_time),
                    )?;
                }
            }
        }
        Ok(())
    }

    /// A delete is final: the row's cell names it, and what the row held before the session's
    /// writes to it is kept for a retraction or a close to restore; a row already deleted adds it
    /// to the deletes its cell names, so a retraction of either leaves the row deleted by the
    /// other.
    fn session_delete_place(
        &self,
        rows: &mut Rows,
        order: Rank,
        table: &str,
        id: &str,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let cells = self
            .driver
            .keys(&mut |keys| keys.session_row_cells(&identity, table, id))?;
        let mut inserted = false;
        if let Some((_, cell)) = cells.iter().find(|(field, _)| field == ROW) {
            match cell.did {
                Did::Deleted => {
                    let Err(at) = cell.deletes.binary_search(&order) else {
                        return Ok(());
                    };
                    if cell.order == order {
                        return Ok(());
                    }
                    let mut also = cell.clone();
                    also.deletes.insert(at, order);
                    return self.driver.keys(&mut |keys| {
                        keys.session_cell_write(&identity, table, id, ROW, &also)
                    });
                }
                Did::Inserted => inserted = true,
                Did::Wrote => {}
                Did::Adopted => return Ok(()),
            }
        }
        let staged = self.session_staged(&mut rows.0, table, id)?;
        let mut base = staged.fields.clone();
        inserted |= !staged.present;
        for (field, cell) in &cells {
            if field == ROW {
                continue;
            }
            match &cell.base {
                Base::Held(value) => {
                    base.insert(field.as_str(), value.clone());
                }
                Base::Absent => {
                    base.remove(field);
                }
                Base::Inserted => inserted = true,
            }
        }
        let deleted = Cell {
            order,
            did: Did::Deleted,
            base: if inserted {
                Base::Inserted
            } else {
                Base::Held(Value::Object(base))
            },
            created: staged.created,
            deletes: Vec::new(),
        };
        staged.present = false;
        staged.changed = true;
        self.driver.keys(&mut |keys| {
            for (field, cell) in &cells {
                keys.session_cell_delete(&identity, table, id, field)?;
                if field == ROW {
                    keys.session_unfiled_release(
                        &identity,
                        table,
                        id,
                        (cell.did, cell.order.author),
                    )?;
                }
            }
            keys.session_cell_write(&identity, table, id, ROW, &deleted)
        })
    }

    /// Each field takes the write whose order is greatest; an insert creates its row under its
    /// author's creation time; a write to a row the member does not hold yet waits as its cells,
    /// which the row's insert takes where they order above it, so placement is order-independent.
    fn session_value_place(
        &self,
        rows: &mut Rows,
        placed: &mut Placed,
        order: Rank,
        (table, id): (&str, &str),
        fields: &[(&str, Option<&Value>)],
        insert: Option<f64>,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let row = self
            .driver
            .keys(&mut |keys| keys.session_cell(&identity, table, id, ROW))?;
        if row
            .as_ref()
            .is_some_and(|cell| matches!(cell.did, Did::Deleted | Did::Adopted))
        {
            placed.lost += fields.len();
            return Ok(());
        }
        let placed_row = row.as_ref().is_some_and(|cell| cell.did == Did::Inserted);
        let staged = self.session_staged(&mut rows.0, table, id)?;
        let inserting = !staged.present && insert.is_some();
        if let Some(created) = insert.filter(|_| inserting) {
            staged.present = true;
            staged.created = created;
            staged.changed = true;
            let cell = Cell {
                order,
                did: Did::Inserted,
                base: Base::Absent,
                created,
                deletes: Vec::new(),
            };
            self.driver
                .keys(&mut |keys| keys.session_cell_write(&identity, table, id, ROW, &cell))?;
        }
        if !staged.present {
            placed.waiting += 1;
        }
        for (name, value) in fields {
            let held = self
                .driver
                .keys(&mut |keys| keys.session_cell(&identity, table, id, name))?;
            if held.as_ref().is_some_and(|cell| cell.order >= order) {
                placed.lost += 1;
                continue;
            }
            placed.won += 1;
            let base = match held {
                Some(cell) => cell.base,
                None if inserting || !staged.present || placed_row => Base::Inserted,
                None => staged
                    .fields
                    .get(name)
                    .cloned()
                    .map_or(Base::Absent, Base::Held),
            };
            if staged.present {
                match value {
                    Some(value) => {
                        staged.fields.insert(*name, (*value).clone());
                    }
                    None => {
                        staged.fields.remove(name);
                    }
                }
                staged.changed = true;
            }
            let cell = Cell {
                order,
                did: Did::Wrote,
                base,
                created: 0.0,
                deletes: Vec::new(),
            };
            self.driver
                .keys(&mut |keys| keys.session_cell_write(&identity, table, id, name, &cell))?;
        }
        if !inserting {
            return Ok(());
        }
        let cells = self
            .driver
            .keys(&mut |keys| keys.session_row_cells(&identity, table, id))?;
        for (name, cell) in cells {
            if name == ROW || cell.order <= order {
                continue;
            }
            self.session_take(
                &mut rows.1,
                cell.order,
                (table, id),
                &name,
                &mut staged.fields,
            )?;
        }
        Ok(())
    }

    /// Takes into `fields` what the frame `rank` names wrote to `field` of the row: its value,
    /// or its removal for an unset.
    fn session_take(
        &self,
        frames: &mut Frames,
        rank: Rank,
        (table, id): (&str, &str),
        field: &str,
        fields: &mut Object,
    ) -> Result<(), StorageError> {
        let Some(indexed) = self.session_indexed(frames, rank)? else {
            return Ok(());
        };
        for (value, unset) in indexed.images(table, id) {
            #[cfg(feature = "counters")]
            crate::COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Some(value) = value.as_object().and_then(|object| object.get(field)) {
                fields.insert(field, value.clone());
                return Ok(());
            }
            if unset.iter().any(|name| name == field) {
                fields.remove(field);
                return Ok(());
            }
        }
        Ok(())
    }

    /// The frame `rank` names as `frames` holds it, read and indexed the first time a commit asks.
    fn session_indexed<'f>(
        &self,
        frames: &'f mut Frames,
        rank: Rank,
    ) -> Result<Option<&'f Indexed>, StorageError> {
        let indexed = match frames.0.entry((rank.author, rank.turn)) {
            std::collections::hash_map::Entry::Occupied(held) => held.into_mut(),
            std::collections::hash_map::Entry::Vacant(empty) => empty.insert(
                self.session_frame(rank.author, rank.turn)?
                    .map(Indexed::new),
            ),
        };
        Ok(indexed.as_ref())
    }

    /// Puts back what `cell` of `field` on the staged row took: a field its base, which on a row
    /// the session inserted is what the insert wrote, a placed insert out of the store, a placed
    /// delete's row back.
    fn session_restore(
        &self,
        frames: &mut Frames,
        staged: &mut Staged,
        (table, id): (&str, &str),
        field: &str,
        cell: &Cell,
    ) -> Result<(), StorageError> {
        if field == ROW {
            match (cell.did, &cell.base) {
                (Did::Inserted, _) => {
                    staged.present = false;
                    staged.changed = true;
                }
                (Did::Deleted, Base::Held(Value::Object(fields))) => {
                    staged.fields = fields.clone();
                    staged.created = cell.created;
                    staged.present = true;
                    staged.changed = true;
                }
                _ => {}
            }
            return Ok(());
        }
        if !staged.present {
            return Ok(());
        }
        match &cell.base {
            Base::Held(value) => {
                staged.fields.insert(field, value.clone());
            }
            Base::Absent => {
                staged.fields.remove(field);
            }
            Base::Inserted => {
                staged.fields.remove(field);
                let identity = self.identity_key.read();
                let row = self
                    .driver
                    .keys(&mut |keys| keys.session_cell(&identity, table, id, ROW))?;
                if let Some(row) = row.filter(|row| row.did == Did::Inserted) {
                    self.session_take(frames, row.order, (table, id), field, &mut staged.fields)?;
                }
            }
        }
        staged.changed = true;
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released: the author's verdict frame named its record
    /// `rejected`, so every cell its writes still hold goes back to what the field held before.
    /// This member's own record was taken back to the deployment's last answer by its settlement
    /// (sync/pages.yaml, Rejected): its cells go and every other member's cell on its rows stands
    /// over that answer again.
    pub(super) fn session_retract(
        &self,
        author: u32,
        counter: Turn,
        vouch: Option<&Signature>,
    ) -> Result<(Option<CommitResult>, Vec<PlacedHeld>), StorageError> {
        self.atomic(|| {
            let head = self.session_head()?.ok_or_else(closed)?;
            let Some(frame) = self.session_frame(author, counter)? else {
                return Ok((None, Vec::new()));
            };
            let identity = self.identity_key.read();
            self.driver
                .keys(&mut |keys| keys.session_reject(&identity, author, counter, vouch))?;
            drop(identity);
            if author == head.me {
                return Ok((self.session_reverted(&frame)?, Vec::new()));
            }
            self.fields_rejected(&frame)?;
            let mut woken = super::fields::Woken::default();
            self.session_row_dropped(&frame, &mut woken)?;
            let identity = self.identity_key.read();
            let mut rows = Rows::default();
            for (table, row_id) in distinct_rows(&frame.images) {
                let cells = self
                    .driver
                    .keys(&mut |keys| keys.session_row_cells(&identity, table, row_id))?;
                let inserted = cells.iter().any(|(field, cell)| {
                    field == ROW
                        && cell.did == Did::Inserted
                        && (cell.order.author, cell.order.turn) == (author, counter)
                });
                let staged = self.session_staged(&mut rows.0, table, row_id)?;
                for (field, cell) in &cells {
                    if field == ROW
                        && cell.did == Did::Deleted
                        && let Some(left) =
                            cell.kept(&|rank| (rank.author, rank.turn) != (author, counter))
                    {
                        if left != *cell {
                            self.driver.keys(&mut |keys| {
                                keys.session_cell_write(&identity, table, row_id, ROW, &left)
                            })?;
                        }
                        continue;
                    }
                    let own = (cell.order.author, cell.order.turn) == (author, counter);
                    if !own && !inserted {
                        continue;
                    }
                    self.session_restore(&mut rows.1, staged, (table, row_id), field, cell)?;
                    self.driver.keys(&mut |keys| {
                        keys.session_cell_delete(&identity, table, row_id, field)?;
                        if field == ROW {
                            keys.session_unfiled_release(
                                &identity,
                                table,
                                row_id,
                                (cell.did, cell.order.author),
                            )?;
                        }
                        Ok(())
                    })?;
                }
            }
            drop(identity);
            let commit = self.session_commit(rows)?;
            self.fields_woken(&mut woken)?;
            Ok((commit.or_else(|| woken.commits.pop()), woken.held))
        })
    }

    /// docs/spec/sync/peers.yaml, Released: the author's signature of the verdict that named its
    /// record `counter` rejected, which this member decided before without it.
    pub(super) fn session_vouch(
        &self,
        author: u32,
        counter: Turn,
        vouch: &Signature,
    ) -> Result<(), StorageError> {
        self.atomic(|| {
            let identity = self.identity_key.read();
            self.driver
                .keys(&mut |keys| keys.session_reject(&identity, author, counter, Some(vouch)))
        })
    }

    /// This member's own `frame`, rejected: each row it wrote shows the deployment's last answer,
    /// over which every other member's cell stands again, its base that answer, and the frame's
    /// own cells go.
    fn session_reverted(&self, frame: &Frame) -> Result<Option<CommitResult>, StorageError> {
        let identity = self.identity_key.read();
        let own = |rank: &Rank| (rank.author, rank.turn) == (frame.author, frame.turn());
        let mut rows = Rows::default();
        for (table, row_id) in distinct_rows(&frame.images) {
            let cells = self
                .driver
                .keys(&mut |keys| keys.session_row_cells(&identity, table, row_id))?;
            let staged = self.session_staged(&mut rows.0, table, row_id)?;
            for (field, cell) in cells {
                let previous = (cell.did, cell.order.author);
                let kept = if field == ROW {
                    match cell.kept(&|rank| !own(rank)) {
                        Some(cell) if cell.did == Did::Deleted && staged.present => {
                            let base = Base::Held(Value::Object(staged.fields.clone()));
                            let created = staged.created;
                            staged.present = false;
                            staged.changed = true;
                            Some(Cell {
                                base,
                                created,
                                ..cell
                            })
                        }
                        Some(cell) if cell.did == Did::Inserted && !staged.present => {
                            staged.present = true;
                            staged.created = cell.created;
                            staged.changed = true;
                            let mut fields = Object::new();
                            self.session_take_row(
                                &mut rows.1,
                                cell.order,
                                (table, row_id),
                                &mut fields,
                            )?;
                            staged.fields = fields;
                            Some(cell)
                        }
                        kept => kept,
                    }
                } else if own(&cell.order) {
                    None
                } else if staged.present {
                    let base = match cell.base {
                        Base::Inserted => Base::Inserted,
                        _ => staged
                            .fields
                            .get(&field)
                            .cloned()
                            .map_or(Base::Absent, Base::Held),
                    };
                    self.session_take(
                        &mut rows.1,
                        cell.order,
                        (table, row_id),
                        &field,
                        &mut staged.fields,
                    )?;
                    staged.changed = true;
                    Some(Cell { base, ..cell })
                } else {
                    Some(cell)
                };
                self.driver.keys(&mut |keys| {
                    if field == ROW && kept.as_ref().is_none_or(|kept| kept.did != Did::Inserted) {
                        keys.session_unfiled_release(&identity, table, row_id, previous)?;
                    }
                    match &kept {
                        Some(kept) => {
                            keys.session_cell_write(&identity, table, row_id, &field, kept)
                        }
                        None => keys.session_cell_delete(&identity, table, row_id, &field),
                    }
                })?;
            }
        }
        self.session_commit(rows)
    }

    /// Takes into `fields` every field the frame `rank` names wrote to the row.
    fn session_take_row(
        &self,
        frames: &mut Frames,
        rank: Rank,
        (table, id): (&str, &str),
        fields: &mut Object,
    ) -> Result<(), StorageError> {
        let Some(indexed) = self.session_indexed(frames, rank)? else {
            return Ok(());
        };
        for (value, _) in indexed.images(table, id) {
            #[cfg(feature = "counters")]
            crate::COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Some(object) = value.as_object() {
                for (name, value) in object.entries() {
                    fields.insert(&**name, value.clone());
                }
            }
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Placed: the deployment's answer to a resolve named the hosted id
    /// the replay of another member's record gave each row it inserted, `(table, minted, hosted)`;
    /// a link's verdict never files one (docs/spec/sync/pages.yaml, Echo). A row this member placed
    /// under the minted id is filed as that pair, so the row's answer lands on it; where the answer
    /// landed first, under the hosted id, the placed row goes and the answer's stands, its cell
    /// kept as adopted so the author's later writes to the minted id place nothing.
    pub(super) fn session_adopt(
        &self,
        inserts: &[(String, String, String)],
    ) -> Result<Option<CommitResult>, StorageError> {
        self.atomic(|| {
            let Some(head) = self.session_head()? else {
                return Ok(None);
            };
            let identity = self.identity_key.read();
            let now = self.store().clock.lock().reading.now_ms();
            let mut rows = Rows::default();
            for (table, minted, hosted) in inserts {
                let cell = self
                    .driver
                    .keys(&mut |keys| keys.session_cell(&identity, table, minted, ROW))?;
                let Some(cell) =
                    cell.filter(|cell| cell.did == Did::Inserted && cell.order.author != head.me)
                else {
                    continue;
                };
                match self.id_hosted(table, hosted)? {
                    Some(mapping) if mapping.local_id == *minted => self
                        .driver
                        .keys(&mut |keys| keys.session_unfiled_delete(&identity, table, minted))?,
                    Some(_) => {
                        let staged = self.session_staged(&mut rows.0, table, minted)?;
                        staged.present = false;
                        staged.changed = true;
                        let adopted = Cell {
                            did: Did::Adopted,
                            base: Base::Inserted,
                            deletes: Vec::new(),
                            ..cell
                        };
                        self.driver.keys(&mut |keys| {
                            for (field, _) in keys.session_row_cells(&identity, table, minted)? {
                                keys.session_cell_delete(&identity, table, minted, &field)?;
                            }
                            keys.session_unfiled_delete(&identity, table, minted)?;
                            keys.session_cell_write(&identity, table, minted, ROW, &adopted)
                        })?;
                    }
                    None => {
                        self.id_write(&IdMap {
                            table: table.clone(),
                            local_id: minted.clone(),
                            mapping: IdMappingContent::Mapped {
                                convex_id: hosted.clone(),
                            },
                            created_time: now,
                            updated_time: now,
                        })?;
                        self.driver.keys(&mut |keys| {
                            keys.session_unfiled_delete(&identity, table, minted)
                        })?;
                    }
                }
            }
            self.session_commit(rows)
        })
    }

    /// docs/spec/sync/pages.yaml, Echo: of `inserts`, `(table, minted)`, the rows another member
    /// inserted that this member placed and no pair files yet, which only the deployment's answer
    /// to a resolve may file.
    pub(super) fn session_unfiled(
        &self,
        inserts: &[(String, String)],
    ) -> Result<Vec<(String, String)>, StorageError> {
        let Some(head) = self.session_head()? else {
            return Ok(Vec::new());
        };
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let mut unfiled = Vec::new();
            for (table, minted) in inserts {
                let placed = keys
                    .session_cell(&identity, table, minted, ROW)?
                    .is_some_and(|cell| cell.did == Did::Inserted && cell.order.author != head.me);
                if placed && !Self::filed(keys, &identity, table, minted)? {
                    unfiled.push((table.clone(), minted.clone()));
                }
            }
            Ok(unfiled)
        })
    }

    /// docs/spec/sync/pages.yaml, Echo: the rows of `table` another member inserted that this
    /// member placed and no pair files yet, `(table, minted)`.
    pub(super) fn session_unfiled_in(
        &self,
        table: &str,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            Ok(keys
                .session_unfiled_rows(&identity, table)?
                .into_iter()
                .map(|minted| (table.to_owned(), minted))
                .collect())
        })
    }

    fn filed(
        keys: &mut crate::keyspace::Keys<'_>,
        identity: &str,
        table: &str,
        minted: &str,
    ) -> Result<bool, StorageError> {
        Ok(keys
            .id_mapping_read(identity, table, minted)?
            .is_some_and(|mapping| matches!(mapping.mapping, IdMappingContent::Mapped { .. })))
    }

    /// docs/spec/sync/peers.yaml, Released: the verdict this member holds of `frame`'s record:
    /// rejected where a verdict named it so here, with its author's signature where held, else the
    /// hosted id of each row its run inserted where this member maps every one; none otherwise.
    /// One rule for every verdict an end sends of a record it did not just hear.
    pub(super) fn session_verdict(&self, frame: &Frame) -> Result<Option<Decided>, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            if let Some(rejected) = keys.session_rejected(&identity, frame.author, frame.turn())? {
                return Ok(Some(rejected));
            }
            if frame.inserts.is_empty() {
                return Ok(None);
            }
            let mut inserts = Vec::with_capacity(frame.inserts.len());
            for insert in &frame.inserts {
                let mapped = keys
                    .id_mapping_read(&identity, &insert.table, &insert.local_id)?
                    .and_then(|mapping| match mapping.mapping {
                        IdMappingContent::Mapped { convex_id } => Some(convex_id),
                        _ => None,
                    });
                let Some(hosted) = mapped else {
                    return Ok(None);
                };
                inserts.push((insert.table.clone(), insert.local_id.clone(), hosted));
            }
            Ok(Some(Decided::Inserted(inserts)))
        })
    }

    /// docs/spec/sync/peers.yaml, Released: the records of other members whose cells this member
    /// still shows with no verdict, each once: what it asks its links' verdicts of as a link
    /// opens. One walk of the cells, which hold only what no answer has released; a record a row
    /// of which a verdict mapped is decided.
    pub(super) fn session_undecided(&self) -> Result<Vec<(u32, Turn)>, StorageError> {
        let Some(head) = self.session_head()? else {
            return Ok(Vec::new());
        };
        let identity = self.identity_key.read();
        let mut undecided = Vec::new();
        let mut decided = BTreeSet::new();
        self.driver.keys(&mut |keys| {
            for (table, row, _, cell) in keys.session_cells(&identity)? {
                if cell.did == Did::Adopted
                    || cell.order.author == head.me
                    || cell.order.author == Rank::UNASSIGNED
                {
                    continue;
                }
                let adopted = cell.did == Did::Inserted
                    && keys
                        .id_mapping_read(&identity, &table, &row)?
                        .is_some_and(|mapping| {
                            matches!(mapping.mapping, IdMappingContent::Mapped { .. })
                        });
                let record = (cell.order.author, cell.order.turn);
                if adopted {
                    decided.insert(record);
                } else {
                    undecided.push(record);
                }
            }
            Ok(())
        })?;
        undecided.retain(|record| !decided.contains(record));
        undecided.sort_unstable();
        undecided.dedup();
        Ok(undecided)
    }

    #[cfg(feature = "counters")]
    pub(super) fn session_waiting(&self) -> Result<(usize, u64), StorageError> {
        let identity = self.identity_key.read();
        let waiting = self
            .driver
            .keys(&mut |keys| keys.session_waiting(&identity))?;
        Ok((
            waiting,
            self.store()
                .woken
                .load(std::sync::atomic::Ordering::Relaxed),
        ))
    }

    /// docs/spec/sync/peers.yaml, Closed: drops every other member's cell, leaving each row as the
    /// deployment last answered it and this member's own writes as they stand, and ends the
    /// session; the store keeps its clock (Stamp).
    pub(super) fn session_close(&self) -> Result<Option<CommitResult>, StorageError> {
        self.atomic(|| {
            let Some(head) = self.session_head()? else {
                return Ok(None);
            };
            let identity = self.identity_key.read();
            let cells = self
                .driver
                .keys(&mut |keys| keys.session_cells(&identity))?;
            let mut rows = Rows::default();
            for (table, id, field, cell) in &cells {
                if cell.order.author == head.me {
                    continue;
                }
                let staged = self.session_staged(&mut rows.0, table, id)?;
                self.session_restore(&mut rows.1, staged, (table, id), field, cell)?;
            }
            let mut frames = Vec::new();
            for (author, _) in self.session_vector()? {
                if author != head.me {
                    frames.extend(
                        self.session_frames(author, Turn::default())?
                            .into_iter()
                            .map(|(frame, _)| frame)
                            .filter(|frame| !frame.fields.is_empty()),
                    );
                }
            }
            self.driver
                .keys(&mut |keys| keys.session_clear(&identity))?;
            let clock = self.session_clock()?;
            self.session_clock_write(Clock {
                member: Member::Closed,
                ..clock
            })?;
            let commit = self.session_commit(rows)?;
            self.fields_closed(&frames)?;
            Ok(commit)
        })
        .inspect(|_| self.store().peers.write(Peers::Closed))
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment answered `row` for the row `id` of
    /// `table`, which a page writes in this commit. A cell whose value the answer carries is
    /// released; one it does not carry stays over the answer, which becomes its base; a deleted
    /// row stays deleted while the answer carries it and a delete of another member's names it,
    /// answered `true`: the page maps the row and writes no document of it, as a pending write
    /// stands over its row; this member's own cells are released, its record answered.
    pub(super) fn session_landed(
        &self,
        table: &str,
        id: &str,
        row: &mut Option<value::Shared>,
    ) -> Result<bool, StorageError> {
        let Some(head) = self.session_head()? else {
            return Ok(false);
        };
        let identity = self.identity_key.read();
        let cells = self
            .driver
            .keys(&mut |keys| keys.session_row_cells(&identity, table, id))?;
        if cells.is_empty() {
            return Ok(false);
        }
        let runtime = self.store().runtime(table)?;
        let mut overlaid = false;
        let mut frames = Frames::default();
        let shown = match self.documents(&runtime, |documents| documents.read(id))? {
            Some(doc) => Some(runtime.layout.data.decode(doc.data())?),
            None => None,
        };
        let answered_field = |field: &str| -> Result<Option<Value>, StorageError> {
            let Some(row) = row.as_ref() else {
                return Ok(None);
            };
            value::Entries::new(row.bytes())
                .map_err(crate::data::refused)?
                .find(|(name, _)| *name == field)
                .map(|(_, held)| Value::decode(held))
                .transpose()
                .map_err(crate::data::refused)
        };
        let mut edits = Vec::new();
        for (field, cell) in &cells {
            let previous = (cell.did, cell.order.author);
            let kept = if field == ROW {
                match (cell.did, row.as_ref()) {
                    (Did::Deleted, Some(answered)) => {
                        cell.kept(&|rank| rank.author != head.me).map(|mut kept| {
                            let mut base = answered.value().ok().and_then(|base| match base {
                                Value::Object(base) => Some(base),
                                _ => None,
                            });
                            if let Some(Value::Float64(created)) =
                                base.as_mut().and_then(|base| base.remove("_creationTime"))
                            {
                                kept.created = created;
                            }
                            kept.base = Base::Held(Value::Object(base.unwrap_or_default()));
                            kept
                        })
                    }
                    _ => None,
                }
            } else if cell.order.author == head.me {
                None
            } else if row.is_some() {
                let placed = if let Some(shown) = &shown {
                    shown.get(field).cloned()
                } else {
                    let mut placed = Object::new();
                    self.session_take(&mut frames, cell.order, (table, id), field, &mut placed)?;
                    placed.remove(field)
                };
                let answered = answered_field(field)?;
                if placed == answered {
                    None
                } else {
                    let base = answered.map_or(Base::Absent, Base::Held);
                    edits.push((field.as_str(), placed));
                    Some(Cell {
                        base,
                        ..cell.clone()
                    })
                }
            } else {
                None
            };
            overlaid |= kept.as_ref().is_some_and(|kept| kept.did == Did::Deleted);
            self.driver.keys(&mut |keys| {
                if field == ROW && kept.as_ref().is_none_or(|kept| kept.did != Did::Inserted) {
                    keys.session_unfiled_release(&identity, table, id, previous)?;
                }
                match &kept {
                    Some(kept) => keys.session_cell_write(&identity, table, id, field, kept),
                    None => keys.session_cell_delete(&identity, table, id, field),
                }
            })?;
        }
        if let Some(answered) = row.as_ref()
            && let Some(patched) = crate::data::put_paths(answered, edits)?
        {
            *row = Some(patched);
        }
        Ok(overlaid)
    }

    /// Whether a session's delete stands over the row `table` and `id` name, which the member
    /// then holds no document of though the deployment's pages carry it.
    pub(super) fn session_deleted(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        if self.session_member()?.is_none() {
            return Ok(false);
        }
        let identity = self.identity_key.read();
        let cell = self
            .driver
            .keys(&mut |keys| keys.session_cell(&identity, table, id, ROW))?;
        Ok(cell.is_some_and(|cell| cell.did == Did::Deleted))
    }
}

/// The rows `frame` writes, plain or field-log, each once, in the order it first names them.
fn touched(frame: &Frame) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = Vec::new();
    let images = frame.images.iter().map(Image::row);
    let fields = frame
        .fields
        .iter()
        .map(|field| (field.table.as_str(), field.row_id.as_str()));
    for (table, row) in images.chain(fields) {
        if !rows.iter().any(|(named, id)| named == table && id == row) {
            rows.push((table.to_owned(), row.to_owned()));
        }
    }
    rows
}

/// The rows `images` write or delete, each once, in the order they first appear.
fn distinct_rows(images: &[Image]) -> impl Iterator<Item = (&str, &str)> {
    let mut seen = BTreeSet::new();
    images
        .iter()
        .map(Image::row)
        .filter(move |row| seen.insert(*row))
}
