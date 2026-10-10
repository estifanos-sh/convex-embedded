//! Who owns an image a pull stages in the store: one [`StagedImage`] per image, from its first
//! chunk until the page write that installs it commits. Every other path that lets go of it (a
//! failed or abandoned fetch, a dropped answer, a superseded or refused write) drops the owner,
//! and dropping it queues the image's discard, which the next store job runs. So no path can
//! leave an image behind but a crash, which the next store instance's sweep covers.

use std::sync::{Arc, Mutex, PoisonError};

use super::session::Session;
use crate::RemoteResult;

/// The images a session's owners let go of, to discard.
#[derive(Clone, Debug, Default)]
pub(crate) struct Discards(Arc<Mutex<Vec<[u8; 16]>>>);

impl Discards {
    fn push(&self, image: [u8; 16]) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(image);
    }

    /// Takes every image queued so far, for the store job that discards them.
    pub(crate) fn take(&self) -> Vec<[u8; 16]> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Discards every image queued so far, as one store job.
    pub(crate) fn run(&self, session: &Session) -> RemoteResult<()> {
        let images = self.take();
        if images.is_empty() {
            return Ok(());
        }
        session.store.write(move |store| {
            for image in &images {
                store.remote().image().discard(image)?;
            }
            Ok(())
        })
    }
}

/// The owner of one staged image: dropping it queues the image's discard, unless the page write
/// that installs it consumed it.
#[derive(Debug)]
pub(crate) struct StagedImage {
    id: [u8; 16],
    discards: Discards,
    armed: bool,
}

impl StagedImage {
    /// An image about to be staged, owned from before its first chunk is written.
    pub(crate) fn new(discards: &Discards) -> Self {
        Self {
            id: *uuid::Uuid::new_v4().as_bytes(),
            discards: discards.clone(),
            armed: true,
        }
    }

    pub(crate) const fn id(&self) -> [u8; 16] {
        self.id
    }

    /// The page write that installs the image committed, or its commit is indeterminate and may
    /// have: the image is the store's now, and nothing discards it.
    pub(crate) fn consumed(mut self) {
        self.armed = false;
    }
}

impl Drop for StagedImage {
    fn drop(&mut self) {
        if self.armed {
            self.discards.push(self.id);
        }
    }
}
