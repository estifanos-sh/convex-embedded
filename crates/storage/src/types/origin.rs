//! The payload of each originated record, in the store's record codec: one fixed column order per
//! kind. A migration reads them back to rebuild a generation, so a decoder refuses anything but the
//! exact bytes its encoder writes.
use super::{OriginKind, RowHead};
use crate::error::StorageError;
use crate::keyspace::record::{Record, Values};

/// The identity a store partition is bound to: its key, the Convex user identity it was
/// authenticated with, held as the deployment sent it, and the user its Convex Auth session
/// belongs to, when it is one (docs/spec/sync/auth/partitions.yaml, Principal).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct IdentityState {
    pub identity_key: String,
    pub identity: Option<value::Value>,
    pub user: Option<String>,
}

impl IdentityState {
    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(&self.identity_key)
            .opt_value(self.identity.as_ref())
            .opt_text(self.user.as_deref())
            .into_bytes()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let state = Self {
            identity_key: values.text()?,
            identity: values.opt_value()?,
            user: values.opt_text()?,
        };
        values.end()?;
        Ok(state)
    }
}

/// docs/spec/sync/peers.yaml, Released: how a room's render left a row a write stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rowed {
    Shown,
    Deleted,
    Withheld,
}

/// docs/spec/sync/peers.yaml, Released: what a room's render left on a row: how it left it while a
/// write stands (`rowed`), and whether the row's answer landed since the device was last offline
/// (`switched`), so it shows this device's own writes alone over that answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Residue {
    pub rowed: Option<Rowed>,
    pub switched: bool,
}

impl Residue {
    /// Whether a render left anything on the row, which then keeps its record.
    pub(crate) const fn stands(self) -> bool {
        self.rowed.is_some() || self.switched
    }

    const fn byte(self) -> i64 {
        let rowed = match self.rowed {
            None => 0,
            Some(Rowed::Shown) => 1,
            Some(Rowed::Deleted) => 2,
            Some(Rowed::Withheld) => 3,
        };
        rowed | if self.switched { 4 } else { 0 }
    }

    fn decode(byte: i64) -> Result<Self, StorageError> {
        let rowed = match byte & 3 {
            0 => None,
            1 => Some(Rowed::Shown),
            2 => Some(Rowed::Deleted),
            _ => Some(Rowed::Withheld),
        };
        if byte & !7 != 0 {
            return Err(unframed());
        }
        Ok(Self {
            rowed,
            switched: byte & 4 != 0,
        })
    }
}

/// docs/spec/sync/peers.yaml, Ranked
pub(crate) type Units = Vec<(String, Vec<u8>)>;

fn units_write(record: Record, units: &Units) -> Record {
    units
        .iter()
        .fold(record.count(units.len()), |record, (unit, entry)| {
            record.text(unit).bytes(entry)
        })
}

fn units_read(values: &mut Values<'_>) -> Result<Units, StorageError> {
    let count = values.count()?;
    let mut units = Vec::with_capacity(count);
    for _ in 0..count {
        units.push((values.text()?, values.bytes()?.to_vec()));
    }
    Ok(units)
}

/// One originated record's payload, by kind.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Origin {
    /// A queued push, kept as its binary record.
    PushEnvelope(Vec<u8>),
    /// A candidate queue policy's lowest rejected commit for one identity.
    Threshold(i64),
    /// A candidate queue policy's mark on a record its rejected queue depends on.
    Marker,
    /// A row's head and the row the server last accepted, kept while a pending local write
    /// stands on the row, an applied one waits for its release or a room's render stands on it:
    /// `row` as a page or settlement last answered it, `applied` the row with the plain fields of
    /// the writes applied since that their answers did not carry (docs/spec/sync/pages.yaml,
    /// Rejected), and how a room's render left the row (`standing`,
    /// docs/spec/sync/peers.yaml, Released). A row a render stands on that keeps no landed copy
    /// (another account's insert, or a row whose copy went) has no head.
    RemoteProjection {
        head: Option<RowHead>,
        row: Option<value::Value>,
        applied: Option<value::Value>,
        standing: Residue,
        units: Units,
    },
    /// A row's queued base image.
    QueuedBase(value::Value),
    /// A partition's queued runtimes, by the place a push names.
    QueuedRuntimes(Vec<crate::push::Runtime>),
    /// The worker whose page made a queued push.
    PushAuthor(String),
    /// The rows a queued push's run read, by table and the row's id in the store.
    PushReads(Vec<(String, String)>),
    /// The room frames a queued push carries.
    PushFrames(Vec<crate::room::Pushed>),
    /// What a queued push's run wrote.
    PushWritten(super::Writes),
    /// The sealed fields a queued push's run sealed again.
    PushSwaps(Vec<super::Swap>),
}

