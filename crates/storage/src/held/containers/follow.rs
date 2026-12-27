//! docs/spec/fields/log.yaml, Keeps

use sequence::Kind;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Chunks, Content, Fold, Split};
use sequence::chunk::items::Ids;
use sequence::chunk::key::Inc;
use sequence::chunk::keyed::Slots;
use sequence::chunk::values::Values;

use std::borrow::Cow;
use std::collections::BTreeMap;

use sequence::Writer;
use sequence::chunk::op::{Landed, Row};
use value::{Domain, Sip};

use super::{Containers, Docs, Draft, Head};
use crate::error::StorageError;
use crate::fields::{engine, followed};
use crate::held::BOUND;
use crate::held::record::{Phase, Version};
use crate::held::view::lost;

struct Held<'a>(&'a Docs);

impl Chunks for Held<'_> {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        Ok(self.0.clone_read(inc))
    }

    fn ids(&mut self, number: Inc) -> Result<Ids, sequence::Error> {
        Ok(self
            .0
            .ids
            .get(&number)
            .cloned()
            .unwrap_or_else(|| Ids::new(number, Vec::new())))
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, sequence::Error> {
        Ok(self
            .0
            .slots
            .get(&number)
            .cloned()
            .unwrap_or_else(|| Slots::new(number, Vec::new())))
    }

    fn values(&mut self, number: Inc) -> Result<Values, sequence::Error> {
        Ok(self
            .0
            .values
            .get(&number)
            .cloned()
            .unwrap_or_else(|| Values::new(number)))
    }
}

/// docs/spec/fields/log.yaml, Keeps
pub struct Written {
    pub head: Head,
    pub dropped: Vec<Inc>,
}

