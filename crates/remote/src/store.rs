use std::cell::{Cell, RefCell};
use std::sync::Arc;

use storage::{EmbeddedStore, StorageError};

use crate::driver::uploads::{Posted, Settled};
use crate::upload::RemoteUploadReply;
use crate::{RemoteError, RemoteResult};

/// The store as the driver sees it on the core's thread: every job runs where it is asked for,
/// inline, since the core feeds the driver only while no run holds the store's gate. A session
/// authenticates as one identity, so a job runs only while the store stands in the partition the
/// session is bound to, the one it found on its first job, and never to another: the negotiation
/// that moves the store ends it.
pub(crate) struct Store {
    held: Arc<EmbeddedStore>,
    jobs: Cell<usize>,
    partition: RefCell<Option<String>>,
    /// The root of the partition it was read in, which every rotation and clear of that
    /// partition keeps.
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

#[cfg(feature = "counters")]
#[cold]
#[optimize(size)]
#[inline(never)]
fn busy() -> StorageError {
    StorageError::Owner(std::io::ErrorKind::WouldBlock.into())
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

    /// The store jobs run since the session opened, which a tick counts.
    pub(crate) fn jobs(&self) -> usize {
        self.jobs.get()
    }

    /// Whether `partition` is another than the one the session is bound to.
    pub(crate) fn leaves(&self, partition: &str) -> RemoteResult<bool> {
        self.fenced()?;
        Ok(!self.held.identity().named(partition))
    }

    /// Whether the store stands outside the partition the session is bound to: moved under the
    /// session by another identity's admission, which ends the session as a move does.
    pub(crate) fn moved(&self) -> bool {
        self.partition
            .borrow()
            .as_deref()
            .is_some_and(|bound| !self.held.identity().named(bound))
    }

    /// The one non-generic job body. The work runs as one [`EmbeddedStore::job`], so one that
    /// panics answers its error instead of leaving its caller waiting. An `unfenced` job is a
    /// POST's answer: it writes only the upload its claim names, in the partition that claim was
    /// taken in, so no move it spans can carry it into another identity's data
    /// (docs/spec/sync/auth/partitions.yaml, Post).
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
        self.held.job(work)
    }

    /// Refuses while the store stands outside the partition the session is bound to.
    fn fence(&self) -> Result<String, StorageError> {
        self.fenced()?;
        Ok(self.held.identity().key())
    }

    /// [`Self::fence`] without a copy of the partition's key: what every job checks.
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

    /// The store's replica id, read from the store's own memory once the fence admits the
    /// session, and by a job only before the store holds it.
    pub(crate) fn replica(&self) -> RemoteResult<[u8; 16]> {
        self.fenced()?;
        match self.held.replica_held() {
            Some(id) => Ok(id),
            None => self.read(|store| Ok(store.replica().id()?)),
        }
    }

    /// The root of the store's replica, read by a job once for each partition.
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

    /// Settles a POST's answer through the claim it was issued under
    /// (docs/spec/sync/auth/partitions.yaml, Post): the one job that runs whatever partition the
    /// store stands in.
    pub(crate) fn settle(
        &self,
        posted: &Posted,
        reply: Result<RemoteUploadReply, String>,
        hold: bool,
        now_ms: i64,
    ) -> RemoteResult<Settled> {
        self.exec(true, |store| {
            Ok::<_, RemoteError>(posted.settle(store, reply, hold, now_ms)?)
        })
    }

    /// A job on the core's session, which no identity partition holds: it runs whatever partition
    /// the store stands in.
    pub(crate) fn session<T>(
        &self,
        work: impl FnOnce(&EmbeddedStore) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.exec(true, work)
    }

    /// Run one read on the store; the job may also refuse what it finds there.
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

    /// The next identity adoption fails as a store another owner holds busy does.
    #[cfg(feature = "counters")]
    pub(crate) fn refuse(&self) {
        self.refusing.set(true);
    }

    #[cfg(feature = "counters")]
    pub(crate) fn refused(&self) -> RemoteResult<()> {
        if self.refusing.take() {
            return Err(busy().into());
        }
        Ok(())
    }

    /// A durable write whose failure is the store's own, as a page write's is.
    pub(crate) fn apply<T>(
        &self,
        work: impl FnOnce(&EmbeddedStore) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.exec(false, work)
    }
}