impl Origin {
    pub(crate) const fn kind(&self) -> OriginKind {
        match self {
            Self::PushEnvelope(_) => OriginKind::PushEnvelope,
            Self::Threshold(_) | Self::Marker => OriginKind::CandidatePolicy,
            Self::RemoteProjection { .. } => OriginKind::RemoteProjection,
            Self::QueuedBase(_) => OriginKind::QueuedBase,
            Self::QueuedRuntimes(_) => OriginKind::QueuedRuntimes,
            Self::PushAuthor(_) => OriginKind::PushAuthor,
            Self::PushReads(_) => OriginKind::PushReads,
            Self::PushFrames(_) => OriginKind::PushFrames,
            Self::PushWritten(_) => OriginKind::PushWritten,
            Self::PushSwaps(_) => OriginKind::PushSwaps,
        }
    }

    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
        match self {
            Self::RemoteProjection {
                head: Some(head),
                row,
                applied,
                standing,
                units,
            } => Self::projection_payload(head, row.as_ref(), applied.as_ref(), *standing, units),
            Self::RemoteProjection {
                head: None,
                standing,
                units,
                ..
            } => Self::projection_unheaded(*standing, units),
            columns => columns.columns(Record::default()).into_bytes(),
        }
    }

    /// Its payload written after `record`'s columns, so a store write encodes it where the
    /// transaction stages it.
    #[must_use]
    pub(crate) fn columns(&self, record: Record) -> Record {
        match self {
            Self::PushEnvelope(envelope) => record.bytes(envelope),
            Self::Threshold(commit_seq) => record.flag(true).int(*commit_seq),
            Self::Marker => record.flag(false),
            Self::QueuedBase(image) => record.value(image),
            Self::PushAuthor(worker) => record.text(worker),
            Self::PushWritten(written) => record.bytes(&written.encode()),
            Self::PushSwaps(swaps) => {
                swaps
                    .iter()
                    .fold(record.count(swaps.len()), |record, swap| {
                        record
                            .text(&swap.table)
                            .text(&swap.row)
                            .text(&swap.field)
                            .bytes(&swap.digest)
                            .bytes(&swap.envelope)
                    })
            }
            Self::PushReads(rows) => rows
                .iter()
                .fold(record.count(rows.len()), |record, (table, id)| {
                    record.text(table).text(id)
                }),
            Self::PushFrames(frames) => {
                frames
                    .iter()
                    .fold(record.count(frames.len()), |record, frame| {
                        let record = record
                            .text(&frame.room)
                            .bytes(&frame.header)
                            .bytes(&frame.signature)
                            .count(frame.arrivals.len());
                        let record = frame
                            .arrivals
                            .iter()
                            .fold(record, |record, (table, row)| record.text(table).text(row))
                            .count(frame.claims.len());
                        frame.claims.iter().fold(record, |record, claim| {
                            let record = record
                                .bytes(&claim.writer)
                                .int(i64::try_from(claim.counter).unwrap_or(i64::MAX))
                                .bytes(&claim.header)
                                .bytes(&claim.signature)
                                .count(claim.cells.len());
                            claim
                                .cells
                                .iter()
                                .fold(record, |record, (table, row, field)| {
                                    record.text(table).text(row).text(field)
                                })
                        })
                    })
            }
            Self::QueuedRuntimes(runtimes) => {
                runtimes
                    .iter()
                    .fold(record.count(runtimes.len()), |record, runtime| {
                        record
                            .text(&runtime.schema_hash)
                            .text(&runtime.module_graph_hash)
                            .text(&runtime.contract_id)
                    })
            }
            Self::RemoteProjection { .. } => record.raw(&self.encode()),
        }
    }

    /// The payload of a row's projection record, written from the head and row as they are.
    #[must_use]
    pub(crate) fn projection_payload(
        head: &RowHead,
        row: Option<&value::Value>,
        applied: Option<&value::Value>,
        standing: Residue,
        units: &Units,
    ) -> Vec<u8> {
        Self::projection_record(
            head,
            |record| record.opt_value(row),
            applied,
            standing,
            units,
        )
    }

    /// [`Self::projection_payload`] of a row already encoded as the value encoding writes it.
    #[must_use]
    pub(crate) fn projection_payload_encoded(
        head: &RowHead,
        row: Option<&[u8]>,
        standing: Residue,
        units: &Units,
    ) -> Vec<u8> {
        Self::projection_record(
            head,
            |record| match row {
                Some(row) => record.flag(true).bytes(row),
                None => record.flag(false),
            },
            None,
            standing,
            units,
        )
    }

    /// The payload of a projection record that keeps no landed copy, only what a render left.
    #[must_use]
    pub(crate) fn projection_unheaded(standing: Residue, units: &Units) -> Vec<u8> {
        units_write(Record::default().int(standing.byte()).flag(false), units).into_bytes()
    }

    fn projection_record(
        head: &RowHead,
        row: impl Fn(Record) -> Record,
        applied: Option<&value::Value>,
        standing: Residue,
        units: &Units,
    ) -> Vec<u8> {
        let write = |record: Record| {
            let record = row(record
                .int(standing.byte())
                .flag(true)
                .text(&head.table)
                .text(&head.local_document_id)
                .text(&head.current_rev_id)
                .packed(&head.server_document_id)
                .flag(head.held)
                .opt_packed(head.server_base.as_deref()))
            .int(head.logical_clock)
            .int(head.updated_time)
            .opt_value(applied);
            units_write(record, units)
        };
        write(Record::with_capacity(write(Record::measure()).size())).into_bytes()
    }

    /// The payload a record of `kind` holds.
    pub(crate) fn decode(kind: i64, bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let origin = match OriginKind::decode(kind)? {
            OriginKind::PushEnvelope => Self::PushEnvelope(values.bytes()?.to_vec()),
            OriginKind::CandidatePolicy => {
                if values.flag()? {
                    Self::Threshold(values.int()?)
                } else {
                    Self::Marker
                }
            }
            OriginKind::RemoteProjection => Self::projection(&mut values)?,
            OriginKind::QueuedBase => Self::QueuedBase(values.value()?),
            OriginKind::QueuedRuntimes => {
                let count = values.count()?;
                let mut runtimes = Vec::with_capacity(count.min(values.remaining()));
                for _ in 0..count {
                    runtimes.push(crate::push::Runtime {
                        schema_hash: values.text()?,
                        module_graph_hash: values.text()?,
                        contract_id: values.text()?,
                    });
                }
                Self::QueuedRuntimes(runtimes)
            }
            OriginKind::PushAuthor => Self::PushAuthor(values.text()?),
            OriginKind::PushWritten => {
                Self::PushWritten(super::Writes::decode(values.bytes()?).map_err(|_| unwritten())?)
            }
            OriginKind::PushSwaps => {
                let count = values.count()?;
                let mut swaps = Vec::with_capacity(count.min(values.remaining()));
                for _ in 0..count {
                    swaps.push(super::Swap {
                        table: values.text()?,
                        row: values.text()?,
                        field: values.text()?,
                        digest: <[u8; 32]>::try_from(values.bytes()?).map_err(|_| unframed())?,
                        envelope: values.bytes()?.to_vec(),
                    });
                }
                Self::PushSwaps(swaps)
            }
            OriginKind::PushReads => {
                let count = values.count()?;
                let mut rows = Vec::with_capacity(count.min(values.remaining()));
                for _ in 0..count {
                    rows.push((values.text()?, values.text()?));
                }
                Self::PushReads(rows)
            }
            OriginKind::PushFrames => {
                let count = values.count()?;
                let mut frames = Vec::with_capacity(count.min(values.remaining()));
                for _ in 0..count {
                    let room = values.text()?;
                    let header = values.bytes()?.to_vec();
                    let signature =
                        <[u8; 64]>::try_from(values.bytes()?).map_err(|_| unframed())?;
                    let arrived = values.count()?;
                    let mut arrivals = Vec::with_capacity(arrived.min(values.remaining()));
                    for _ in 0..arrived {
                        arrivals.push((values.text()?, values.text()?));
                    }
                    let claimed = values.count()?;
                    let mut claims = Vec::with_capacity(claimed.min(values.remaining()));
                    for _ in 0..claimed {
                        let writer =
                            <[u8; 17]>::try_from(values.bytes()?).map_err(|_| unframed())?;
                        let counter = u64::try_from(values.int()?).map_err(|_| unframed())?;
                        let header = values.bytes()?.to_vec();
                        let signature =
                            <[u8; 64]>::try_from(values.bytes()?).map_err(|_| unframed())?;
                        let cells = values.count()?;
                        let mut named = Vec::with_capacity(cells.min(values.remaining()));
                        for _ in 0..cells {
                            named.push((values.text()?, values.text()?, values.text()?));
                        }
                        claims.push(crate::room::Claimed {
                            writer,
                            counter,
                            header,
                            signature,
                            cells: named,
                        });
                    }
                    frames.push(crate::room::Pushed {
                        room,
                        header,
                        signature,
                        claims,
                        arrivals,
                    });
                }
                Self::PushFrames(frames)
            }
        };
        values.end()?;
        Ok(origin)
    }

    fn projection(values: &mut Values<'_>) -> Result<Self, StorageError> {
        let standing = Residue::decode(values.int()?)?;
        if !values.flag()? {
            return Ok(Self::RemoteProjection {
                head: None,
                row: None,
                applied: None,
                standing,
                units: units_read(values)?,
            });
        }
        let table = values.text()?;
        let local_document_id = values.text()?;
        let current_rev_id = values.text()?;
        let server_document_id = values.packed()?;
        let held = values.flag()?;
        let server_base = values.opt_packed()?;
        let row = values.opt_value()?;
        let logical_clock = values.int()?;
        let updated_time = values.int()?;
        Ok(Self::RemoteProjection {
            head: Some(RowHead {
                table,
                local_document_id,
                current_rev_id,
                server_document_id,
                held,
                server_base,
                logical_clock,
                updated_time,
            }),
            row,
            applied: values.opt_value()?,
            standing,
            units: units_read(values)?,
        })
    }
}

/// Why a migration set one originated record aside. A quarantined record keeps the payload it
/// held; a discarded one keeps only why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OriginDisposition {
    pub migration_id: String,
    pub reason: String,
    pub prior_payload: Option<Vec<u8>>,
}

impl OriginDisposition {
    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(&self.migration_id)
            .text(&self.reason)
            .opt_bytes(self.prior_payload.as_deref())
            .into_bytes()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let disposition = Self {
            migration_id: values.text()?,
            reason: values.text()?,
            prior_payload: values.opt_bytes()?.map(<[u8]>::to_vec),
        };
        values.end()?;
        Ok(disposition)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unwritten() -> StorageError {
    StorageError::IncompatibleStore("a queued push's write set does not decode".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unframed() -> StorageError {
    StorageError::IncompatibleStore("a queued push's room frame holds a partial key".to_owned())
}
