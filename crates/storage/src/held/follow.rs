//! docs/spec/fields/log.yaml, Follow

use rustc_hash::FxHashMap;
use sequence::Writer;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Chunks, Content, Edited, Fold, Folded, Split};
use sequence::chunk::key::{Inc, Tie};
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::op::{Landed, Op, Row};
use sequence::chunk::router::Router;
use value::{Domain, Sip};

use super::{BOUND, Chars, Phase, Version, View};
use crate::error::StorageError;
use crate::fields::followed;

/// docs/spec/fields/log.yaml, Follow
#[derive(Clone, Copy, Debug)]
pub struct Answered<'a> {
    pub records: &'a [Landed],
    pub entries: &'a [(Inc, u32)],
    pub version: u32,
}

/// docs/spec/storage/end.md, Corrupt
struct Headed<'a> {
    view: &'a mut View,
    /// docs/spec/fields/log.yaml, Issued
    over: FxHashMap<Inc, Chunk>,
    failed: Option<StorageError>,
}

impl Chunks for Headed<'_> {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        if let Some(chunk) = self.over.get(&inc) {
            return Ok(chunk.clone());
        }
        self.view.chunk(inc).map_err(|error| {
            let read = sequence::Error::mismatch(error.to_string());
            self.failed = Some(error);
            read
        })
    }
}

impl Chars {
    /// docs/spec/fields/log.yaml, Follow
    pub fn replay(
        &mut self,
        records: &[Landed],
        (next, version): (&mut Inc, u32),
    ) -> Result<(Router, Vec<Chunk>, Vec<Map>), StorageError> {
        let router = self.view.router.clone();
        let mut reader = Headed {
            view: &mut self.view,
            over: FxHashMap::default(),
            failed: None,
        };
        let folded = fold(router, &self.maps, &mut reader, records, (next, version));
        match (folded, reader.failed) {
            (_, Some(failed)) => Err(failed),
            (Err(error), None) => Err(followed(error)),
            (Ok(folded), None) => Ok((folded.router, folded.chunks, folded.maps)),
        }
    }