impl Docs {
    /// docs/spec/fields/log.yaml, Keeps
    pub fn fold(
        &self,
        (content, kind): (Content, &Kind),
        (split, version): (&mut Split<'_>, u32),
        each: &mut dyn FnMut(&mut Fold<'_>) -> Result<(), StorageError>,
    ) -> Result<Written, StorageError> {
        let mut reader = Held(self);
        let mut fold = Fold::new(content, self.router.clone(), &self.maps, &mut reader);
        fold = match content {
            Content::List | Content::Tree => fold.indexed(self.index.clone()).holding(kind),
            Content::Keyed => fold.keyed(self.directory.clone(), kind),
            Content::Marks => fold.valued(self.valued.clone()),
            Content::Text => fold,
        };
        each(&mut fold)?;
        let mut folded = fold.finish_under(split, version).map_err(engine)?;
        let mut values: Vec<Values> = std::mem::take(&mut folded.values);
        let applied = folded
            .valued
            .apply(
                &folded.counts,
                &mut |number| match values.iter().position(|held| held.number == number) {
                    Some(at) => Ok(values.swap_remove(at)),
                    None => reader.values(number),
                },
                split,
                version,
            )
            .map_err(engine)?;
        values.extend(applied.written);
        Ok(Written {
            head: Head {
                router: folded.router,
                chunks: folded.chunks,
                ids: folded.ids,
                slots: folded.slots,
                index: folded.index,
                directory: folded.directory,
                maps: folded.maps,
                valued: folded.valued,
                values,
            },
            dropped: applied.dropped,
        })
    }
}

impl Containers {
    /// docs/spec/fields/log.yaml, Issued
    pub fn sent(&mut self, counter: i64) {
        if let Some(record) = self.records.get_mut(counter)
            && record.stage.phase() == Phase::Minted
        {
            record.stage.send();
        }
    }

    /// docs/spec/fields/log.yaml, Issued
    fn pushed(
        &self,
        own: u32,
        writer: Writer,
        folded: &dyn Fn(i64) -> bool,
    ) -> Vec<Vec<(Landed, Sip)>> {
        let sent: Vec<&Draft> = self
            .records
            .values()
            .take_while(|record| record.stage.phase() == Phase::Sent)
            .filter(|record| !record.stage.retracted() && !folded(record.counter))
            .collect();
        sent.chunk_by(|left, right| left.mutation.id == right.mutation.id)
            .map(|records| {
                records
                    .iter()
                    .map(|record| {
                        let landed = Landed {
                            writer: self.owners.writer_of(record.counter).unwrap_or(writer),
                            index: own,
                            counter: record.counter,
                            edits: record.edits.clone(),
                            rank: None,
                        };
                        (landed, Sip::new(Domain::VERSION_KEY, &record.mutation.id))
                    })
                    .collect()
            })
            .collect()
    }

    /// docs/spec/fields/log.yaml, Issued
    pub fn issued(
        &mut self,
        (from, to): (Version, Version),
        writer: Writer,
        folded: &dyn Fn(i64) -> bool,
    ) -> Result<Vec<i64>, StorageError> {
        let (Kind::Text, Some(own), None, Some(root)) =
            (&self.kind, self.own, &self.raw, self.containers.get(&0))
        else {
            return Ok(Vec::new());
        };
        let folds = usize::try_from(to.counter.saturating_sub(from.counter)).unwrap_or(0);
        let pushes = self.pushed(own, writer, folded);
        let Some((last, earlier)) = pushes.get(..folds).and_then(<[_]>::split_last) else {
            return Ok(Vec::new());
        };
        let mut docs = Cow::Borrowed(&root.head);
        let mut version = from;
        for push in earlier {
            let Some((written, issued)) = step(&docs, own, version, push)? else {
                return Ok(Vec::new());
            };
            docs.to_mut().take(written);
            version = issued;
        }
        let Some(taken) = reached(&docs, own, (version, to), last)? else {
            return Ok(Vec::new());
        };
        let last = last.get(..taken).unwrap_or_default();
        let Some((written, _)) =
            step(&docs, own, version, last)?.filter(|(_, issued)| *issued == to)
        else {
            return Ok(Vec::new());
        };
        docs.to_mut().take(written);
        let head = docs.into_owned().answered(Vec::new());
        let landed = earlier
            .iter()
            .flatten()
            .chain(last)
            .map(|(landed, _)| landed.counter)
            .collect();
        self.jump(vec![(Vec::new(), head)], Some(own), false)?;
        Ok(landed)
    }
}

impl Docs {
    /// docs/spec/fields/log.yaml, Issued
    fn take(&mut self, written: Head) {
        self.router = written.router;
        self.chunks
            .extend(written.chunks.into_iter().map(|chunk| (chunk.inc, chunk)));
    }
}

/// docs/spec/fields/log.yaml, Issued
fn wrote(
    docs: &Docs,
    from: Version,
    split: &mut Split<'_>,
    records: &[(Landed, Sip)],
) -> Result<Option<Head>, StorageError> {
    let version = u32::try_from(from.counter + 1).map_err(|_| lost("version"))?;
    let mut applied = true;
    let written = docs.fold(
        (Content::Text, &Kind::Text),
        (split, version),
        &mut |fold| {
            for (landed, _) in records {
                for edited in &landed.edits {
                    applied &= matches!(fold.record(&edited.ops, &[landed.index]), Ok(None));
                }
            }
            Ok(())
        },
    )?;
    Ok((applied && written.head.maps.is_empty()).then_some(written.head))
}

/// docs/spec/fields/log.yaml, Issued
fn measure(entries: &mut BTreeMap<Inc, u32>, head: &Head) {
    entries.extend(head.chunks.iter().map(|chunk| {
        (
            chunk.inc,
            u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX),
        )
    }));
}

/// docs/spec/fields/log.yaml, Issued
fn step(
    docs: &Docs,
    own: u32,
    from: Version,
    push: &[(Landed, Sip)],
) -> Result<Option<(Head, Version)>, StorageError> {
    let Some((_, key)) = push.first() else {
        return Ok(None);
    };
    let split = &mut Split::Past {
        bound: &BOUND,
        next: &mut docs.last(),
    };
    let Some(head) = wrote(docs, from, split, push)? else {
        return Ok(None);
    };
    let mut run = begun(key, from, own);
    for (landed, sip) in push {
        run = linked(key, run, &rows(sip, landed)?);
    }
    let mut entries = BTreeMap::new();
    measure(&mut entries, &head);
    Ok(Some((head, issued(key, (run, push.len()), from, &entries))))
}

/// docs/spec/fields/log.yaml, Issued; docs/spec/principles.yaml, Cost
fn reached(
    docs: &Docs,
    own: u32,
    (from, to): (Version, Version),
    push: &[(Landed, Sip)],
) -> Result<Option<usize>, StorageError> {
    let Some((_, key)) = push.first() else {
        return Ok(None);
    };
    let mut docs = Cow::Borrowed(docs);
    let mut run = begun(key, from, own);
    let mut entries = BTreeMap::new();
    for (taken, record) in (1..).zip(push) {
        let alone = std::slice::from_ref(record);
        let Some(head) = wrote(&docs, from, &mut Split::Never, alone)? else {
            break;
        };
        let (landed, sip) = record;
        run = linked(key, run, &rows(sip, landed)?);
        measure(&mut entries, &head);
        if issued(key, (run, taken), from, &entries) == to {
            return Ok(Some(taken));
        }
        docs.to_mut().take(head);
    }
    Ok(None)
}

/// docs/spec/fields/log.yaml, Issued
fn rows(sip: &Sip, landed: &Landed) -> Result<[u8; 8], StorageError> {
    let mut rows = value::Writer::sipping(sip);
    rows.count(landed.edits.len());
    for edited in &landed.edits {
        rows.count(edited.address.len());
        for key in &edited.address {
            rows.str(key);
        }
        let row = Row {
            ops: edited.ops.clone(),
        }
        .encode(Row::OWN, Some(landed.writer.tie()))
        .map_err(followed)?;
        rows.bytes(&row);
    }
    Ok(rows.sipped())
}

/// docs/spec/fields/log.yaml, Issued
fn begun(key: &Sip, from: Version, index: u32) -> [u8; 8] {
    let mut out = value::Writer::sipping(key);
    out.u64(from.counter);
    out.bytes(&from.nonce.to_be_bytes());
    out.u32(index);
    out.sipped()
}

/// docs/spec/fields/log.yaml, Issued
fn linked(key: &Sip, run: [u8; 8], next: &[u8]) -> [u8; 8] {
    let mut out = value::Writer::sipping(key);
    out.bytes(&run);
    out.bytes(next);
    out.sipped()
}

/// docs/spec/fields/log.yaml, Issued
fn issued(
    key: &Sip,
    (run, records): ([u8; 8], usize),
    from: Version,
    entries: &BTreeMap<Inc, u32>,
) -> Version {
    let mut wrote = value::Writer::new();
    wrote.count(records);
    wrote.count(entries.len());
    for (inc, chars) in entries {
        wrote.u32(*inc);
        wrote.u32(*chars);
    }
    Version {
        counter: from.counter + 1,
        nonce: u64::from_be_bytes(linked(key, run, &wrote.finish())),
    }
}
