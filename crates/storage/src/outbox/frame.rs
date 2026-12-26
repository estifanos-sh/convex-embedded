//! docs/spec/storage/outbox.md, Coded

use super::base::based;
use super::index::Stance;
use super::record::Receipt;
use super::rename::renamed;
use super::rename::renamed_id;
use super::seals::Seals;
use super::unreadable;
use crate::error::StorageError;
use crate::push::Image;
use crate::types::SealedImage;
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::collections::BTreeSet;
use value::Object;
use value::Value;

/// docs/spec/storage/outbox.md, Batch
#[derive(Clone)]
pub enum Frame {
    /// docs/spec/storage/outbox.md, Coded
    Call {
        id: String,
        identity: String,
        body: Vec<u8>,
    },
    /// docs/spec/storage/outbox.md, Live
    Settled(String),
    /// docs/spec/storage/outbox.md, Renames
    Bound {
        identity: String,
        pairs: Vec<(String, String)>,
    },
    /// docs/spec/storage/outbox.md, Base
    Based {
        identity: String,
        named: usize,
        body: Vec<u8>,
    },
    /// docs/spec/storage/outbox.md, Kept
    Item(Vec<u8>),
    /// docs/spec/sync/auth/partitions.yaml, Clear
    Cleared(String),
}

/// docs/spec/storage/outbox.md, Coded; docs/spec/mutations/scheduler.yaml, Allocated
#[derive(Clone, Default)]
pub struct Allocated {
    pub(crate) uploads: u32,
    pub schedules: Vec<crate::types::ScheduledJob>,
}

impl Allocated {
    /// docs/spec/mutations/scheduler.yaml, Once
    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        self.schedules
            .iter()
            .map(|job| job.job_id.clone())
            .collect()
    }

    /// docs/spec/storage/outbox.md, Coded
    pub(super) fn write(&self, out: &mut value::Writer) {
        out.u32(self.uploads);
        out.count(self.schedules.len());
        for job in &self.schedules {
            out.str(&job.job_id);
            out.u64(match job.kind {
                crate::types::ScheduledFunctionKind::Mutation => 0,
                crate::types::ScheduledFunctionKind::Action => 1,
            });
            out.str(&job.name);
            job.args.write(out);
            out.i64(job.due_time);
            out.i64(job.created_time);
        }
    }

    /// docs/spec/storage/outbox.md, Coded
    pub(super) fn read(input: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let uploads = input.u32()?;
        let schedules = (0..input.count()?)
            .map(|_| {
                let job_id = input.str()?;
                let kind = match input.tag(2)? {
                    0 => crate::types::ScheduledFunctionKind::Mutation,
                    _ => crate::types::ScheduledFunctionKind::Action,
                };
                let name = input.str()?;
                let args = Value::read(input)?;
                let due_time = input.i64()?;
                let created_time = input.i64()?;
                Ok(crate::types::ScheduledJob {
                    job_id,
                    kind,
                    name,
                    args,
                    due_time,
                    state: crate::types::ScheduledState::Pending,
                    created_time,
                    updated_time: created_time,
                    error: None,
                    call: None,
                })
            })
            .collect::<Result<_, value::Refusal>>()?;
        Ok(Self { uploads, schedules })
    }
}

/// docs/spec/storage/outbox.md, Coded
#[derive(Clone)]
pub struct Patch {
    pub key: String,
    pub unset: Vec<String>,
}

impl Frame {
    pub(super) fn settled(frames: &[Self]) -> impl Iterator<Item = &str> {
        frames.iter().map_while(|frame| match frame {
            Self::Settled(id) => Some(id.as_str()),
            _ => None,
        })
    }

    pub(crate) const fn joined(&self) -> usize {
        match self {
            Self::Bound { pairs, .. } => pairs.len(),
            Self::Settled(_)
            | Self::Call { .. }
            | Self::Based { .. }
            | Self::Item(_)
            | Self::Cleared(_) => 0,
        }
    }

    pub(crate) fn unjoin(&mut self, joined: usize) {
        match self {
            Self::Bound { pairs, .. } => pairs.truncate(joined),
            Self::Settled(_)
            | Self::Call { .. }
            | Self::Based { .. }
            | Self::Item(_)
            | Self::Cleared(_) => {}
        }
    }

