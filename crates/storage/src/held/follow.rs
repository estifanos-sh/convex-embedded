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
    fn sent(
        &self,
        own: u32,
        writer: Writer,
        pushes: usize,
        folded: &dyn Fn(i64) -> bool,
    ) -> Vec<(Vec<Landed>, Vec<Sip>)> {
        let mut sent: Vec<(Vec<Landed>, Vec<Sip>)> = Vec::new();
        let mut through = i64::MIN;
        for (counter, record) in self
            .records
            .iter()
            .take_while(|(_, record)| record.stage.phase() == Phase::Sent)
        {
            if record.stage.retracted() || folded(counter) {
                continue;
            }
            if counter > through {
                if sent.len() == pushes {
                    break;
                }
                through = record.through();
                sent.push((Vec::new(), Vec::new()));
            }
            if let Some((records, sips)) = sent.last_mut() {
                records.push(Landed {
                    writer: self.owners.writer_of(counter).unwrap_or(writer),
                    index: own,
                    counter,
                    edits: vec![Edited {
                        address: Vec::new(),
                        ops: record.row().to_vec(),
                    }],
                    rank: None,
                });
                sips.push(Sip::new(Domain::VERSION_KEY, &record.mutation().id));
            }
        }
        sent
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
        let sent = self.sent(own, writer, folds, folded);
        let Some(((records, sips), earlier)) = sent.split_last().filter(|_| sent.len() == folds)
        else {
            return Ok(Vec::new());
        };
        let mut router = self.view.router.clone();
        let mut reader = Headed {
            view: &mut self.view,
            over: FxHashMap::default(),
            failed: None,
        };
        let mut version = from;
        let mut wrote: Vec<Vec<(Inc, u32)>> = Vec::with_capacity(folds);
        for (records, sips) in earlier {
            let (Some(key), Some(folded)) = (
                sips.first(),
                step(router, &self.maps, &mut reader, records, version.counter),
            ) else {
                return reader.failed.map_or_else(|| Ok(Vec::new()), Err);
            };
            let entries = entries(&folded);
            let mut run = begun(key, version, own);
            for (landed, sip) in records.iter().zip(sips) {
                run = linked(key, run, &rows(sip, landed)?);
            }
            version = issued(key, (run, records.len()), version, &entries);
            wrote.push(entries);
            router = folded.router;
            reader
                .over
                .extend(folded.chunks.into_iter().map(|chunk| (chunk.inc, chunk)));
        }
        let ended = ended(
            (version, to),
            own,
            router.clone(),
            &self.maps,
            &mut reader,
            (records, sips),
        )?;
        let (Some(key), Some((run, taken))) = (sips.first(), ended) else {
            return reader.failed.map_or_else(|| Ok(Vec::new()), Err);
        };
        let taken = records.get(..taken).unwrap_or_default();
        let Some(folded) = step(router, &self.maps, &mut reader, taken, version.counter) else {
            return reader.failed.map_or_else(|| Ok(Vec::new()), Err);
        };
        let last = entries(&folded);
        if issued(key, (run, taken.len()), version, &last) != to {
            return Ok(Vec::new());
        }
        wrote.push(last);
        let landed: Vec<&[Landed]> = earlier
            .iter()
            .map(|(records, _)| records.as_slice())
            .chain([taken])
            .collect();
        let folds: Vec<Answered<'_>> = landed
            .iter()
            .zip(&wrote)
            .zip(from.counter + 1..)
            .map(|((records, entries), version)| Answered {
                records,
                entries,
                version: u32::try_from(version).unwrap_or(u32::MAX),
            })
            .collect();
        self.followed(&folds, Some(own))?;
        Ok(landed
            .iter()
            .flat_map(|records| records.iter().map(|landed| landed.counter))
            .collect())
    }
}

/// docs/spec/fields/log.yaml, Issued
fn ended(
    (from, to): (Version, Version),
    index: u32,
    mut router: Router,
    maps: &Maps,
    reader: &mut Headed<'_>,
    (sent, sips): (&[Landed], &[Sip]),
) -> Result<Option<([u8; 8], usize)>, StorageError> {
    let Some(key) = sips.first() else {
        return Ok(None);
    };
    let mut run = begun(key, from, index);
    let mut laid: Vec<(Inc, Option<Chunk>)> = Vec::new();
    let mut written: Vec<(Inc, u32)> = Vec::new();
    let mut ended = None;
    for (at, (landed, sip)) in sent.iter().zip(sips).enumerate() {
        let alone = std::slice::from_ref(landed);
        let Some(folded) = step(router, maps, reader, alone, from.counter) else {
            break;
        };
        run = linked(key, run, &rows(sip, landed)?);
        for (inc, chars) in entries(&folded) {
            match written.binary_search_by_key(&inc, |(inc, _)| *inc) {
                Ok(at) => written[at].1 = chars,
                Err(at) => written.insert(at, (inc, chars)),
            }
        }
        router = folded.router;
        for chunk in folded.chunks {
            laid.push((chunk.inc, reader.over.insert(chunk.inc, chunk)));
        }
        if issued(key, (run, at + 1), from, &written) == to {
            ended = Some((run, at + 1));
            break;
        }
    }
    for (inc, before) in laid.into_iter().rev() {
        match before {
            Some(chunk) => reader.over.insert(inc, chunk),
            None => reader.over.remove(&inc),
        };
    }
    Ok(ended)
}

/// docs/spec/fields/log.yaml, Issued
fn step(
    router: Router,
    maps: &Maps,
    reader: &mut Headed<'_>,
    records: &[Landed],
    from: u64,
) -> Option<Folded> {
    let mut fold = Fold::new(Content::Text, router, maps, reader);
    for landed in records {
        for edited in &landed.edits {
            if !matches!(fold.record(&edited.ops, &[landed.index]), Ok(None)) {
                return None;
            }
        }
    }
    let version = u32::try_from(from + 1).ok()?;
    fold.finish_under(&mut Split::Never, version)
        .ok()
        .filter(|folded| folded.maps.is_empty())
}

/// docs/spec/fields/log.yaml, Issued
fn entries(folded: &Folded) -> Vec<(Inc, u32)> {
    let mut entries: Vec<(Inc, u32)> = folded
        .chunks
        .iter()
        .map(|chunk| {
            (
                chunk.inc,
                u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX),
            )
        })
        .collect();
    entries.sort_unstable_by_key(|(inc, _)| *inc);
    entries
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
    entries: &[(Inc, u32)],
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
