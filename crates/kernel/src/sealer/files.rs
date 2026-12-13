//! docs/spec/fields/sealed.yaml, File, Attached, Served

use std::collections::BTreeSet;

use binding::Failure;
use seal::{Bound, Entropy, HANDLE, Key, Stream};
use storage::{CHUNK_ROOM, EmbeddedStore, FileMetadata, IdMappingContent, SEALED, StorageError};
use value::{Digest, RowId, Value};

use super::keys::Unopened;
use super::{Attachment, Sealer, Unsealed, hosted, refused, sealed, unheld, unsealed_of};

/// docs/spec/sync/sealer.yaml, Streamed
const HEADER: usize = 10 + HANDLE + seal::NONCE;

/// docs/spec/fields/sealed.yaml, Served
type Audiences = Vec<((String, String), Vec<(String, String)>)>;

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
        store: &EmbeddedStore,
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
        store: &EmbeddedStore,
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

/// docs/spec/sync/sealer.yaml, Streamed; docs/spec/fields/sealed.yaml, Suited
fn header(bytes: &[u8], metadata: &FileMetadata) -> Result<Option<(u32, [u8; HANDLE])>, Unread> {
    match seal::sealed_under(bytes) {
        Ok(under) => Ok(Some(under)),
        Err(seal::SealError::Unsuited(suite)) => Err(Unread::Refused(sealed(
            "unsuited",
            &format!(
                "file {} is sealed under suite {suite}, which this version does not read",
                metadata.storage_id
            ),
        ))),
        Err(_) => Ok(None),
    }
}

impl Sealer {
    /// docs/spec/fields/sealed.yaml, File; docs/spec/sync/sealer.yaml, Declared
    pub(crate) fn filed(&self) -> BTreeSet<String> {
        self.fields
            .iter()
            .filter(|(_, fields)| fields.iter().any(|field| field.file))
            .map(|(table, _)| table.clone())
            .collect()
    }

    /// docs/spec/fields/sealed.yaml, Attached
    pub(crate) fn filing(&self) -> bool {
        self.fields.values().flatten().any(|field| field.file)
    }

