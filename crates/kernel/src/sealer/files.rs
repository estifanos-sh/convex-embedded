//! docs/spec/fields/sealed.yaml, File, Attached, Served

use std::collections::BTreeSet;

use binding::Failure;
use seal::{Bound, Entropy, HANDLE, Key, Stream, Under};
use storage::{CHUNK_ROOM, FileMetadata, StorageError};
use value::{Digest, RowId, Value};

use super::keys::Unopened;
use super::{Sealer, Unsealed, refused, sealed, unheld, unsealed_of};
use crate::handlers::Unready;

/// docs/spec/sync/sealer.yaml, Streamed
const HEADER: usize = 10 + HANDLE + seal::NONCE;

/// docs/spec/fields/sealed.yaml, Served, Bound
type Audience = ((String, String), Vec<(String, String)>);

/// docs/spec/fields/sealed.yaml, Served, Unkeyed
pub(crate) enum Unread {
    /// docs/spec/fields/sealed.yaml, Served, Unkeyed
    Unloaded,
    Refused(Failure),
}

/// docs/spec/sync/sealer.yaml, Streamed
struct Envelope {
    content: u64,
    size: u64,
    chunk: u64,
    held: Option<(u32, Vec<u8>)>,
}

impl Envelope {
    /// docs/spec/sync/sealer.yaml, Streamed
    fn read(
        &mut self,
        store: &storage::Step<'_>,
        mut at: u64,
        len: u64,
        out: &mut Vec<u8>,
    ) -> Result<bool, StorageError> {
        let end = at.saturating_add(len);
        if end > self.size {
            return Ok(false);
        }
        while at < end {
            let index = u32::try_from(at / self.chunk).map_err(|_| unread())?;
            let within = usize::try_from(at % self.chunk).map_err(|_| unread())?;
            if self.held.as_ref().is_none_or(|(held, _)| *held != index) {
                let mut bytes = self.held.take().map_or_else(Vec::new, |(_, bytes)| bytes);
                bytes.clear();
                bytes.resize(CHUNK_ROOM, 0);
                if !store
                    .file()
                    .read_chunk(self.content, index, &mut bytes, &mut |_, _| {})?
                {
                    return Ok(false);
                }
                self.held = Some((index, bytes));
            }
            let Some((_, bytes)) = &self.held else {
                return Ok(false);
            };
            let Some(chunk) = bytes.get(CHUNK_ROOM + within..) else {
                return Ok(false);
            };
            let take = usize::try_from(end - at)
                .unwrap_or(usize::MAX)
                .min(chunk.len());
            if take == 0 {
                return Ok(false);
            }
            out.extend_from_slice(&chunk[..take]);
            at += take as u64;
        }
        Ok(true)
    }
}

/// docs/spec/sync/sealer.yaml, Streamed
pub(crate) struct Plain {
    stream: Stream,
    envelope: Envelope,
    chunks: u32,
    size: u64,
    content_type: Option<String>,
    sealed: Vec<u8>,
}

impl Plain {
    pub(crate) const fn size(&self) -> u64 {
        self.size
    }

    pub(crate) fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    /// docs/spec/sync/sealer.yaml, Streamed
    pub(crate) fn length(&self, index: u32) -> Option<usize> {
        let start = u64::from(index) * self.envelope.chunk;
        (start < self.size)
            .then(|| usize::try_from((self.size - start).min(self.envelope.chunk)).ok())
            .flatten()
    }

