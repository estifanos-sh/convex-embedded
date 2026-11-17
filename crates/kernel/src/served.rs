//! A device pack a development server serves, placed by the core before it installs it: each file
//! the directory does not hold streams in through the performer's `download` effect, the transfer
//! file storage uses, into a part that is verified against its digest name and only then renamed
//! to it (`pack::Install`), one file at a time. The manifest streams first and is verified under
//! the application's key before any section is fetched, and is renamed last, so a directory
//! holding it holds every section it names (docs/spec/runtime/pack/signing.yaml, Verify).

use std::collections::VecDeque;

use binding::{CoreEffect, Failure, PackFile};
use remote::Lent;
use rustc_hash::FxHashSet;

use crate::handlers::{Root, refused};
use crate::{Core, Time, failed, operations};

/// The store's unit a download fills without a copy; a part takes any piece it is handed.
const CHUNK: u32 = 64 * 1024;

pub(crate) struct Served {
    call: u32,
    root: Root,
    install: pack::Install,
    /// The files still to place, the manifest first.
    files: VecDeque<PackFile>,
    /// The manifest's file, fetched and verified, renamed once every section is placed.
    manifest: Option<pack::Part>,
    /// Every file the pack names, which a placing keeps.
    named: FxHashSet<String>,
    current: Option<Current>,
}

struct Current {
    op: u32,
    file: PackFile,
    part: pack::Part,
    refused: Option<pack::Error>,
    /// The manifest's bytes as they arrive, read once whole; `None` for a section.
    manifest: Option<Vec<u8>>,
}

impl Served {
    pub(crate) fn op(&self) -> Option<u32> {
        self.current.as_ref().map(|current| current.op)
    }
}

impl Core {
    /// Installs the pack whose manifest is `root` once the `files` a development server serves are
    /// placed beside it.
    pub(crate) fn pack(&mut self, now: Time, call: u32, root: Root, files: Vec<PackFile>) {
        if self.served.is_some() {
            return self.outbox.settle(call, failed(&busy()));
        }
        let path = std::path::Path::new(&root.manifest);
        let manifest = path
            .file_name()
            .map_or_else(String::new, |file| file.to_string_lossy().into_owned());
        let install = match pack::Install::open(path.parent().unwrap_or(path)) {
            Ok(install) => install,
            Err(error) => return self.outbox.settle(call, failed(&refused(&error))),
        };
        let named = files.iter().map(|file| file.file.clone()).collect();
        let (mut files, sections): (VecDeque<_>, VecDeque<_>) = files
            .into_iter()
            .filter(|file| !install.holds(&file.file))
            .partition(|file| file.file == manifest);
        files.extend(sections);
        self.served = Some(Served {
            call,
            root,
            install,
            files,
            manifest: None,
            named,
            current: None,
        });
        self.pack_next(now);
    }

    /// Appends `piece` to the file the download `op` places.
    pub(crate) fn pack_piece(&mut self, op: u32, piece: &[u8]) -> bool {
        let Some(current) = self
            .served
            .as_mut()
            .and_then(|served| served.current.as_mut())
            .filter(|current| current.op == op)
        else {
            return false;
        };
        if current.refused.is_none() {
            current.refused = current.part.write(piece).err();
        }
        if let Some(bytes) = current.manifest.as_mut() {
            bytes.extend_from_slice(piece);
        }
        true
    }

    /// The download `op` ended: its file is sealed and the next one starts, or the placing ends.
    pub(crate) fn pack_fetched(
        &mut self,
        now: Time,
        op: u32,
        status: Option<u32>,
        failure: Option<&binding::HostFailure>,
    ) {
        operations(&mut self.client).release(op);
        let Some(served) = self.served.as_mut() else {
            return;
        };
        let Some(current) = served.current.take() else {
            return;
        };
        let sealed = match (current.refused, status, failure, current.manifest) {
            (Some(error), ..) => Err(error),
            (None, Some(200), None, None) => served.install.seal(current.part),
            (None, Some(200), None, Some(bytes)) => {
                verified(&bytes, served.root.key.as_ref()).map(|()| {
                    served.manifest = Some(current.part);
                })
            }
            (None, _, failure, _) => Err(unfetched(&current.file.url, status, failure)),
        };
        match sealed {
            Ok(()) => self.pack_next(now),
            Err(error) => self.pack_end(Err(refused(&error)), now),
        }
    }

    fn pack_next(&mut self, now: Time) {
        let Some(served) = self.served.as_mut() else {
            return;
        };
        let Some(file) = served.files.pop_front() else {
            if let Some(manifest) = served.manifest.take()
                && let Err(error) = served.install.seal(manifest)
            {
                return self.pack_end(Err(refused(&error)), now);
            }
            let named = std::mem::take(&mut served.named);
            served.install.prune(&|file| named.contains(file));
            return self.pack_end(Ok(()), now);
        };
        let manifest = std::path::Path::new(&served.root.manifest)
            .file_name()
            .is_some_and(|name| *name == *file.file);
        let started = served.install.part(&file.file).and_then(|part| {
            operations(&mut self.client)
                .lend(Lent::Place)
                .map(|op| (op, part))
                .map_err(|error| pack::Error::Unwritten(error.to_string()))
        });
        match started {
            Ok((op, part)) => {
                self.outbox.effect(&CoreEffect::Download {
                    op,
                    url: file.url.clone(),
                    chunk: CHUNK,
                });
                served.current = Some(Current {
                    op,
                    file,
                    part,
                    refused: None,
                    manifest: manifest.then(Vec::new),
                });
            }
            Err(error) => self.pack_end(Err(refused(&error)), now),
        }
    }

    fn pack_end(&mut self, placed: Result<(), Failure>, now: Time) {
        let Some(served) = self.served.take() else {
            return;
        };
        match placed {
            Ok(()) => self.install(now, served.call, served.root),
            Err(failure) => self.outbox.settle(served.call, failed(&failure)),
        }
    }

    /// The store closes: a placing in flight is refused as the store's other calls are.
    pub(crate) fn pack_close(&mut self) {
        if let Some(served) = self.served.take() {
            if let Some(op) = served.op() {
                operations(&mut self.client).release(op);
            }
            self.outbox.settle(
                served.call,
                failed(&Failure::from(storage::StorageError::Closed)),
            );
        }
    }
}

/// Whether the manifest `bytes` is one this engine reads, signed by `key` when the application was
/// built with one.
fn verified(bytes: &[u8], key: Option<&pack::Key>) -> Result<(), pack::Error> {
    let manifest = pack::Manifest::decode(bytes, &runtime::ENGINE)?;
    key.map_or(Ok(()), |key| manifest.verify(key))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn busy() -> Failure {
    Failure::coded("EMBEDDED_INVARIANT", "a pack is already being placed")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unfetched(
    url: &str,
    status: Option<u32>,
    failure: Option<&binding::HostFailure>,
) -> pack::Error {
    let answer = failure.map_or_else(
        || status.unwrap_or_default().to_string(),
        |failure| failure.message.clone(),
    );
    pack::Error::Unwritten(format!("{url} answered {answer}"))
}
