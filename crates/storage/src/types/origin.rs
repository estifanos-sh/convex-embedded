//! docs/spec/storage/layout.md, `OriginPayloads`

use super::{Birth, OriginKind, RowHead};
use crate::error::StorageError;
use crate::keyspace::record::{Record, Values};
use crate::room::Whose;

/// docs/spec/sync/auth/partitions.yaml, Principal
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct IdentityState {
    pub identity_key: String,
    pub identity: Option<value::Value>,
    pub user: Option<String>,
}

impl IdentityState {
    /// docs/spec/storage/outbox.md, Parked, Refused
    pub(crate) fn account(&self) -> Option<(String, String)> {
        let identity = self.identity.as_ref()?;
        let claim = |name| Some(identity.get(name)?.as_str()?.to_owned());
        Some((claim("issuer")?, claim("subject")?))
    }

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

/// docs/spec/sync/peers.yaml, Overlaid
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rowed {
    Shown(Whose),
    Deleted(Whose),
    Withheld,
}

/// docs/spec/sync/peers.yaml, Overlaid
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Residue {
    pub rowed: Option<Rowed>,
    pub switched: bool,
}

impl Residue {
    pub(crate) const fn stands(self) -> bool {
        self.rowed.is_some() || self.switched
    }

    /// docs/spec/sync/peers.yaml, Waited
    pub(crate) const fn foreign(self) -> bool {
        !self.switched
            && matches!(
                self.rowed,
                Some(Rowed::Shown(Whose::Foreign) | Rowed::Deleted(Whose::Foreign))
            )
    }

    const fn byte(self) -> i64 {
        let rowed = match self.rowed {
            None => 0,
            Some(Rowed::Shown(Whose::Own)) => 1,
            Some(Rowed::Shown(Whose::Foreign)) => 2,
            Some(Rowed::Deleted(Whose::Own)) => 3,
            Some(Rowed::Deleted(Whose::Foreign)) => 4,
            Some(Rowed::Withheld) => 5,
        };
        rowed | if self.switched { 8 } else { 0 }
    }