    /// docs/spec/sync/sealer.yaml, Streamed
    pub(crate) fn read(
        &mut self,
        store: &storage::Step<'_>,
        index: u32,
        out: &mut Vec<u8>,
    ) -> Result<bool, StorageError> {
        let per = self.envelope.chunk / Stream::CHUNK as u64;
        let first = u64::from(index) * per;
        let start = first * Stream::CHUNK as u64;
        if start >= self.size {
            return Ok(false);
        }
        let last = (first + per).min(u64::from(self.chunks));
        let begun = out.len();
        for sealed in first..last {
            let sealed = u32::try_from(sealed).map_err(|_| unread())?;
            self.sealed.clear();
            if !self.envelope.read(
                store,
                self.stream.offset(sealed),
                Stream::SEALED as u64,
                &mut self.sealed,
            )? {
                out.truncate(begun);
                return Ok(false);
            }
            if self.stream.opened(sealed, &self.sealed, out).is_err() {
                out.truncate(begun);
                return Err(forged_chunk());
            }
        }
        let held = usize::try_from((self.size - start).min(self.envelope.chunk)).unwrap_or(0);
        out.truncate(begun + held);
        Ok(true)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unread() -> StorageError {
    StorageError::Invariant("a sealed file's envelope is past what the store addresses".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn forged_chunk() -> StorageError {
    StorageError::Unsatisfiable("a sealed file's chunk does not authenticate".to_owned())
}

/// docs/spec/fields/sealed.yaml, Served
type Enveloped = (Envelope, Vec<u8>, Under);

/// docs/spec/fields/sealed.yaml, Served, Unkeyed
enum Tried {
    Unnamed,
    Forged,
    Unsuited(String),
    Unheld(String),
    Unloaded,
    Opened(Box<Plain>),
}

impl Tried {
    const fn rank(&self) -> u8 {
        match self {
            Self::Unnamed => 0,
            Self::Forged => 1,
            Self::Unsuited(_) => 2,
            Self::Unheld(_) => 3,
            Self::Unloaded => 4,
            Self::Opened(_) => 5,
        }
    }

    fn meet(&mut self, next: Self) {
        if next.rank() > self.rank() {
            *self = next;
        }
    }
}

/// docs/spec/sync/sealer.yaml, Streamed; docs/spec/fields/sealed.yaml, Suited
fn header(bytes: &[u8], metadata: &FileMetadata) -> Result<Under, Unread> {
    seal::sealed_under(bytes).map_err(|error| match error {
        seal::SealError::Unsuited(suite) => Unread::Refused(sealed(
            "unsuited",
            &format!(
                "file {} is sealed under suite {suite}, which this version does not read",
                metadata.storage_id
            ),
        )),
        _ => Unread::Refused(sealed(
            "forged",
            &format!(
                "file {} is stated sealed and is no envelope",
                metadata.storage_id
            ),
        )),
    })
}

/// docs/spec/fields/sealed.yaml, Attached
pub(super) enum Attach {
    Held,
    Name(String),
    Seal(Box<Sealable>),
}

/// docs/spec/fields/sealed.yaml, Attached, File
pub(super) struct Sealable {
    metadata: FileMetadata,
    body: storage::FileBody,
    chunks: u32,
    bound: Bound,
    generation: u32,
    key: Key,
}

impl Sealer {
    /// docs/spec/fields/sealed.yaml, Attached
    fn file_unanswered(&self, id: &str) -> Unsealed {
        Unsealed {
            failure: Box::new(unheld(&format!(
                "file {id}'s audience keys are not answered yet"
            ))),
            unready: self.stance.online().then_some(Unready::Unlanded),
        }
    }

    /// docs/spec/fields/sealed.yaml, Attached
    pub(super) fn attach(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        id: &str,
        audience: (&str, &str),
        place: (&str, &str),
    ) -> Result<Attach, Unsealed> {
        let local = RowId::decode(id)
            .map(|row| store.id().resolve("_storage", row))
            .transpose()
            .map_err(Failure::from)?
            .map_or_else(|| id.to_owned(), storage::Locus::into_id);
        let Some(metadata) = store.file().read(&local).map_err(Failure::from)? else {
            if store
                .download()
                .read(&local)
                .map_err(Failure::from)?
                .is_some()
            {
                return Err(Unsealed {
                    failure: Box::new(unheld(&format!(
                        "file {id} is a sealed argument whose bytes this device does not hold yet"
                    ))),
                    unready: self.stance.online().then_some(Unready::Unlanded),
                });
            }
            return Err(
                refused("EMBEDDED_INVALID_ARGUMENT", &format!("File {id} not found")).into(),
            );
        };
        let unnamed = store.file().unnamed(&local).map_err(Failure::from)?;
        if self.keyless_row(store, audience)? {
            if unnamed {
                return Ok(Attach::Name(local));
            }
            // docs/spec/fields/sealed.yaml, Stated
            if metadata.sealed {
                return Err(refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!(
                        "file {id} is sealed, so it cannot be named in keyless audience {}",
                        audience.0
                    ),
                )
                .into());
            }
            return Ok(Attach::Held);
        }
        if unnamed {
            return self
                .sealable(store, entropy, metadata, audience, place)
                .map(|sealable| Attach::Seal(Box::new(sealable)));
        }
        match self.opened_under(store, &metadata, (audience, place)) {
            Ok(Some(_)) => Ok(Attach::Held),
            Err(Unread::Refused(failure)) => Err(failure.into()),
            Ok(None) => Err(refused(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!(
                    "file {id} is named plain or sealed elsewhere, so it cannot be sealed as {}.{}",
                    place.0, place.1
                ),
            )
            .into()),
            Err(Unread::Unloaded) => Err(self.file_unanswered(id)),
        }
    }

    /// docs/spec/fields/sealed.yaml, Attached; docs/spec/storage/lifecycle.yaml, Stepped
    pub(super) fn affix(
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        attach: Attach,
    ) -> Result<(), Failure> {
        let sealable = match attach {
            Attach::Held => return Ok(()),
            Attach::Name(local) => {
                return store.file().name(&local).map(drop).map_err(Failure::from);
            }
            Attach::Seal(sealable) => sealable,
        };
        let stream = Stream::seal(&sealable.bound, entropy, sealable.generation, &sealable.key)
            .map_err(|_| oversized())?;
        let stage = store.stage().open().map_err(Failure::from)?;
        let written = Self::stream_file(
            store,
            &stream,
            &sealable.body,
            sealable.chunks,
            &sealable.metadata,
            stage.stage,
        )
        .and_then(|()| {
            store
                .file()
                .seal(&sealable.metadata.storage_id, stage.stage)
        });
        if let Err(error) = written {
            store.stage().discard(stage.stage);
            return Err(Failure::from(error));
        }
        Ok(())
    }

    /// docs/spec/sync/sealer.yaml, Streamed
    fn sealable(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        metadata: FileMetadata,
        audience: (&str, &str),
        place: (&str, &str),
    ) -> Result<Sealable, Unsealed> {
        let asking = self.stance.online();
        let keying = self.stance.keying;
        let keys = self.held.keys_mut().ok_or_else(|| Unsealed {
            failure: Box::new(unheld(
                "this device holds no key of the signed-in user's account",
            )),
            unready: (asking || keying).then_some(Unready::Unlanded),
        })?;
        let resolved = super::resolved(store, keys, &[audience]).map_err(Failure::from)?;
        let (bound, generation, key) = super::draw(keys, store, |keys| {
            keys.sealing(
                entropy,
                audience,
                place,
                &|_, row| resolved.get(row).cloned(),
                asking,
            )
        })
        .map_err(Failure::from)?
        .map_err(|unsealed| unsealed_of(&unsealed, audience.0, audience.1))?;
        let size = u64::try_from(metadata.size).map_err(|_| oversized())?;
        let chunks = Stream::chunks(size).map_err(|_| oversized())?;
        let body = store
            .file()
            .body(&metadata.sha256)
            .map_err(Failure::from)?
            .ok_or_else(|| {
                refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("File {} not found", metadata.storage_id),
                )
            })?;
        Ok(Sealable {
            metadata,
            body,
            chunks,
            bound,
            generation,
            key,
        })
    }

    fn stream_file(
        store: &storage::Step<'_>,
        stream: &Stream,
        body: &storage::FileBody,
        chunks: u32,
        metadata: &FileMetadata,
        stage: u64,
    ) -> Result<(), StorageError> {
        let mut out = Vec::with_capacity(body.chunk + Stream::SEALED);
        out.extend_from_slice(stream.header());
        let mut plain = Vec::with_capacity(CHUNK_ROOM + body.chunk);
        let mut sealed = 0u32;
        let stored =
            u32::try_from(body.size.div_ceil(body.chunk.max(1) as u64)).map_err(|_| unread())?;
        for index in 0..stored {
            plain.clear();
            plain.resize(CHUNK_ROOM, 0);
            if !store
                .file()
                .read_chunk(body.content, index, &mut plain, &mut |_, _| {})?
            {
                return Err(StorageError::Ended);
            }
            for piece in plain[CHUNK_ROOM..].chunks(Stream::CHUNK) {
                stream
                    .chunk(sealed, piece, &mut out)
                    .map_err(|_| StorageError::Ended)?;
                sealed += 1;
                if out.len() >= body.chunk {
                    store.stage().append(stage, &out)?;
                    out.clear();
                }
            }
        }
        stream
            .last(
                chunks,
                body.size,
                metadata.content_type.as_deref(),
                &mut out,
            )
            .map_err(|_| StorageError::Ended)?;
        store.stage().append(stage, &out)
    }

    /// docs/spec/fields/sealed.yaml, Stated, Served
    pub(crate) fn opening(
        &mut self,
        store: &storage::Step<'_>,
        metadata: &FileMetadata,
        asked: &mut dyn FnMut(&str, &str),
    ) -> Result<Option<Plain>, Unread> {
        if !metadata.sealed {
            return Ok(None);
        }
        let (mut envelope, prefix, found) = self.envelope(store, metadata)?;
        self.unlocked()?;
        let mut tried = Tried::Unnamed;
        let own = self.own_audience(found);
        if own.is_empty() {
            let hosted_id = Self::hosted_file(store, metadata)?;
            let mut past = None;
            let mut met = BTreeSet::new();
            while let Some(file) = &hosted_id
                && let Some(holder) = store
                    .file()
                    .holder(file, past.as_ref())
                    .map_err(|error| Unread::Refused(error.into()))?
            {
                #[cfg(feature = "counters")]
                crate::OPENINGS
                    .asked
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let mut named = self.audiences(store, (metadata, file), &holder.member, asked)?;
                named.retain(|audience| met.insert(audience.clone()));
                self.under(store, &mut envelope, &prefix, found, &named, &mut tried)?;
                if matches!(tried, Tried::Opened(_)) {
                    break;
                }
                past = Some(holder);
            }
        } else {
            self.under(store, &mut envelope, &prefix, found, &own, &mut tried)?;
        }
        self.tried(tried, metadata)?.map(Some).ok_or_else(|| {
            Unread::Refused(sealed(
                "forged",
                &format!("file {} does not authenticate", metadata.storage_id),
            ))
        })
    }

    /// docs/spec/fields/sealed.yaml, Served
    fn opened_under(
        &mut self,
        store: &storage::Step<'_>,
        metadata: &FileMetadata,
        (audience, place): ((&str, &str), (&str, &str)),
    ) -> Result<Option<Plain>, Unread> {
        if !metadata.sealed {
            return Ok(None);
        }
        let (mut envelope, prefix, found) = self.envelope(store, metadata)?;
        let audiences = vec![(
            (audience.0.to_owned(), audience.1.to_owned()),
            vec![(place.0.to_owned(), place.1.to_owned())],
        )];
        let mut tried = Tried::Unnamed;
        self.under(store, &mut envelope, &prefix, found, &audiences, &mut tried)?;
        self.tried(tried, metadata)
    }

    /// docs/spec/sync/sealer.yaml, Streamed
    #[expect(
        clippy::unused_self,
        reason = "one receiver reads the store's envelopes, beside the keys that open them"
    )]
    fn envelope(
        &self,
        store: &storage::Step<'_>,
        metadata: &FileMetadata,
    ) -> Result<Enveloped, Unread> {
        let Some(body) = store
            .file()
            .body(&metadata.sha256)
            .map_err(|error| Unread::Refused(Failure::from(error)))?
        else {
            return Err(Unread::Unloaded);
        };
        let mut envelope = Envelope {
            content: body.content,
            size: body.size,
            chunk: body.chunk as u64,
            held: None,
        };
        let mut prefix = Vec::with_capacity(HEADER);
        let length = (HEADER as u64).min(body.size);
        if !envelope
            .read(store, 0, length, &mut prefix)
            .map_err(|error| Unread::Refused(Failure::from(error)))?
        {
            return Err(Unread::Unloaded);
        }
        let found = header(&prefix, metadata)?;
        Ok((envelope, prefix, found))
    }

