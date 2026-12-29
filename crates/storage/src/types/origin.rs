//! docs/spec/storage/layout.md, `OriginPayloads`

use super::OriginKind;
use crate::error::StorageError;
use crate::keyspace::record::{Record, Values};
use crate::room::Whose;

/// docs/spec/sync/auth/partitions.yaml, Principal
pub const UNAUTHENTICATED_IDENTITY_KEY: &str = "unauthenticated";

/// The device's partition, which no account key names (docs/spec/sync/auth/partitions.yaml,
/// Partition).
pub(crate) const DEVICE_PARTITION: &str = "";

/// An account's partition key as it enters the store: never the device's
/// (docs/spec/sync/auth/partitions.yaml, Partition).
pub(crate) fn account_key(key: &str) -> &str {
    if key.is_empty() {
        UNAUTHENTICATED_IDENTITY_KEY
    } else {
        key
    }
}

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

    /// docs/spec/sync/peers.yaml, Overlaid, Landed
    pub(crate) const fn framed(self) -> bool {
        matches!(self.rowed, Some(Rowed::Shown(_) | Rowed::Deleted(_)))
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
    pub(crate) fn leading(row: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(row);
        let standing = Self::decode(values.int()?)?;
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

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Origin {
    /// docs/spec/sync/peers.yaml, Overlaid
    RoomRow {
        standing: Residue,
        units: Units,
    },
    QueuedRuntimes(Vec<crate::push::Runtime>),
    PushFrames(Vec<crate::room::Pushed>),
    /// docs/spec/sync/peers.yaml, Headed
    PushRooms(Vec<String>),
}

impl Origin {
    pub(crate) const fn kind(&self) -> OriginKind {
        match self {
            Self::RoomRow { .. } => OriginKind::RoomRow,
            Self::QueuedRuntimes(_) => OriginKind::QueuedRuntimes,
            Self::PushFrames(_) => OriginKind::PushFrames,
            Self::PushRooms(_) => OriginKind::PushRooms,
        }
    }

    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
        self.columns(Record::default()).into_bytes()
    }

    #[must_use]
    pub(crate) fn columns(&self, record: Record) -> Record {
        match self {
            Self::PushRooms(rooms) => rooms
                .iter()
                .fold(record.count(rooms.len()), |record, room| record.text(room)),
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
            Self::RoomRow { standing, units } => units_write(record.int(standing.byte()), units),
        }
    }

    pub(crate) fn decode(kind: i64, bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let origin = match OriginKind::decode(kind)? {
            OriginKind::RoomRow => Self::RoomRow {
                standing: Residue::decode(values.int()?)?,
                units: units_read(&mut values)?,
            },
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
            OriginKind::PushRooms => {
                let count = values.count()?;
                let mut rooms = Vec::with_capacity(count.min(values.remaining()));
                for _ in 0..count {
                    rooms.push(values.text()?);
                }
                Self::PushRooms(rooms)
            }
            OriginKind::PushFrames => Self::PushFrames(pushed_frames(&mut values)?),
        };
        values.end()?;
        Ok(origin)
    }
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
pub(crate) fn allocated_write(record: Record, jobs: &[super::ScheduledJob]) -> Record {
    jobs.iter().fold(record.count(jobs.len()), |record, job| {
        record.text(&job.job_id).value(&job.kept())
    })
}

pub(crate) fn sealed_write(record: Record, sealed: &[super::SealedImage]) -> Record {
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

pub(crate) fn allocated_jobs(
    values: &mut Values<'_>,
) -> Result<Vec<super::ScheduledJob>, StorageError> {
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

pub(crate) fn sealed_images(
    values: &mut Values<'_>,
) -> Result<Vec<super::SealedImage>, StorageError> {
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
