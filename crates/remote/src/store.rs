use std::cell::{Cell, RefCell};
use std::sync::Arc;

use storage::{EmbeddedStore, StorageError};

use crate::RemoteResult;

#[derive(Clone, Copy)]
pub(crate) enum Access {
    Partition,
    Session,
}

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
        access: Access,
        work: &mut dyn FnMut(&EmbeddedStore),
    ) -> Result<(), StorageError> {
        if matches!(access, Access::Partition) {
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
            None => self.step(Access::Partition, |store| Ok(store.replica().id()?)),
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
        let root = self.step(Access::Partition, |store| Ok(store.replica().root()?))?;
        *self.root.borrow_mut() = Some((key, root));
        Ok(root)
    }

    pub(crate) fn step<T>(
        &self,
        access: Access,
        work: impl FnOnce(&EmbeddedStore) -> RemoteResult<T>,
    ) -> RemoteResult<T> {
        let mut work = Some(work);
        let mut result = None;
        self.run(access, &mut |store| {
            result = work.take().map(|work| work(store));
        })?;
        result.unwrap_or_else(|| Err(terminated().into()))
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
}