    /// docs/spec/fields/sealed.yaml, Served
    fn own_audience(&mut self, under: Under) -> Vec<Audience> {
        let own = |keys: &mut super::keys::Keys| keys.own(under.generation, under.handle);
        let Some(audience) = self.held.keys_mut().and_then(own) else {
            return Vec::new();
        };
        let places: Vec<(String, String)> = self
            .fields
            .iter()
            .flat_map(|(table, fields)| {
                fields
                    .iter()
                    .filter(|field| field.file && field.table == audience.0)
                    .map(move |field| (table.clone(), field.name.clone()))
            })
            .collect();
        if places.is_empty() {
            return Vec::new();
        }
        vec![(audience, places)]
    }

    /// docs/spec/fields/sealed.yaml, Served
    fn hosted_file(
        store: &storage::Step<'_>,
        metadata: &FileMetadata,
    ) -> Result<Option<String>, Unread> {
        Ok(match RowId::decode(&metadata.storage_id) {
            Some(RowId::Hosted { .. }) => Some(metadata.storage_id.clone()),
            Some(row) => store
                .id()
                .mapping("_storage", row)
                .map_err(|error| Unread::Refused(error.into()))?
                .and_then(|mapping| mapping.mapping.hosted().map(str::to_owned)),
            None => None,
        })
    }