    /// docs/spec/storage/outbox.md, Coded
    #[cfg(feature = "counters")]
    #[expect(
        clippy::too_many_arguments,
        reason = "a call's record is its parts, laid once"
    )]
    pub fn call(
        id: String,
        identity: String,
        path: &str,
        args: &Value,
        inserts: &[(String, String)],
        images: &[Image],
        receipt: Option<&Receipt>,
        claim: Claim,
    ) -> Self {
        let outcome = match receipt {
            Some(receipt) => Outcome::Answered(receipt.clone(), claim),
            None => Outcome::Run(claim),
        };
        let images: Vec<Cow<'_, Image>> = images.iter().map(Cow::Borrowed).collect();
        let inserts: Vec<(&str, &str)> = inserts
            .iter()
            .map(|(table, row)| (table.as_str(), row.as_str()))
            .collect();
        Self::patched(
            id,
            identity,
            path,
            args,
            &inserts,
            &images,
            &[],
            &[],
            &Allocated::default(),
            &Seals::default(),
            &outcome,
        )
    }

    /// docs/spec/storage/outbox.md, Coded
    #[expect(
        clippy::too_many_arguments,
        reason = "a call's record is its parts, laid once"
    )]
    pub fn patched(
        id: String,
        identity: String,
        path: &str,
        args: &Value,
        inserts: &[(&str, &str)],
        images: &[Cow<'_, Image>],
        patches: &[Option<Patch>],
        sealed: &[Sealed],
        allocated: &Allocated,
        seals: &Seals,
        outcome: &Outcome,
    ) -> Self {
        let body = coded(
            &id,
            &identity,
            path,
            args,
            inserts,
            (images, patches, sealed),
            (allocated, seals, outcome),
        );
        Self::Call { id, identity, body }
    }

    /// docs/spec/storage/outbox.md, Base
    pub fn based(identity: &str, table: &str, key: &str, value: &Value) -> Self {
        let (body, named) = based(identity, table, key, value);
        Self::Based {
            identity: identity.to_owned(),
            named,
            body,
        }
    }
}

/// docs/spec/storage/outbox.md, Coded
pub(super) fn minted(id: &str) -> Option<[u8; 16]> {
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    let (pairs, []) = id.as_bytes().as_chunks::<2>() else {
        return None;
    };
    let pairs: &[[u8; 2]; 16] = pairs.try_into().ok()?;
    let mut bytes = [0; 16];
    for (byte, &[high, low]) in bytes.iter_mut().zip(pairs) {
        *byte = (digit(high)? << 4) | digit(low)?;
    }
    Some(bytes)
}

/// docs/spec/storage/outbox.md, Coded
pub(super) fn id_write(out: &mut value::Writer, id: &str) {
    if let Some(bytes) = minted(id) {
        out.u64(1);
        out.raw(&bytes);
    } else {
        out.u64(0);
        out.str(id);
    }
}

/// docs/spec/storage/outbox.md, Coded
pub(super) fn id_read(input: &mut value::Reader<'_>) -> Result<String, value::Refusal> {
    Ok(match input.tag(2)? {
        0 => input.str()?,
        _ => value::Hex::encode(&input.array::<16>()?),
    })
}