    /// docs/spec/storage/layout.md, `OriginPayloads`
    pub(crate) fn leading(projection: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(projection);
        let standing = Self::decode(values.int()?)?;
        #[cfg(feature = "counters")]
        crate::PROJECTED.fetch_add(
            (projection.len() - values.remaining()) as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        Ok(standing)
    }

    fn decode(byte: i64) -> Result<Self, StorageError> {
        let rowed = match byte & !8 {
            0 => None,
            1 => Some(Rowed::Shown(Whose::Own)),
            2 => Some(Rowed::Shown(Whose::Foreign)),
            3 => Some(Rowed::Deleted(Whose::Own)),
            4 => Some(Rowed::Deleted(Whose::Foreign)),
            5 => Some(Rowed::Withheld),
            _ => return Err(unframed()),
        };
        Ok(Self {
            rowed,
            switched: byte & 8 != 0,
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

fn pushed_rows(values: &mut Values<'_>) -> Result<Vec<(String, String)>, StorageError> {
    let count = values.count()?;
    let mut rows = Vec::with_capacity(count.min(values.remaining()));
    for _ in 0..count {
        rows.push((values.text()?, values.text()?));
    }
    Ok(rows)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Origin {
    PushEnvelope(Vec<u8>),
    Threshold(i64),
    Marker,
    /// docs/spec/sync/pages.yaml, Rejected; docs/spec/sync/peers.yaml, Overlaid
    RemoteProjection {
        head: Option<RowHead>,
        row: Option<value::Value>,
        applied: Option<value::Value>,
        standing: Residue,
        units: Units,
    },
    QueuedBase(value::Value),
    /// docs/spec/mutations/revisions.yaml, Archive;
    /// docs/spec/sync/pages.yaml, Dropped
    Removed {
        landed: Option<value::Value>,
        deleted: bool,
    },
    /// docs/spec/sync/peers.yaml, Unmade
    Unmade,
    QueuedRuntimes(Vec<crate::push::Runtime>),
    PushAuthor(String),
    PushReads(Vec<(String, String)>),
    /// docs/spec/sync/peers.yaml, Waited
    PushShown(Vec<(String, String)>),
    PushFrames(Vec<crate::room::Pushed>),
    /// docs/spec/sync/peers.yaml, Headed
    PushRooms(Vec<String>),
    PushWritten(super::Writes),
    PushSealed(Vec<super::SealedImage>),
    /// docs/spec/mutations/online.yaml, Offline
    PushForwarded(super::Forwarded),
    /// docs/spec/mutations/scheduler.yaml, Allocated
    PushAllocated(Vec<super::ScheduledJob>),
    /// docs/spec/storage/outbox.md, Seals
    PushSeals(crate::outbox::Seals),
    /// docs/spec/storage/outbox.md, Parked, Crossed
    PushLaid(crate::Waited),
    /// docs/spec/storage/outbox.md, Rejected
    PushReplayed(crate::Quotes),
}

impl Origin {
    pub(crate) const fn kind(&self) -> OriginKind {
        match self {
            Self::PushEnvelope(_) => OriginKind::PushEnvelope,
            Self::Threshold(_) | Self::Marker => OriginKind::CandidatePolicy,
            Self::RemoteProjection { .. } => OriginKind::RemoteProjection,
            Self::QueuedBase(_) => OriginKind::QueuedBase,
            Self::Removed { .. } | Self::Unmade => OriginKind::RemovedBase,
            Self::QueuedRuntimes(_) => OriginKind::QueuedRuntimes,
            Self::PushAuthor(_) => OriginKind::PushAuthor,
            Self::PushReads(_) => OriginKind::PushReads,
            Self::PushShown(_) => OriginKind::PushShown,
            Self::PushFrames(_) => OriginKind::PushFrames,
            Self::PushRooms(_) => OriginKind::PushRooms,
            Self::PushWritten(_) => OriginKind::PushWritten,
            Self::PushSealed(_) => OriginKind::PushSealed,
            Self::PushForwarded(_) => OriginKind::PushForwarded,
            Self::PushAllocated(_) => OriginKind::PushAllocated,
            Self::PushSeals(_) => OriginKind::PushSeals,
            Self::PushLaid(_) => OriginKind::PushLaid,
            Self::PushReplayed(_) => OriginKind::PushReplayed,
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
                row,
                standing,
                units,
                ..
            } => Self::projection_unheaded(row.as_ref(), *standing, units),
            columns => columns.columns(Record::default()).into_bytes(),
        }
    }

    #[must_use]
    pub(crate) fn columns(&self, record: Record) -> Record {
        match self {
            Self::PushEnvelope(envelope) => record.bytes(envelope),
            Self::Threshold(commit_seq) => record.flag(true).int(*commit_seq),
            Self::Marker | Self::Unmade => record.flag(false),
            Self::QueuedBase(image) => record.value(image),
            Self::Removed { landed, deleted } => {
                (record.flag(true).flag(*deleted)).opt_value(landed.as_ref())
            }
            Self::PushAuthor(worker) => record.text(worker),
            Self::PushForwarded(forwarded) => record.int(forwarded.barrier),
            Self::PushLaid(waited) => record.flag(waited.witness.crossed()).opt_int(waited.landed),
            Self::PushReplayed(quotes) => record.flag(quotes.coded()),
            Self::PushWritten(written) => record.bytes(&written.encode()),
            Self::PushSeals(seals) => {
                let mut out = value::Writer::new();
                seals.write(&mut out);
                record.bytes(&out.finish())
            }
            Self::PushAllocated(jobs) => {
                jobs.iter().fold(record.count(jobs.len()), |record, job| {
                    record.text(&job.job_id).value(&job.kept())
                })
            }
            Self::PushSealed(sealed) => {
                sealed
                    .iter()
                    .fold(record.count(sealed.len()), |record, image| {
                        image
                            .reads
                            .iter()
                            .fold(
                                record
                                    .text(&image.table)
                                    .text(&image.row)
                                    .text(&image.field)
                                    .count(image.reads.len()),
                                |record, read| record.bytes(read),
                            )
                            .bytes(&image.envelope)
                    })
            }
            Self::PushRooms(rooms) => rooms
                .iter()
                .fold(record.count(rooms.len()), |record, room| record.text(room)),
            Self::PushReads(rows) | Self::PushShown(rows) => rows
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
                            .count(frame.claims.len());
                        frame.claims.iter().fold(record, |record, claim| {
                            let record = record
                                .bytes(&claim.writer)
                                .bytes(&claim.commit)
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

    #[must_use]
    pub(crate) fn projection_unheaded(
        row: Option<&value::Value>,
        standing: Residue,
        units: &Units,
    ) -> Vec<u8> {
        units_write(
            Record::default()
                .int(standing.byte())
                .flag(false)
                .opt_value(row),
            units,
        )
        .into_bytes()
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
                .int(head.birth.byte())
                .opt_packed(head.server_base.as_deref()))
            .int(head.logical_clock)
            .int(head.updated_time)
            .opt_value(applied);
            units_write(record, units)
        };
        write(Record::with_capacity(write(Record::measure()).size())).into_bytes()
    }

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
            OriginKind::RemovedBase => {
                if values.flag()? {
                    let deleted = values.flag()?;
                    Self::Removed {
                        landed: values.opt_value()?,
                        deleted,
                    }
                } else {
                    Self::Unmade
                }
            }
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
            OriginKind::PushSealed => Self::PushSealed(sealed_images(&mut values)?),
            OriginKind::PushAllocated => Self::PushAllocated(allocated_jobs(&mut values)?),
            OriginKind::PushSeals => {
                let mut input = value::Reader::new(values.bytes()?);
                let seals = crate::outbox::Seals::read(&mut input).map_err(|_| unframed())?;
                input.finish().map_err(|_| unframed())?;
                Self::PushSeals(seals)
            }
            OriginKind::PushLaid => Self::PushLaid(crate::Waited {
                witness: if values.flag()? {
                    crate::Witness::Crossed
                } else {
                    crate::Witness::Uncrossed
                },
                landed: values.opt_int()?,
            }),
            OriginKind::PushReplayed => Self::PushReplayed(if values.flag()? {
                crate::Quotes::Coded
            } else {
                crate::Quotes::Whole
            }),
            OriginKind::PushForwarded => {
                let barrier = values.int()?;
                Self::PushForwarded(super::Forwarded { barrier })
            }
            OriginKind::PushRooms => {
                let count = values.count()?;
                let mut rooms = Vec::with_capacity(count.min(values.remaining()));
                for _ in 0..count {
                    rooms.push(values.text()?);
                }
                Self::PushRooms(rooms)
            }
            OriginKind::PushReads => Self::PushReads(pushed_rows(&mut values)?),
            OriginKind::PushShown => Self::PushShown(pushed_rows(&mut values)?),
            OriginKind::PushFrames => Self::PushFrames(pushed_frames(&mut values)?),
        };
        values.end()?;
        Ok(origin)
    }

    fn projection(values: &mut Values<'_>) -> Result<Self, StorageError> {
        let standing = Residue::decode(values.int()?)?;
        if !values.flag()? {
            return Ok(Self::RemoteProjection {
                head: None,
                row: values.opt_value()?,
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
        let birth = Birth::decode(values.int()?)?;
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
                birth,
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
    StorageError::corrupt(
        "an origin record",
        "a queued push's write set does not decode".to_owned(),
    )
}

/// docs/spec/sync/peers.yaml, Headed
fn pushed_frames(values: &mut Values<'_>) -> Result<Vec<crate::room::Pushed>, StorageError> {
    let count = values.count()?;
    let mut frames = Vec::with_capacity(count.min(values.remaining()));
    for _ in 0..count {
        let room = values.text()?;
        let header = values.bytes()?.to_vec();
        let signature = <[u8; 64]>::try_from(values.bytes()?).map_err(|_| unframed())?;
        let claimed = values.count()?;
        let mut claims = Vec::with_capacity(claimed.min(values.remaining()));
        for _ in 0..claimed {
            let writer = <[u8; 17]>::try_from(values.bytes()?).map_err(|_| unframed())?;
            let commit = <[u8; 32]>::try_from(values.bytes()?).map_err(|_| unframed())?;
            let counter = u64::try_from(values.int()?).map_err(|_| unframed())?;
            let header = values.bytes()?.to_vec();
            let signature = <[u8; 64]>::try_from(values.bytes()?).map_err(|_| unframed())?;
            let cells = values.count()?;
            let mut named = Vec::with_capacity(cells.min(values.remaining()));
            for _ in 0..cells {
                named.push((values.text()?, values.text()?, values.text()?));
            }
            claims.push(crate::room::Claimed {
                writer,
                commit,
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
        });
    }
    Ok(frames)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unframed() -> StorageError {
    StorageError::corrupt(
        "an origin record",
        "a queued push's room frame holds a partial key".to_owned(),
    )
}

/// docs/spec/fields/sealed.yaml, Image
/// docs/spec/mutations/scheduler.yaml, Allocated
fn allocated_jobs(values: &mut Values<'_>) -> Result<Vec<super::ScheduledJob>, StorageError> {
    let count = values.count()?;
    let mut jobs = Vec::with_capacity(count.min(values.remaining()));
    for _ in 0..count {
        let job_id = values.text()?;
        let kept = values.value()?;
        jobs.push(
            super::ScheduledJob::decode(job_id, &kept)
                .ok_or_else(|| StorageError::corrupt("an allocated job", String::new()))?,
        );
    }
    Ok(jobs)
}

fn sealed_images(values: &mut Values<'_>) -> Result<Vec<super::SealedImage>, StorageError> {
    let count = values.count()?;
    let mut sealed = Vec::with_capacity(count.min(values.remaining()));
    for _ in 0..count {
        let (table, row, field) = (values.text()?, values.text()?, values.text()?);
        let read = values.count()?;
        let mut reads = Vec::with_capacity(read.min(values.remaining()));
        for _ in 0..read {
            reads.push(<[u8; 32]>::try_from(values.bytes()?).map_err(|_| unframed())?);
        }
        sealed.push(super::SealedImage {
            table,
            row,
            field,
            reads,
            envelope: values.bytes()?.to_vec(),
        });
    }
    Ok(sealed)
}