    /// docs/spec/fields/log.yaml, Follow
    pub fn followed(
        &mut self,
        folds: &[Answered<'_>],
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        let mut ties: FxHashMap<Tie, u32> = FxHashMap::default();
        for Answered { records, .. } in folds {
            for record in *records {
                if self.owners.writer == Some(record.writer) {
                    if self.own.is_none() {
                        ties.entry(self.tie).or_insert(record.index);
                    }
                } else if let Some(tie) = self.named_by(record.writer, record.index) {
                    ties.entry(tie).or_insert(record.index);
                }
            }
            if let (None, Some(index)) = (self.own, own) {
                ties.entry(self.tie).or_insert(index);
            }
        }
        self.resolve(&ties)?;
        for Answered {
            records,
            entries,
            version,
        } in folds
        {
            let mut router = self.view.router.clone();
            for (inc, chars) in *entries {
                if router.holds(*inc) {
                    router
                        .entry(*inc, |entry| {
                            entry.version = *version;
                            entry.chars = *chars;
                        })
                        .map_err(followed)?;
                }
            }
            let mine = own.or(self.own);
            let landed: Vec<(u32, Option<i64>, &[Op])> = records
                .iter()
                .flat_map(|record| {
                    let counter = (Some(record.index) == mine).then_some(record.counter);
                    record
                        .edits
                        .iter()
                        .map(move |edited| (record.index, counter, edited.ops.as_slice()))
                })
                .collect();
            self.landed(&landed, Vec::new(), router)?;
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Issued
    pub fn issued(
        &mut self,
        (from, to): (Version, Version),
        writer: Writer,
        folded: &dyn Fn(i64) -> bool,
    ) -> Result<Vec<i64>, StorageError> {
        let (Some(own), None) = (self.own, &self.raw) else {
            return Ok(Vec::new());
        };
        let Some(folds) = to
            .counter
            .checked_sub(from.counter)
            .and_then(|folds| usize::try_from(folds).ok())
            .filter(|folds| *folds > 0)
        else {
            return Ok(Vec::new());
        };
        let mut sent: Vec<(Landed, Sip)> = Vec::new();
        for (counter, record) in self
            .records
            .iter()
            .take_while(|(_, record)| record.stage.phase() == Phase::Sent)
        {
            if record.stage.retracted() || folded(counter) {
                continue;
            }
            if sent.len() == folds {
                break;
            }
            let landed = Landed {
                writer: self.owners.writer_of(counter).unwrap_or(writer),
                index: own,
                counter,
                edits: vec![Edited {
                    address: Vec::new(),
                    ops: record.row().to_vec(),
                }],
                rank: None,
            };
            sent.push((landed, Sip::new(Domain::VERSION_KEY, &record.mutation().id)));
        }
        if sent.len() != folds {
            return Ok(Vec::new());
        }
        let mut router = self.view.router.clone();
        let mut reader = Headed {
            view: &mut self.view,
            over: FxHashMap::default(),
            failed: None,
        };
        let mut version = from;
        let mut wrote: Vec<Vec<(Inc, u32)>> = Vec::with_capacity(folds);
        for (landed, sip) in &sent {
            let stepped = step(router, &self.maps, &mut reader, landed, version.counter);
            let Some(folded) = stepped else {
                return reader.failed.map_or_else(|| Ok(Vec::new()), Err);
            };
            let entries: Vec<(Inc, u32)> = folded
                .chunks
                .iter()
                .map(|chunk| {
                    (
                        chunk.inc,
                        u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX),
                    )
                })
                .collect();
            version = imprint(sip, version, landed, &entries)?;
            wrote.push(entries);
            router = folded.router;
            reader
                .over
                .extend(folded.chunks.into_iter().map(|chunk| (chunk.inc, chunk)));
        }
        if version != to {
            return Ok(Vec::new());
        }
        let folds: Vec<Answered<'_>> = sent
            .iter()
            .zip(&wrote)
            .zip(from.counter + 1..)
            .map(|(((landed, _), entries), version)| Answered {
                records: std::slice::from_ref(landed),
                entries,
                version: u32::try_from(version).unwrap_or(u32::MAX),
            })
            .collect();
        self.followed(&folds, Some(own))?;
        Ok(sent.iter().map(|(landed, _)| landed.counter).collect())
    }
}

/// docs/spec/fields/log.yaml, Issued
fn step(
    router: Router,
    maps: &Maps,
    reader: &mut Headed<'_>,
    landed: &Landed,
    from: u64,
) -> Option<Folded> {
    let mut fold = Fold::new(Content::Text, router, maps, reader);
    for edited in &landed.edits {
        if !matches!(fold.record(&edited.ops, &[landed.index]), Ok(None)) {
            return None;
        }
    }
    let version = u32::try_from(from + 1).ok()?;
    fold.finish_under(&mut Split::Never, version)
        .ok()
        .filter(|folded| folded.maps.is_empty())
}

/// docs/spec/fields/log.yaml, Issued
fn imprint(
    sip: &Sip,
    from: Version,
    landed: &Landed,
    entries: &[(Inc, u32)],
) -> Result<Version, StorageError> {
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
    let mut wrote = value::Writer::new();
    wrote.count(entries.len());
    for (inc, chars) in entries {
        wrote.u32(*inc);
        wrote.u32(*chars);
    }
    let mut out = value::Writer::sipping(sip);
    out.u64(from.counter);
    out.bytes(&from.nonce.to_be_bytes());
    out.u32(landed.index);
    out.bytes(&rows.sipped());
    out.bytes(&wrote.finish());
    Ok(Version {
        counter: from.counter + 1,
        nonce: u64::from_be_bytes(out.sipped()),
    })
}

fn fold(
    router: Router,
    maps: &Maps,
    reader: &mut Headed<'_>,
    records: &[Landed],
    (next, version): (&mut Inc, u32),
) -> Result<Folded, sequence::Error> {
    let mut fold = Fold::new(Content::Text, router, maps, reader);
    for record in records {
        fold.ranked(record.rank);
        for edited in &record.edits {
            if let Some(refused) = fold.record(&edited.ops, &[record.index])? {
                return Err(refused);
            }
        }
    }
    fold.finish(&BOUND, next, version)
}
