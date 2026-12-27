//! docs/spec/runtime/kernel.yaml, Installed; docs/spec/runtime/pack/signature.yaml, Verify

use std::collections::VecDeque;

use binding::{CoreEffect, Failure, PackFile};
use remote::Lent;

use crate::failed;
use crate::handlers::{Root, refused};
use crate::journal::Asker;
use crate::open::Open;
use crate::turn::Turn;

/// docs/spec/runtime/kernel.yaml, Installed
const CHUNK: u32 = 64 * 1024;

pub(crate) struct Served {
    call: Asker,
    root: Root,
    install: pack::Install,
    /// docs/spec/runtime/kernel.yaml, Installed
    files: VecDeque<PackFile>,
    /// docs/spec/runtime/kernel.yaml, Installed
    manifest: Option<pack::Part>,
    current: Option<Current>,
}

struct Current {
    op: u32,
    file: PackFile,
    part: pack::Part,
    refused: Option<pack::Error>,
    /// docs/spec/runtime/kernel.yaml, Installed
    manifest: Option<Vec<u8>>,
}

impl Served {
    /// docs/spec/runtime/kernel.yaml, Installed
    pub(crate) const fn call(&self) -> Asker {
        self.call
    }

    pub(crate) fn op(&self) -> Option<u32> {
        self.current.as_ref().map(|current| current.op)
    }
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Installed
    pub(crate) fn pack(
        &mut self,
        turn: &mut Turn<'_>,
        call: Asker,
        root: Root,
        files: Vec<PackFile>,
    ) {
        let path = std::path::Path::new(&root.manifest);
        let manifest = path
            .file_name()
            .map_or_else(String::new, |file| file.to_string_lossy().into_owned());
        let install = match pack::Install::open(path.parent().unwrap_or(path)) {
            Ok(install) => install,
            Err(error) => return self.install_refused(turn, call, &refused(&error)),
        };
        let (mut files, sections): (VecDeque<_>, VecDeque<_>) = files
            .into_iter()
            .filter(|file| !install.holds(&file.file))
            .partition(|file| file.file == manifest);
        files.extend(sections);
        self.install.place(Box::new(Served {
            call,
            root,
            install,
            files,
            manifest: None,
            current: None,
        }));
        self.pack_next(turn);
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(crate) fn pack_piece(&mut self, op: u32, piece: &[u8]) -> bool {
        let Some(current) = self
            .install
            .served_mut()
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

    /// docs/spec/runtime/kernel.yaml, Installed
    #[inline(never)]
    pub(crate) fn pack_fetched(
        &mut self,
        turn: &mut Turn<'_>,
        op: u32,
        status: Option<u32>,
        failure: Option<&binding::HostFailure>,
    ) {
        self.client.operations_mut().release(op);
        let Some(served) = self.install.served_mut() else {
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
            Ok(()) => self.pack_next(turn),
            Err(error) => self.pack_end(turn, Err(refused(&error))),
        }
    }

    fn pack_next(&mut self, turn: &mut Turn<'_>) {
        let Some(served) = self.install.served_mut() else {
            return;
        };
        let Some(file) = served.files.pop_front() else {
            if let Some(manifest) = served.manifest.take()
                && let Err(error) = served.install.seal(manifest)
            {
                return self.pack_end(turn, Err(refused(&error)));
            }
            return self.pack_end(turn, Ok(()));
        };
        let manifest = std::path::Path::new(&served.root.manifest)
            .file_name()
            .is_some_and(|name| *name == *file.file);
        let started = served.install.part(&file.file).and_then(|part| {
            self.client
                .operations_mut()
                .lend(Lent::Place)
                .map(|op| (op, part))
                .map_err(|error| pack::Error::Unwritten(error.to_string()))
        });
        match started {
            Ok((op, part)) => {
                turn.out.effect(&CoreEffect::Download {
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
            Err(error) => self.pack_end(turn, Err(refused(&error))),
        }
    }

    fn pack_end(&mut self, turn: &mut Turn<'_>, placed: Result<(), Failure>) {
        let Some(served) = self.install.unplace() else {
            return;
        };
        match placed {
            Ok(()) => self.install(turn, served.call, served.root),
            Err(failure) => self.install_refused(turn, served.call, &failure),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(crate) fn pack_close(&mut self, turn: &mut Turn<'_>) {
        if let Some(served) = self.install.unplace() {
            if let Some(op) = served.op() {
                self.client.operations_mut().release(op);
            }
            self.answer(
                turn,
                served.call,
                failed(&Failure::from(storage::StorageError::Closed)),
            );
        }
    }
}

/// docs/spec/runtime/pack/place.yaml, Kept, Pruned; docs/spec/runtime/kernel.yaml, Journaled
pub(crate) fn pack_prune(
    turn: &mut Turn<'_>,
    root: &str,
    before: Option<&str>,
    recorded: Option<&[u8]>,
) {
    let path = std::path::Path::new(root);
    let (Some(dir), Some(current)) = (path.parent(), path.file_name().and_then(|f| f.to_str()))
    else {
        return;
    };
    let before = before
        .map(std::path::Path::new)
        .filter(|before| before.parent() == Some(dir))
        .and_then(|before| before.file_name()?.to_str());
    let previous = match (before, recorded) {
        (Some(before), _) => Some(before.to_owned()),
        (None, None) => None,
        (None, Some(recorded)) => match std::str::from_utf8(recorded)
            .ok()
            .and_then(pack::Digest::decode)
        {
            Some(digest) => {
                let mut file = digest.hex();
                file.push_str(".manifest");
                Some(file)
            }
            None => return pack_unpruned(turn, &unrecorded()),
        },
    };
    let pruned = pack::Install::open(dir).and_then(|install| {
        let kept = install.kept(current, previous.as_deref(), &runtime::ENGINE)?;
        install.prune(&|file| kept.holds(file));
        Ok(())
    });
    if let Err(error) = pruned {
        pack_unpruned(turn, &error);
    }
}

/// docs/spec/runtime/pack/place.yaml, Pruned
fn pack_unpruned(turn: &mut Turn<'_>, error: &pack::Error) {
    turn.out.effect(&CoreEffect::Trace {
        span: "pack.prune".to_owned(),
        failure: refused(error),
    });
}

/// docs/spec/runtime/kernel.yaml, Installed
fn verified(bytes: &[u8], key: Option<&pack::Key>) -> Result<(), pack::Error> {
    let manifest = pack::Manifest::decode(bytes, &runtime::ENGINE)?;
    key.map_or(Ok(()), |key| manifest.verify(key))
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

#[cold]
#[optimize(size)]
#[inline(never)]
fn unrecorded() -> pack::Error {
    pack::Error::Malformed("the store's record of the pack it opened names no digest".to_owned())
}