/// docs/spec/storage/outbox.md, Coded, Args
fn coded(
    id: &str,
    identity: &str,
    path: &str,
    args: &Value,
    inserts: &[(&str, &str)],
    (images, patches, sealed): (&[Cow<'_, Image>], &[Option<Patch>], &[Sealed]),
    (allocated, seals, outcome): (&Allocated, &Seals, &Outcome),
) -> Vec<u8> {
    let write = |out: &mut value::Writer| {
        id_write(out, id);
        out.str(identity);
        out.str(path);
        args.write(out);
        out.count(inserts.len());
        for (table, row) in inserts {
            out.str(table);
            out.id(row);
        }
        out.count(images.len());
        for (at, image) in images.iter().enumerate() {
            match (&**image, patches.get(at).and_then(Option::as_ref)) {
                (Image::Deleted { table, row_id }, _) => {
                    out.u64(0);
                    out.str(table);
                    out.id(row_id);
                }
                (
                    Image::Value {
                        table,
                        row_id,
                        value,
                        creation_time,
                        ..
                    },
                    None,
                ) => {
                    out.u64(1);
                    out.str(table);
                    out.id(row_id);
                    out.f64(*creation_time);
                    value.write(out);
                }
                (
                    Image::Value {
                        table,
                        row_id,
                        value,
                        creation_time,
                        ..
                    },
                    Some(stands),
                ) => {
                    let keyed = stands.key != *row_id;
                    out.u64(if keyed { 2 } else { 3 });
                    out.str(table);
                    out.id(row_id);
                    out.f64(*creation_time);
                    if keyed {
                        out.id(&stands.key);
                    }
                    value.write(out);
                    out.count(stands.unset.len());
                    for field in &stands.unset {
                        out.str(field);
                    }
                }
            }
        }
        sealed_write(out, sealed);
        allocated.write(out);
        seals.write(out);
        outcome.write(out);
    };
    let mut measured = value::Writer::measure();
    write(&mut measured);
    let mut out = value::Writer::with_capacity(measured.size());
    write(&mut out);
    out.finish()
}

/// docs/spec/storage/outbox.md, Coded
pub(super) struct Called {
    pub(super) id: String,
    identity: String,
    pub(super) path: String,
    pub(super) args: Value,
    pub(super) inserts: Vec<(String, String)>,
    pub(super) images: Vec<Image>,
    patches: Vec<Option<Patch>>,
    /// docs/spec/storage/outbox.md, Coded; docs/spec/fields/sealed.yaml, Image
    pub(super) sealed: Vec<Sealed>,
    /// docs/spec/storage/outbox.md, Coded; docs/spec/mutations/scheduler.yaml, Allocated
    pub(super) allocated: Allocated,
    /// docs/spec/storage/outbox.md, Seals
    pub(super) seals: Seals,
    pub(super) outcome: Outcome,
}

impl Called {
    /// docs/spec/storage/outbox.md, Coded
    pub(super) fn head(body: &[u8]) -> Result<(String, &str), StorageError> {
        let mut input = value::Reader::new(body);
        let id = id_read(&mut input).map_err(|_| uncoded())?;
        let identity = input.text().map_err(|_| uncoded())?;
        Ok((id, identity))
    }

    /// docs/spec/storage/outbox.md, Coded, Images, Named
    pub(super) fn stands(&self) -> (Vec<(String, String)>, Stance) {
        let stands = self
            .images
            .iter()
            .zip(&self.patches)
            .filter_map(|(image, patch)| match (image, patch) {
                (Image::Value { table, .. }, Some(patch)) => {
                    Some((table.clone(), patch.key.clone()))
                }
                _ => None,
            })
            .collect();
        let stance = match self.outcome {
            Outcome::Gated { .. } => Stance::Gated,
            Outcome::Parked(_) | Outcome::Refused { .. } => Stance::Parked,
            _ => Stance::Named,
        };
        (stands, stance)
    }

    pub(super) fn decode(body: &[u8]) -> Result<Self, StorageError> {
        Self::read(&mut value::Reader::new(body)).map_err(|_| uncoded())
    }

    pub(super) fn read(input: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let (id, identity, path) = (id_read(input)?, input.str()?, input.str()?);
        let args = Value::read(input)?;
        let inserts = (0..input.count()?)
            .map(|_| Ok((input.str()?, input.id()?)))
            .collect::<Result<_, value::Refusal>>()?;
        let count = input.count()?;
        let mut images = Vec::with_capacity(count.min(input.rest().len()));
        let mut patches = Vec::new();
        for at in 0..count {
            let kind = input.tag(4)?;
            let (table, row_id) = (input.str()?, input.id()?);
            if kind == 0 {
                images.push(Image::Deleted { table, row_id });
                continue;
            }
            let creation_time = input.f64()?;
            let key = match kind {
                2 => Some(input.id()?),
                3 => Some(row_id.clone()),
                _ => None,
            };
            images.push(Image::Value {
                table,
                row_id,
                value: Value::read(input)?,
                collaborative: Vec::new(),
                creation_time,
            });
            if let Some(key) = key {
                let unset = (0..input.count()?)
                    .map(|_| input.str())
                    .collect::<Result<_, value::Refusal>>()?;
                patches.resize(at, None);
                patches.push(Some(Patch { key, unset }));
            }
        }
        let sealed = sealed_read(input)?;
        let allocated = Allocated::read(input)?;
        let seals = Seals::read(input)?;
        let outcome = match input.tag(9)? {
            0 => Outcome::Run(Claim::read(input)?),
            1 => {
                let claim = Claim::read(input)?;
                Outcome::Answered(
                    Receipt {
                        owner: input.str()?,
                        mutation: input.str()?,
                        result: Value::read(input)?,
                    },
                    claim,
                )
            }
            4 => Outcome::Parked(None),
            5 => Outcome::Parked(Some((input.str()?, input.str()?))),
            tag @ (6 | 7) => Outcome::Gated {
                receipt: if tag == 7 {
                    Some((input.str()?, input.str()?))
                } else {
                    None
                },
                account: input.option(&mut |input| Ok((input.str()?, input.str()?)))?,
            },
            8 => Outcome::Refused {
                code: input.str()?,
                failure: Value::read(input)?,
            },
            kept => Outcome::Forwarded(Forward {
                replica: crate::Replica {
                    id: input.array()?,
                    key: input.option(&mut |input| input.array())?,
                },
                receipt: if kept == 3 {
                    Some((input.str()?, input.str()?))
                } else {
                    None
                },
            }),
        };
        input.finish()?;
        Ok(Self {
            id,
            identity,
            path,
            args,
            inserts,
            images,
            patches,
            sealed,
            allocated,
            seals,
            outcome,
        })
    }

    pub(super) fn body(&self) -> Vec<u8> {
        let inserts: Vec<(&str, &str)> = self
            .inserts
            .iter()
            .map(|(table, row)| (table.as_str(), row.as_str()))
            .collect();
        let images: Vec<Cow<'_, Image>> = self.images.iter().map(Cow::Borrowed).collect();
        coded(
            &self.id,
            &self.identity,
            &self.path,
            &self.args,
            &inserts,
            (&images, &self.patches, &self.sealed),
            (&self.allocated, &self.seals, &self.outcome),
        )
    }

    /// docs/spec/storage/outbox.md, Rot
    pub(super) fn whole(
        &mut self,
        base: &mut dyn FnMut(usize) -> Result<Option<Object>, StorageError>,
    ) -> Result<(), StorageError> {
        let patches = std::mem::take(&mut self.patches);
        let mut lost = Vec::new();
        let mut nth = 0;
        for (at, patch) in patches.into_iter().enumerate() {
            let (Some(patch), Some(Image::Value { value, .. })) = (patch, self.images.get_mut(at))
            else {
                continue;
            };
            nth += 1;
            let Some(mut whole) = base(nth - 1)? else {
                lost.push(at);
                continue;
            };
            for field in &patch.unset {
                whole.remove(field);
            }
            let Value::Object(set) = std::mem::replace(value, Value::Null) else {
                return Err(uncoded());
            };
            for (field, set) in set {
                whole.insert(field, set);
            }
            *value = Value::Object(whole);
        }
        for &at in lost.iter().rev() {
            self.images.remove(at);
        }
        // docs/spec/storage/outbox.md, Coded, Rot
        self.sealed.retain_mut(|sealed| {
            if lost.binary_search(&sealed.image).is_ok() {
                return false;
            }
            sealed.image -= lost.partition_point(|&at| at < sealed.image);
            true
        });
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Renames
    pub(super) fn rename(&mut self, names: &FxHashMap<String, String>) -> bool {
        if names.is_empty() {
            return false;
        }
        let mut reached = renamed(&mut self.args, names);
        for (_, row) in &mut self.inserts {
            reached |= renamed_id(row, names);
        }
        for image in &mut self.images {
            let (Image::Value { row_id, .. } | Image::Deleted { row_id, .. }) = image;
            reached |= renamed_id(row_id, names);
            if let Image::Value { value, .. } = image {
                reached |= renamed(value, names);
            }
        }
        for job in &mut self.allocated.schedules {
            reached |= renamed(&mut job.args, names);
        }
        if let Outcome::Answered(receipt, _) = &mut self.outcome {
            reached |= renamed(&mut receipt.result, names);
        }
        reached
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn uncoded() -> StorageError {
    unreadable(
        "a coded call is not its id, partition, path, arguments, inserts, images and receipt",
    )
}

/// docs/spec/storage/outbox.md, Call
pub struct Carried {
    pub id: String,
    pub path: String,
    pub args: Value,
    pub inserts: Vec<(String, String)>,
    /// docs/spec/storage/outbox.md, Images
    pub images: Vec<Image>,
    /// docs/spec/storage/outbox.md, Coded; docs/spec/fields/sealed.yaml, Image
    pub sealed: Vec<Sealed>,
    /// docs/spec/storage/outbox.md, Coded; docs/spec/mutations/scheduler.yaml, Allocated
    pub allocated: Allocated,
    /// docs/spec/storage/outbox.md, Seals
    pub seals: Seals,
    /// docs/spec/storage/outbox.md, Coded
    pub outcome: Outcome,
}

/// docs/spec/storage/outbox.md, Coded
#[derive(Clone)]
pub enum Outcome {
    /// docs/spec/storage/outbox.md, Coded, Claim
    Run(Claim),
    /// docs/spec/storage/outbox.md, Call, Claim
    Answered(Receipt, Claim),
    /// docs/spec/storage/outbox.md, Forwarded
    Forwarded(Forward),
    /// docs/spec/storage/outbox.md, Parked; docs/spec/runtime/tabs.yaml, Receipt
    Parked(Option<(String, String)>),
    /// docs/spec/storage/outbox.md, Parked; docs/spec/runtime/kernel.yaml, Gated
    Gated {
        receipt: Option<(String, String)>,
        /// docs/spec/runtime/kernel.yaml, Gated
        account: Option<(String, String)>,
    },
    /// docs/spec/storage/outbox.md, Refused
    Refused { code: String, failure: Value },
}

/// docs/spec/storage/outbox.md, Refused
#[must_use]
pub(crate) fn signed_in((issuer, subject): &(String, String)) -> String {
    format!("{}|{issuer}|{subject}", issuer.len())
}

/// docs/spec/storage/outbox.md, Claim
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Claim {
    pub root: [u8; 16],
    pub writer: [u8; 16],
    /// docs/spec/fields/ids.yaml, Owner
    pub key: Option<[u8; 32]>,
    pub counter: u64,
    /// docs/spec/mutations/admission.yaml, Clock
    pub clock: i64,
    pub minted: i64,
    /// docs/spec/storage/outbox.md, Claim
    pub time: i64,
}

/// docs/spec/storage/outbox.md, Coded; docs/spec/fields/sealed.yaml, Image
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sealed {
    /// docs/spec/storage/outbox.md, Coded
    pub(crate) image: usize,
    pub field: String,
    pub reads: Vec<[u8; 32]>,
}

/// docs/spec/storage/outbox.md, Coded; docs/spec/fields/sealed.yaml, Image
fn sealed_write(out: &mut value::Writer, sealed: &[Sealed]) {
    out.count(sealed.len());
    for each in sealed {
        out.count(each.image);
        out.str(&each.field);
        out.count(each.reads.len());
        for read in &each.reads {
            out.raw(read);
        }
    }
}

/// docs/spec/storage/outbox.md, Coded; docs/spec/fields/sealed.yaml, Image
pub(super) fn sealed_read(input: &mut value::Reader<'_>) -> Result<Vec<Sealed>, value::Refusal> {
    (0..input.count()?)
        .map(|_| {
            Ok(Sealed {
                image: input.count()?,
                field: input.str()?,
                reads: (0..input.count()?)
                    .map(|_| input.array::<32>())
                    .collect::<Result<_, value::Refusal>>()?,
            })
        })
        .collect()
}

impl Carried {
    /// docs/spec/storage/outbox.md, Hidden
    #[must_use]
    pub fn tables(&self) -> BTreeSet<String> {
        let inserts = self.inserts.iter().map(|(table, _)| table);
        let images = self.images.iter().map(|image| match image {
            Image::Value { table, .. } | Image::Deleted { table, .. } => table,
        });
        inserts.chain(images).cloned().collect()
    }

    /// docs/spec/fields/sealed.yaml, Image; docs/spec/storage/outbox.md, Replay
    pub(crate) fn sealed_images(&self) -> Result<Vec<SealedImage>, StorageError> {
        self.sealed
            .iter()
            .map(|each| match self.images.get(each.image) {
                Some(Image::Value {
                    table,
                    row_id,
                    value,
                    ..
                }) => match value.get(&each.field) {
                    Some(Value::Bytes(envelope)) => Ok(SealedImage {
                        table: table.clone(),
                        row: row_id.clone(),
                        field: each.field.clone(),
                        reads: each.reads.clone(),
                        envelope: envelope.clone(),
                    }),
                    _ => Err(uncoded()),
                },
                _ => Err(uncoded()),
            })
            .collect()
    }
}

impl Outcome {
    /// docs/spec/storage/outbox.md, Coded, Parked
    /// docs/spec/runtime/tabs.yaml, Receipt
    pub(crate) const fn waiting(&self) -> Option<&(String, String)> {
        match self {
            Outcome::Parked(receipt)
            | Outcome::Gated { receipt, .. }
            | Outcome::Forwarded(Forward { receipt, .. }) => receipt.as_ref(),
            Outcome::Run(_) | Outcome::Answered(..) | Outcome::Refused { .. } => None,
        }
    }

    pub(super) fn write(&self, out: &mut value::Writer) {
        match self {
            Outcome::Run(claim) => {
                out.u64(0);
                claim.write(out);
            }
            Outcome::Answered(receipt, claim) => {
                out.u64(1);
                claim.write(out);
                out.str(&receipt.owner);
                out.str(&receipt.mutation);
                receipt.result.write(out);
            }
            Outcome::Parked(receipt) | Outcome::Gated { receipt, .. } => {
                let gated = matches!(self, Self::Gated { .. });
                out.u64(match (gated, receipt.is_some()) {
                    (false, false) => 4,
                    (false, true) => 5,
                    (true, false) => 6,
                    (true, true) => 7,
                });
                if let Some((mutation, owner)) = receipt {
                    out.str(mutation);
                    out.str(owner);
                }
                if let Self::Gated { account, .. } = self {
                    out.option(account.as_ref(), &mut |out, (issuer, subject)| {
                        out.str(issuer);
                        out.str(subject);
                    });
                }
            }
            Outcome::Refused { code, failure } => {
                out.u64(8);
                out.str(code);
                failure.write(out);
            }
            Outcome::Forwarded(forward) => {
                out.u64(if forward.receipt.is_some() { 3 } else { 2 });
                out.raw(&forward.replica.id);
                out.option(forward.replica.key.as_ref(), &mut |out, key| out.raw(key));
                if let Some((mutation, owner)) = &forward.receipt {
                    out.str(mutation);
                    out.str(owner);
                }
            }
        }
    }
}

impl Claim {
    pub(super) fn write(&self, out: &mut value::Writer) {
        out.raw(&self.root);
        out.raw(&self.writer);
        out.option(self.key.as_ref(), &mut |out, key| out.raw(key));
        out.u64(self.counter);
        out.i64(self.clock);
        out.i64(self.minted);
        out.i64(self.time);
    }

    pub(super) fn read(input: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        Ok(Self {
            root: input.array()?,
            writer: input.array()?,
            key: input.option(&mut |input| input.array())?,
            counter: input.u64()?,
            clock: input.i64()?,
            minted: input.i64()?,
            time: input.i64()?,
        })
    }
}

/// docs/spec/storage/outbox.md, Forwarded; docs/spec/mutations/online.yaml, Offline
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forward {
    /// docs/spec/storage/outbox.md, Named, Twice
    pub replica: crate::Replica,
    /// docs/spec/runtime/tabs.yaml, Receipt
    pub receipt: Option<(String, String)>,
}
