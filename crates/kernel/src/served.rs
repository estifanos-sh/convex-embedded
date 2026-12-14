//! docs/spec/runtime/kernel.yaml, Installed; docs/spec/runtime/pack/signature.yaml, Verify

use std::collections::VecDeque;

use binding::{CoreEffect, Failure, PackFile};
use remote::Lent;

use crate::handlers::{Root, refused};
use crate::{Core, Time, failed, operations};

/// docs/spec/runtime/kernel.yaml, Installed
const CHUNK: u32 = 64 * 1024;

pub(crate) struct Served {
    call: u32,
    root: Root,
    install: pack::Install,
    /// docs/spec/runtime/kernel.yaml, Installed
    files: VecDeque<PackFile>,
    /// docs/spec/runtime/kernel.yaml, Installed
    manifest: Option<(pack::Part, pack::Manifest)>,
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
    pub(crate) const fn call(&self) -> u32 {
        self.call
    }

    pub(crate) fn op(&self) -> Option<u32> {
        self.current.as_ref().map(|current| current.op)
    }
}

impl Core {
    /// docs/spec/runtime/kernel.yaml, Installed
    pub(crate) fn pack(&mut self, now: Time, call: u32, root: Root, files: Vec<PackFile>) {
        let path = std::path::Path::new(&root.manifest);
        let manifest = path
            .file_name()
            .map_or_else(String::new, |file| file.to_string_lossy().into_owned());
        let install = match pack::Install::open(path.parent().unwrap_or(path)) {
            Ok(install) => install,
            Err(error) => return self.install_refused(now, call, &refused(&error)),
        };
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
            current: None,
        });
        self.pack_next(now);
    }

    /// docs/spec/runtime/kernel.yaml, Installed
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

    /// docs/spec/runtime/kernel.yaml, Installed
    #[inline(never)]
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
                verified(&bytes, served.root.key.as_ref()).map(|manifest| {
                    served.manifest = Some((current.part, manifest));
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
            let Some((part, manifest)) = served.manifest.take() else {
                return self.pack_end(Ok(()), now);
            };
            if let Err(error) = served.install.seal(part) {
                return self.pack_end(Err(refused(&error)), now);
            }
            self.pack_prune(&manifest);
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

    /// docs/spec/runtime/pack/place.yaml, Kept, Pruned; docs/spec/runtime/handlers.yaml, Touched
    fn pack_prune(&mut self, current: &pack::Manifest) {
        let mut recorded = Ok(None);
        let took = crate::broken::Broken::held(self.own(
            crate::broken::Asked::Somebody,
            |budgets| &mut budgets.install,
            |step| {
                recorded = step.migration().pack();
                Ok(())
            },
        ));
        let (Ok(()), Ok(recorded)) = (took, recorded) else {
            return;
        };
        let Some(served) = self.served.as_ref() else {
            return;
        };
        let previous = recorded
            .as_deref()
            .and_then(|digest| std::str::from_utf8(digest).ok());
        let kept = served.install.kept(current, previous, &runtime::ENGINE);
        served.install.prune(&|file| kept.holds(file));
    }

    fn pack_end(&mut self, placed: Result<(), Failure>, now: Time) {
        let Some(served) = self.served.take() else {
            return;
        };
        match placed {
            Ok(()) => self.install(now, served.call, served.root),
            Err(failure) => self.install_refused(now, served.call, &failure),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Installed
    pub(crate) fn pack_close(&mut self) {
        if let Some(served) = self.served.take() {
            if let Some(op) = served.op() {
                operations(&mut self.client).release(op);
            }
            self.outbox.settle(
                (&self.store, &mut self.broken),
                served.call,
                failed(&Failure::from(storage::StorageError::Closed)),
            );
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Installed
fn verified(bytes: &[u8], key: Option<&pack::Key>) -> Result<pack::Manifest, pack::Error> {
    let manifest = pack::Manifest::decode(bytes, &runtime::ENGINE)?;
    if let Some(key) = key {
        manifest.verify(key)?;
    }
    Ok(manifest)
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
