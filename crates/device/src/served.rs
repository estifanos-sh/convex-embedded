//! A device pack a development server serves, placed by the core before it installs it: each file
//! the directory does not hold streams in through the performer's `download` effect, the transfer
//! file storage uses, into a part that is verified against its digest name and only then renamed
//! to it (`pack::Install`), one file at a time and the manifest last (`docs/laws/engine.md`,
//! "Pack").

use std::collections::VecDeque;

use binding::{CoreEffect, Failure, PackFile};
use remote::Lent;

use crate::handlers::{refused, Handlers};
use crate::{done, failed, operations, Core, Time};

/// The store's unit a download fills without a copy; a part takes any piece it is handed.
const CHUNK: u32 = 64 * 1024;

pub(crate) struct Served {
    call: u32,
    root: String,
    install: pack::Install,
    /// The files still to place, the manifest last.
    files: VecDeque<PackFile>,
    /// Every file the pack names, which a placing keeps.
    named: Vec<String>,
    current: Option<Current>,
}

struct Current {
    op: u32,
    file: PackFile,
    part: pack::Part,
    refused: Option<pack::Error>,
}

impl Served {
    pub(crate) fn op(&self) -> Option<u32> {
        self.current.as_ref().map(|current| current.op)
    }
}

impl Core {
    /// Installs the pack whose manifest is `root` once the `files` a development server serves are
    /// placed beside it.
    pub(crate) fn pack(&mut self, now: Time, call: u32, root: String, files: Vec<PackFile>) {
        if self.served.is_some() {
            return self.outbox.settle(call, failed(&busy()));
        }
        let path = std::path::Path::new(&root);
        let manifest = path
            .file_name()
            .map_or_else(String::new, |file| file.to_string_lossy().into_owned());
        let install = match pack::Install::open(path.parent().unwrap_or(path)) {
            Ok(install) => install,
            Err(error) => return self.outbox.settle(call, failed(&refused(&error))),
        };
        let named = files.iter().map(|file| file.file.clone()).collect();
        let (last, mut files): (VecDeque<_>, VecDeque<_>) = files
            .into_iter()
            .filter(|file| !install.holds(&file.file))
            .partition(|file| file.file == manifest);
        files.extend(last);
        self.served = Some(Served {
            call,
            root,
            install,
            files,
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
        let sealed = match (current.refused, status, failure) {
            (Some(error), ..) => Err(error),
            (None, Some(200), None) => served.install.seal(current.part),
            (None, _, failure) => Err(unfetched(&current.file.url, status, failure)),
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
            let named = std::mem::take(&mut served.named);
            served
                .install
                .prune(&|file| named.iter().any(|named| named == file));
            return self.pack_end(Ok(()), now);
        };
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
                });
            }
            Err(error) => self.pack_end(Err(refused(&error)), now),
        }
    }

    fn pack_end(&mut self, placed: Result<(), Failure>, now: Time) {
        let Some(served) = self.served.take() else {
            return;
        };
        let answer = placed.and_then(|()| {
            Handlers::open(&served.root, &mut self.entropy, now)
                .map(|handlers| self.handlers = Some(handlers))
        });
        self.carry();
        self.outbox.settle(served.call, done(answer));
    }

    /// The store closes: a placing in flight is refused as the store's other calls are.
    pub(crate) fn pack_close(&mut self) {
        if let Some(served) = self.served.take() {
            if let Some(op) = served.op() {
                operations(&mut self.client).release(op);
            }
            self.outbox.settle(
                served.call,
                failed(&Failure::from(storage::StorageError::Ended)),
            );
        }
    }
}

#[cold]
#[inline(never)]
fn busy() -> Failure {
    Failure::coded("EMBEDDED_INVARIANT", "a pack is already being placed")
}

#[cold]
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