    /// docs/spec/fields/sealed.yaml, Served
    fn audiences(
        &self,
        store: &storage::Step<'_>,
        (metadata, hosted_id): (&FileMetadata, &str),
        holder: &storage::RemoteMember,
        asked: &mut dyn FnMut(&str, &str),
    ) -> Result<Vec<Audience>, Unread> {
        let failed = |error: StorageError| Unread::Refused(error.into());
        let fields: Vec<_> = self
            .fields
            .get(&holder.table)
            .into_iter()
            .flatten()
            .filter(|field| field.file)
            .collect();
        if fields.is_empty() {
            return Ok(Vec::new());
        }
        let row = RowId::decode(&holder.server_document_id)
            .map(|row| store.id().resolve(&holder.table, row))
            .transpose()
            .map_err(failed)?
            .map_or_else(
                || holder.server_document_id.clone(),
                storage::Locus::into_id,
            );
        asked(&holder.table, &row);
        let Some(Value::Object(doc)) = store.doc().image(&holder.table, &row).map_err(failed)?
        else {
            return Ok(Vec::new());
        };
        let names = |value: Option<&Value>| {
            value
                .and_then(Value::as_str)
                .is_some_and(|named| named == hosted_id || named == metadata.storage_id)
        };
        let mut audiences = Vec::new();
        for field in fields {
            if !names(doc.get(&field.name)) {
                continue;
            }
            let row = match doc.get(&field.audience).and_then(Value::as_str) {
                Some(row) => super::named(store, &field.table, row)
                    .map_err(|error| Unread::Refused(error.into()))?,
                None => None,
            };
            let Some(row) = row else {
                continue;
            };
            audiences.push((
                (field.table.clone(), row),
                vec![(holder.table.clone(), field.name.clone())],
            ));
        }
        Ok(audiences)
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed
    fn unlocked(&mut self) -> Result<&mut super::keys::Keys, Unread> {
        let keying = self.stance.keying;
        self.held.keys_mut().ok_or_else(|| {
            if keying {
                Unread::Unloaded
            } else {
                Unread::Refused(unheld(
                    "this device holds no key of the signed-in user's account",
                ))
            }
        })
    }

    /// docs/spec/fields/sealed.yaml, Served
    fn under(
        &mut self,
        store: &storage::Step<'_>,
        envelope: &mut Envelope,
        prefix: &[u8],
        found: Under,
        audiences: &[Audience],
        tried: &mut Tried,
    ) -> Result<(), Unread> {
        let online = self.stance.online();
        let keys = self.unlocked()?;
        let mut last = Vec::new();
        let mut opened = None;
        let mut failed = None;
        let mut lacking = Vec::new();
        for ((table, row), places) in audiences {
            #[cfg(feature = "counters")]
            crate::OPENINGS
                .tried
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let mut opens = |root: &Digest, key: &Key| {
                for (table, field) in places {
                    let Ok(bound) = Bound::new(root, table, field) else {
                        continue;
                    };
                    let Ok(stream) = Stream::open(&bound, key, prefix) else {
                        continue;
                    };
                    let header = stream.header().len() as u64;
                    let Some(body) = envelope.size.checked_sub(header) else {
                        continue;
                    };
                    let Ok(chunks) = u32::try_from(body / Stream::SEALED as u64) else {
                        continue;
                    };
                    last.clear();
                    match envelope.read(
                        store,
                        stream.offset(chunks),
                        body % Stream::SEALED as u64,
                        &mut last,
                    ) {
                        Ok(true) => {}
                        Ok(false) => continue,
                        Err(error) => {
                            failed = Some(error);
                            return false;
                        }
                    }
                    if let Ok((size, content_type)) = stream.described(chunks, &last) {
                        opened = Some(Plain {
                            stream,
                            envelope: Envelope {
                                content: envelope.content,
                                size: envelope.size,
                                chunk: envelope.chunk,
                                held: envelope.held.take(),
                            },
                            chunks,
                            size,
                            content_type,
                            sealed: Vec::with_capacity(Stream::SEALED),
                        });
                        return true;
                    }
                }
                false
            };
            let found = keys.sender((table, row), found, online, &mut opens);
            if let Some(error) = failed.take() {
                return Err(Unread::Refused(Failure::from(error)));
            }
            tried.meet(match found {
                Ok(()) => opened
                    .take()
                    .map_or(Tried::Forged, |opened| Tried::Opened(Box::new(opened))),
                Err(Unopened::Unloaded) => Tried::Unloaded,
                Err(Unopened::Unheld(what)) => Tried::Unheld(format!(
                    "this device holds no {what} of audience {table}.{row}"
                )),
                Err(Unopened::Unsuited(suite)) => Tried::Unsuited(format!(
                    "a file of audience {table}.{row} is sealed under suite {suite}, which this version does not read"
                )),
                Err(Unopened::Forged) => Tried::Forged,
                Err(Unopened::Lacked(under)) => {
                    lacking.push((table.clone(), row.clone(), under));
                    Tried::Forged
                }
            });
            if matches!(tried, Tried::Opened(_)) {
                break;
            }
        }
        self.lacking.extend(lacking);
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Served, Unkeyed
    fn tried(&mut self, tried: Tried, metadata: &FileMetadata) -> Result<Option<Plain>, Unread> {
        match tried {
            Tried::Unnamed => Err(Unread::Refused(unheld(&format!(
                "this device holds no row that names file {} in a sealed field",
                metadata.storage_id
            )))),
            Tried::Forged => Ok(None),
            Tried::Unsuited(what) => Err(Unread::Refused(sealed("unsuited", &what))),
            Tried::Unheld(what) => Err(Unread::Refused(unheld(&what))),
            Tried::Unloaded => {
                self.file_waited = true;
                Err(Unread::Unloaded)
            }
            Tried::Opened(opened) => Ok(Some(*opened)),
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn oversized() -> Failure {
    let mut failure = Failure::coded(
        "EMBEDDED_INADMISSIBLE",
        "a sealed file past 2^32 chunks of 64 KiB",
    );
    failure.refusal = Some("limitExceeded".to_owned());
    failure
}
