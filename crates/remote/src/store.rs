use std::cell::{Cell, RefCell};
use std::sync::Arc;

use storage::{EmbeddedStore, StorageError};

use crate::driver::uploads::{Posted, Settled};
use crate::upload::RemoteUploadReply;
use crate::{RemoteError, RemoteResult};

/// docs/spec/sync/link.yaml, Driven; docs/spec/sync/auth/partitions.yaml, Session
pub(crate) struct Store {
    held: Arc<EmbeddedStore>,
    jobs: Cell<usize>,
    partition: RefCell<Option<String>>,
    /// docs/spec/sync/link.yaml, Driven; docs/spec/sync/auth/partitions.yaml, Session
    root: RefCell<Option<(String, [u8; 16])>>,
    #[cfg(feature = "counters")]
    refusing: Cell<bool>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn terminated() -> StorageError {
    StorageError::Invariant("store job did not run: the store ended".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn left() -> StorageError {
    StorageError::Closed
}

impl Store {
    pub(crate) const fn new(store: Arc<EmbeddedStore>) -> Self {
        Self {
            held: store,
            jobs: Cell::new(0),
            partition: RefCell::new(None),
            root: RefCell::new(None),
            #[cfg(feature = "counters")]
            refusing: Cell::new(false),
        }
    }

    /// docs/spec/sync/link.yaml, Counted
    pub(crate) fn jobs(&self) -> usize {
        self.jobs.get()
    }

    /// docs/spec/sync/link.yaml, Driven; docs/spec/sync/auth/partitions.yaml, Session
    pub(crate) fn leaves(&self, partition: &str) -> RemoteResult<bool> {
        self.fenced()?;
        Ok(!self.held.identity().named(partition))
    }

    /// docs/spec/sync/link.yaml, Driven; docs/spec/sync/auth/partitions.yaml, Session
    pub(crate) fn moved(&self) -> bool {
        self.partition
            .borrow()
            .as_deref()
            .is_some_and(|bound| !self.held.identity().named(bound))
    }

    /// docs/spec/sync/link.yaml, Driven; docs/spec/sync/auth/partitions.yaml, Post
    #[inline(never)]
    fn run(
        &self,
        unfenced: bool,
        work: &mut dyn FnMut(&EmbeddedStore),
    ) -> Result<(), StorageError> {
        if !unfenced {
            self.fenced()?;
        }
        self.jobs.set(self.jobs.get() + 1);
        self.held.step(&mut |store| {
            work(store);
            Ok(())
        })
    }

    /// docs/spec/sync/link.yaml, Driven; docs/spec/sync/auth/partitions.yaml, Session
    fn fence(&self) -> Result<String, StorageError> {
        self.fenced()?;
        Ok(self.held.identity().key())
    }

    /// docs/spec/sync/link.yaml, Driven; docs/spec/sync/auth/partitions.yaml, Session
    fn fenced(&self) -> Result<(), StorageError> {
        let identity = self.held.identity();
        let mut partition = self.partition.borrow_mut();
        match partition.as_deref() {
            Some(bound) if identity.named(bound) => Ok(()),
            Some(_) => Err(left()),
            None => {
                *partition = Some(identity.key());
                Ok(())
            }
        }
    }

    /// docs/spec/mutations/admission.yaml, Partitioned
    pub(crate) fn partition(&self) -> RemoteResult<String> {
        Ok(self.fence()?)
    }

    /// docs/spec/sync/link.yaml, Driven; docs/spec/sync/auth/partitions.yaml, Session
    pub(crate) fn replica(&self) -> RemoteResult<[u8; 16]> {
        self.fenced()?;
        match self.held.replica_held() {
            Some(id) => Ok(id),
            None => self.read(|store| Ok(store.replica().id()?)),
        }
    }

    /// docs/spec/sync/link.yaml, Driven; docs/spec/sync/auth/partitions.yaml, Session
    pub(crate) fn root(&self) -> RemoteResult<[u8; 16]> {
        let key = self.fence()?;
        if let Some((held, root)) = &*self.root.borrow()
            && *held == key
        {
            return Ok(*root);
        }
        let root = self.read(|store| Ok(store.replica().root()?))?;
        *self.root.borrow_mut() = Some((key, root));
        Ok(root)
    }

    fn exec<T, E: From<StorageError>>(
        &self,
        unfenced: bool,
        work: impl FnOnce(&EmbeddedStore) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut work = Some(work);
        let mut result = None;
        self.run(unfenced, &mut |store| {
            result = work.take().map(|work| work(store));
        })?;
        result.unwrap_or_else(|| Err(terminated().into()))
    }

    /// docs/spec/sync/auth/partitions.yaml, Post
    pub(crate) fn settle(
        &self,
        posted: &Posted,
        reply: &Result<RemoteUploadReply, String>,
        hold: bool,
        now_ms: i64,
    ) -> RemoteResult<Settled> {
        self.exec(true, |store| {
            let reply = reply
                .as_ref()
                .map(|r| (r.status, r.body.as_str()))
                .map_err(String::as_str);
            Ok::<_, RemoteError>(posted.settle(store, reply, hold, now_ms)?)
        })
    }

    /// docs/spec/sync/auth/partitions.yaml, Session
    pub(crate) fn session<T>(
        &self,
        work: impl FnOnce(&EmbeddedStore) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.exec(true, work)
    }

    /// docs/spec/sync/link.yaml, Driven
    pub(crate) fn read<T>(
        &self,
        work: impl FnOnce(&EmbeddedStore) -> RemoteResult<T>,
    ) -> RemoteResult<T> {
        self.exec(false, work)
    }

    pub(crate) fn write<T>(
        &self,
        work: impl FnOnce(&EmbeddedStore) -> RemoteResult<T>,
    ) -> RemoteResult<T> {
        self.exec(false, work)
    }

    /// docs/spec/sync/link.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) fn refuse(&self) {
        self.refusing.set(true);
    }

    #[cfg(feature = "counters")]
    pub(crate) fn refused(&self) -> RemoteResult<()> {
        if self.refusing.take() {
            return Err(StorageError::withdrawn().into());
        }
        Ok(())
    }

    /// docs/spec/sync/link.yaml, Driven
    pub(crate) fn apply<T>(
        &self,
        work: impl FnOnce(&EmbeddedStore) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.exec(false, work)
    }
}