    /// docs/spec/fields/sealed.yaml, Attached; docs/spec/storage/lifecycle.yaml, Stepped
    pub(crate) fn attach_all(
        &mut self,
        store: &EmbeddedStore,
        entropy: &mut Entropy,
        attaching: &[Attachment],
    ) -> Result<(), Unsealed> {
        for each in attaching {
            let mut attached = Ok(());
            let mut broken = crate::broken::Broken::default();
            let slot = storage::Owed::Fresh(());
            let exit = broken.asked_step(
                store,
                crate::broken::Asked::Somebody,
                slot,
                &mut (),
                |(), (), _| {
                    attached = self.attach(
                        store,
                        entropy,
                        &each.id,
                        (&each.audience.0, &each.audience.1),
                        (&each.place.0, &each.place.1),
                    );
                    Ok(())
                },
            );
            match exit {
                crate::broken::Took::Landed((), ()) => attached?,
                crate::broken::Took::Answer(error) => return Err(Failure::from(error).into()),
                crate::broken::Took::Owed(_)
                | crate::broken::Took::Refused { .. }
                | crate::broken::Took::Broke => {
                    return Err(Failure::from(StorageError::Ended).into());
                }
            }
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Attached
    fn attach(
        &mut self,
        store: &EmbeddedStore,
        entropy: &mut Entropy,
        id: &str,
        audience: (&str, &str),
        place: (&str, &str),
    ) -> Result<(), Unsealed> {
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
                    loading: self.online,
                });
            }
            return Err(
                refused("EMBEDDED_INVALID_ARGUMENT", &format!("File {id} not found")).into(),
            );
        };
        if store.file().unnamed(&local).map_err(Failure::from)? {
            return self.seal_file(store, entropy, &metadata, audience, place);
        }
        match self.opened_under(store, &metadata, (audience, place)) {
            Ok(Some(_)) => Ok(()),
            Err(Unread::Refused(failure)) => Err(failure.into()),
            Ok(None) => Err(refused(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!(
                    "file {id} is named plain or sealed elsewhere, so it cannot be sealed as {}.{}",
                    place.0, place.1
                ),
            )
            .into()),
            Err(Unread::Unloaded) => Err(Unsealed {
                failure: Box::new(unheld(&format!(
                    "file {id}'s audience keys are not answered yet"
                ))),
                loading: self.online,
            }),
        }
    }

    /// docs/spec/sync/sealer.yaml, Streamed
    fn seal_file(
        &mut self,
        store: &EmbeddedStore,
        entropy: &mut Entropy,
        metadata: &FileMetadata,
        audience: (&str, &str),
        place: (&str, &str),
    ) -> Result<(), Unsealed> {
        let asking = self.online;
        let keying = self.keying;
        let keys = self.held.keys_mut().ok_or_else(|| Unsealed {
            failure: Box::new(unheld(
                "this device holds no key of the signed-in user's account",
            )),
            loading: asking || keying,
        })?;
        let (bound, generation, key) = keys
            .sealing(
                entropy,
                audience,
                place,
                &|table, row| super::hosted(store, table, row),
                asking,
            )
            .map_err(|unsealed| unsealed_of(&unsealed, audience.0, audience.1))?;
        let size = u64::try_from(metadata.size).map_err(|_| oversized())?;
        let chunks = Stream::chunks(size).map_err(|_| oversized())?;
        let stream = Stream::seal(&bound, entropy, generation, &key).map_err(|_| oversized())?;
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
        let stage = store.stage().open().map_err(Failure::from)?;
        let written = Self::stream_file(store, &stream, &body, chunks, metadata, stage.stage)
            .and_then(|()| store.file().seal(&metadata.storage_id, stage.stage));
        if let Err(error) = written {
            store.stage().discard(stage.stage);
            return Err(Failure::from(error).into());
        }
        Ok(())
    }

    fn stream_file(
        store: &EmbeddedStore,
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

    /// docs/spec/fields/sealed.yaml, Attached
    #[inline(never)]
    pub(crate) fn name(
        &mut self,
        store: &EmbeddedStore,
        sealed_args: &[&str],
        args: &Value,
    ) -> Result<Vec<String>, Failure> {
        let Value::Object(object) = args else {
            return Ok(Vec::new());
        };
        let mut named = Vec::new();
        for (name, value) in object.iter() {
            if sealed_args.contains(&name) {
                continue;
            }
            value.held_minted(&mut |id| {
                if matches!(
                    RowId::decode(id),
                    Some(RowId::Minted {
                        table: "_storage",
                        ..
                    })
                ) {
                    named.push(id.to_owned());
                }
            });
        }
        let mut naming = Vec::new();
        for id in named {
            if store.file().unnamed(&id).map_err(Failure::from)? {
                naming.push(id);
                continue;
            }
            let Some(metadata) = store.file().read(&id).map_err(Failure::from)? else {
                continue;
            };
            if metadata.content_type.as_deref() != Some(SEALED) {
                continue;
            }
            if let Ok(Some(_)) = self.opening(store, &metadata) {
                return Err(refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!(
                        "file {id} is sealed: name it only in a sealed argument of its audience"
                    ),
                ));
            }
        }
        Ok(naming)
    }

    /// docs/spec/fields/sealed.yaml, Attached; docs/spec/storage/lifecycle.yaml, Stepped
    pub(crate) fn name_all(store: &EmbeddedStore, naming: &[String]) -> Result<(), Failure> {
        for id in naming {
            let mut broken = crate::broken::Broken::default();
            let slot = storage::Owed::Fresh(());
            let exit = broken.asked_step(
                store,
                crate::broken::Asked::Somebody,
                slot,
                &mut (),
                |(), (), _| store.file().name(id),
            );
            match exit {
                crate::broken::Took::Landed((), _) => {}
                crate::broken::Took::Answer(error) => return Err(error.into()),
                crate::broken::Took::Owed(_)
                | crate::broken::Took::Refused { .. }
                | crate::broken::Took::Broke => return Err(Failure::from(StorageError::Ended)),
            }
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Served
    pub(crate) fn opening(
        &mut self,
        store: &EmbeddedStore,
        metadata: &FileMetadata,
    ) -> Result<Option<Plain>, Unread> {
        if metadata.content_type.as_deref() != Some(SEALED) || !self.filing() {
            return Ok(None);
        }
        let Some((mut envelope, prefix)) = self.envelope(store, metadata)? else {
            return Ok(None);
        };
        let Some((at, handle)) = header(&prefix, metadata)? else {
            return Ok(None);
        };
        let audiences = self.audiences(store, metadata, (at, handle))?;
        if audiences.is_empty() {
            return Ok(None);
        }
        let found = (at, handle);
        match self.under(store, &mut envelope, &prefix, found, &audiences)? {
            Some(opening) => Ok(Some(opening)),
            None => Err(Unread::Refused(sealed(
                "forged",
                &format!("file {} does not authenticate", metadata.storage_id),
            ))),
        }
    }

    /// docs/spec/fields/sealed.yaml, Served
    fn opened_under(
        &mut self,
        store: &EmbeddedStore,
        metadata: &FileMetadata,
        (audience, place): ((&str, &str), (&str, &str)),
    ) -> Result<Option<Plain>, Unread> {
        if metadata.content_type.as_deref() != Some(SEALED) {
            return Ok(None);
        }
        let Some((mut envelope, prefix)) = self.envelope(store, metadata)? else {
            return Ok(None);
        };
        let Some((at, handle)) = header(&prefix, metadata)? else {
            return Ok(None);
        };
        let audiences = vec![(
            (audience.0.to_owned(), audience.1.to_owned()),
            vec![(place.0.to_owned(), place.1.to_owned())],
        )];
        self.under(store, &mut envelope, &prefix, (at, handle), &audiences)
    }

    /// docs/spec/sync/sealer.yaml, Streamed
    #[expect(
        clippy::unused_self,
        reason = "one receiver reads the store's envelopes, beside the keys that open them"
    )]
    fn envelope(
        &self,
        store: &EmbeddedStore,
        metadata: &FileMetadata,
    ) -> Result<Option<(Envelope, Vec<u8>)>, Unread> {
        let Some(body) = store
            .file()
            .body(&metadata.sha256)
            .map_err(|error| Unread::Refused(Failure::from(error)))?
        else {
            return Ok(None);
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
            return Ok(None);
        }
        Ok(Some((envelope, prefix)))
    }

    /// docs/spec/fields/sealed.yaml, Served
    fn audiences(
        &mut self,
        store: &EmbeddedStore,
        metadata: &FileMetadata,
        (at, handle): (u32, [u8; HANDLE]),
    ) -> Result<Audiences, Unread> {
        let own = self.held.keys_mut().and_then(|keys| keys.own(at, handle));
        if let Some(audience) = own {
            let places = self
                .fields
                .iter()
                .flat_map(|(table, fields)| {
                    fields
                        .iter()
                        .filter(|field| field.file && field.table == audience.0)
                        .map(move |field| (table.clone(), field.name.clone()))
                })
                .collect();
            return Ok(vec![(audience, places)]);
        }
        let failed = |error: StorageError| Unread::Refused(error.into());
        let hosted_id = match RowId::decode(&metadata.storage_id) {
            Some(RowId::Hosted { .. }) => Some(metadata.storage_id.clone()),
            Some(row) => store
                .id()
                .mapping("_storage", row)
                .map_err(failed)?
                .and_then(|mapping| match mapping.mapping {
                    IdMappingContent::Mapped { convex_id } => Some(convex_id),
                    IdMappingContent::Local | IdMappingContent::Deleted { .. } => None,
                }),
            None => None,
        };
        let Some(hosted_id) = hosted_id else {
            return Ok(Vec::new());
        };
        let Some(holder) = store.file().holder(&hosted_id).map_err(failed)? else {
            return Ok(Vec::new());
        };
        let Some(fields) = self.fields.get(&holder.table) else {
            return Ok(Vec::new());
        };
        let row = RowId::decode(&holder.server_document_id)
            .map(|row| store.id().resolve(&holder.table, row))
            .transpose()
            .map_err(failed)?
            .map_or_else(
                || holder.server_document_id.clone(),
                storage::Locus::into_id,
            );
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
        for field in fields.iter().filter(|field| field.file) {
            if !names(doc.get(&field.name)) {
                continue;
            }
            let Some(row) = doc
                .get(&field.audience)
                .and_then(Value::as_str)
                .and_then(|row| hosted(store, &field.table, row))
            else {
                continue;
            };
            audiences.push((
                (field.table.clone(), row),
                vec![(holder.table.clone(), field.name.clone())],
            ));
        }
        Ok(audiences)
    }

    /// docs/spec/fields/sealed.yaml, Served
    fn under(
        &mut self,
        store: &EmbeddedStore,
        envelope: &mut Envelope,
        prefix: &[u8],
        (at, handle): (u32, [u8; HANDLE]),
        audiences: &Audiences,
    ) -> Result<Option<Plain>, Unread> {
        let online = self.online;
        let Some(keys) = self.held.keys_mut() else {
            return Err(if self.keying {
                Unread::Unloaded
            } else {
                Unread::Refused(unheld(
                    "this device holds no key of the signed-in user's account",
                ))
            });
        };
        let mut last = Vec::new();
        let mut opened = None;
        let mut failed = None;
        let mut loading = false;
        let mut waiting = None;
        let mut unsuited = None;
        for ((table, row), places) in audiences {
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
            let found = keys.sender((table, row), at, handle, online, &mut opens);
            if let Some(error) = failed.take() {
                return Err(Unread::Refused(Failure::from(error)));
            }
            match found {
                Ok(()) => return Ok(opened),
                Err(Unopened::Unloaded) => loading = true,
                Err(Unopened::Unheld(what)) => {
                    waiting.get_or_insert_with(|| {
                        format!("this device holds no {what} of audience {table}.{row}")
                    });
                }
                Err(Unopened::Unsuited(suite)) => {
                    unsuited.get_or_insert_with(|| {
                        format!(
                            "a file of audience {table}.{row} is sealed under suite {suite}, which this version does not read"
                        )
                    });
                }
                Err(Unopened::Forged) => {}
            }
        }
        if loading {
            self.file_waited = true;
            return Err(Unread::Unloaded);
        }
        if let Some(what) = waiting {
            return Err(Unread::Refused(unheld(&what)));
        }
        if let Some(what) = unsuited {
            return Err(Unread::Refused(sealed("unsuited", &what)));
        }
        Ok(None)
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
