//! Draining pending uploads through the push endpoint's reservations and the host uploader.

use std::task::{Context, Poll};

use storage::{IdMappingContent, PendingUpload, UploadLeaseWrite, WIRE_ENDPOINT_PUSH};

use super::{
    dispatch::PushLane,
    retry::Retry,
    session::{function_result_error, Session},
    UPLOAD_DRAIN_LIMIT,
};
use crate::{
    protocol,
    push::ReplicaId,
    sync::{FunctionResult, Value},
    upload::{
        RemoteUploadFuture, RemoteUploadReceipt, RemoteUploadReply, RemoteUploadRequest,
        RemoteUploader, Reservation, Upload,
    },
    ConvexArgs, RemoteError, RemoteResult, RemoteTick,
};

/// The upload lane: the host's blob transfer between a push that reserves the upload and one
/// that binds the file it stored.
///
/// The transfer runs beside the actor, never inside a turn: a reservation that answers an upload
/// URL hands the host its POST, which the lane holds as a [`Post`] the actor's wait polls beside
/// its socket and commands, so pushes, feeds and pages carry on while the bytes move. The POST's
/// answer is an event the actor hands to [`Self::posted`], which binds the file. The lane moves
/// one file at a time, so a replica holds at most one unbound reservation.
pub(super) struct Uploads {
    uploader: Box<dyn RemoteUploader + Send>,
    post: Option<Post>,
    /// Paces the drains after one that released an upload it could not move.
    retry: Retry,
    /// When the lane next owes a drain: after one that released an upload, twice the last wait.
    due: Option<u64>,
}

/// A file whose bytes the host is posting: the upload this stay holds claimed, the replica its
/// reservation names, and the host's transfer.
struct Post {
    upload: PendingUpload,
    replica: ReplicaId,
    transfer: RemoteUploadFuture<'static>,
}

impl Uploads {
    #[must_use]
    pub(super) fn new(uploader: Box<dyn RemoteUploader + Send>) -> Self {
        Self {
            uploader,
            post: None,
            retry: Retry::default(),
            due: None,
        }
    }

    /// When the lane next owes a drain, which the driver asks the host to wake the actor for: none
    /// while a POST is in flight, since its answer is the event that carries the lane on.
    #[must_use]
    pub(super) fn due(&self) -> Option<u64> {
        self.due.filter(|_| self.post.is_none())
    }

    /// Whether the lane's drain has fallen due by `now`: a wake for it runs [`Self::resume`].
    #[must_use]
    pub(super) fn owed(&self, now: u64) -> bool {
        self.due().is_some_and(|due| due <= now)
    }

    /// Moves up to [`UPLOAD_DRAIN_LIMIT`] uploads, until a reservation starts a POST, and none
    /// while a POST is in flight. One upload's failure never fails its siblings': an upload whose
    /// bytes the store does not hold as it names them is dropped, so replays naming its file
    /// settle refused, and one the deployment refused stays claimed through the drain, so the
    /// claims after it pass it by, and is released at its end for a later drain, which the lane
    /// then owes once its wait ends. Only a failure of the session or the store ends the drain.
    pub(super) async fn drain(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if self.post.is_some()
            || !session
                .store
                .read(|store| Ok(store.upload().has_pending()?))?
        {
            return Ok(tick);
        }
        let mut failed = Vec::new();
        let drained = self.send(session, pushes, &mut tick, &mut failed).await;
        self.pace(session, !failed.is_empty());
        let released = Self::release(session, failed);
        drained?;
        released?;
        Ok(tick)
    }

    /// [`Self::drain`] on a turn of the actor's own, which reports a failure it outlives rather
    /// than ending on it.
    pub(super) async fn resume(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
    ) -> RemoteResult<RemoteTick> {
        match self.drain(session, pushes).await {
            Ok(tick) => Ok(tick),
            Err(error) => {
                let mut tick = RemoteTick::default();
                Self::survive(&mut tick, error)?;
                Ok(tick)
            }
        }
    }

    /// The host's answer to the POST in flight, once it has one; pending while there is none.
    pub(super) fn poll(&mut self, cx: &mut Context<'_>) -> Poll<RemoteResult<RemoteUploadReply>> {
        match &mut self.post {
            Some(post) => post.transfer.as_mut().poll(cx),
            None => Poll::Pending,
        }
    }

    /// Binds the file the POST in flight stored, then, when `next`, moves the uploads behind it.
    /// A failed transfer or binding releases its upload for the drain the lane then owes and is
    /// reported as a diagnostic, as is a lost session: only a failure of the store ends the actor.
    pub(super) async fn posted(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        reply: RemoteResult<RemoteUploadReply>,
        next: bool,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let Some(Post {
            upload, replica, ..
        }) = self.post.take()
        else {
            return Ok(tick);
        };
        match Self::bind(session, pushes, &upload, &replica, reply).await {
            Ok((storage_id, bound)) => {
                tick.merge(bound);
                Self::complete(session, &upload, storage_id, "posted")?;
                self.retry.reset();
                self.pace(session, false);
            }
            Err(error) => {
                self.pace(session, true);
                Self::release(session, vec![upload.local_storage_id])?;
                Self::survive(&mut tick, error)?;
                return Ok(tick);
            }
        }
        if next {
            tick.merge(self.resume(session, pushes).await?);
        }
        Ok(tick)
    }

    /// Lets go of the upload a POST still holds as the actor ends, so the next actor on this stay
    /// claims it again.
    pub(super) fn abandon(&mut self, session: &Session) -> RemoteResult<()> {
        match self.post.take() {
            Some(post) => Self::release(session, vec![post.upload.local_storage_id]),
            None => Ok(()),
        }
    }

    /// When the lane next owes a drain: once its wait ends after one that `failed`, else when a
    /// pull or a file asks.
    fn pace(&mut self, session: &Session, failed: bool) {
        self.due = failed.then(|| {
            session
                .clock
                .monotonic_ms()
                .saturating_add(self.retry.fail())
        });
    }

    /// Reports a failure an event's turn outlives: one the deployment answered, or a lost
    /// session, which a later turn connects again for.
    fn survive(tick: &mut RemoteTick, error: RemoteError) -> RemoteResult<()> {
        if matches!(error, RemoteError::Protocol(_)) || error.is_transient() {
            tick.diagnostic(error.describe());
            Ok(())
        } else {
            Err(error)
        }
    }

    fn release(session: &Session, uploads: Vec<String>) -> RemoteResult<()> {
        if uploads.is_empty() {
            return Ok(());
        }
        let now_ms = session.clock.now_ms()?;
        session.store.write(move |store| {
            for local_storage_id in uploads {
                store.upload().lease().write(UploadLeaseWrite::Pending {
                    local_storage_id,
                    now_ms,
                })?;
            }
            Ok(())
        })
    }

    async fn send(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        tick: &mut RemoteTick,
        failed: &mut Vec<String>,
    ) -> RemoteResult<()> {
        for _ in 0..UPLOAD_DRAIN_LIMIT {
            let Some(claimed) = Self::claim(session)? else {
                break;
            };
            let (upload, content) = match claimed {
                Claimed::Mapped(upload, storage_id) => {
                    Self::complete(session, &upload, storage_id, "mapped")?;
                    continue;
                }
                Claimed::Unsendable(reason) => {
                    tick.diagnostic(reason);
                    continue;
                }
                Claimed::Unsent(upload, content) => (upload, content),
            };
            match self.reserve(session, pushes, &upload, content).await {
                Ok((Some(storage_id), reserved)) => {
                    tick.merge(reserved);
                    Self::complete(session, &upload, storage_id, "reserved")?;
                }
                Ok((None, reserved)) => {
                    tick.merge(reserved);
                    return Ok(());
                }
                Err(error) => {
                    failed.push(upload.local_storage_id);
                    if !matches!(error, RemoteError::Protocol(_)) {
                        return Err(error);
                    }
                    tick.diagnostic(error.describe());
                }
            }
        }
        Ok(())
    }

    /// Claim the next pending upload, with what completing it needs: the hosted storage id an
    /// earlier attempt already mapped, or the content that holds the bytes to send. An upload
    /// whose bytes the store does not hold as it names them is dropped instead: they can never be
    /// sent, and the deployment binds only bytes its digest names.
    fn claim(session: &Session) -> RemoteResult<Option<Claimed>> {
        let now_ms = session.clock.now_ms()?;
        session.store.write(move |store| {
            let Some(upload) = store
                .upload()
                .lease()
                .write(UploadLeaseWrite::Claimed { now_ms })?
            else {
                return Ok(None);
            };
            let mapped = store
                .id()
                .read("_storage", &upload.local_storage_id)?
                .and_then(|mapping| match mapping.mapping {
                    IdMappingContent::Mapped { convex_id } => Some(convex_id),
                    IdMappingContent::Local | IdMappingContent::Deleted { .. } => None,
                });
            if let Some(storage_id) = mapped {
                return Ok(Some(Claimed::Mapped(upload, storage_id)));
            }
            let unsendable = match store.file().body(&upload.sha256)? {
                None => format!(
                    "pending upload {} is missing local blob bytes",
                    upload.local_storage_id
                ),
                Some(body) if i64::try_from(body.size).ok() != Some(upload.size) => format!(
                    "pending upload {} size mismatch: queue={}, blob={}",
                    upload.local_storage_id, upload.size, body.size
                ),
                Some(body) => return Ok(Some(Claimed::Unsent(upload, body.content))),
            };
            store.upload().delete(&upload.local_storage_id)?;
            Ok(Some(Claimed::Unsendable(unsendable)))
        })
    }

    fn complete(
        session: &Session,
        upload: &PendingUpload,
        storage_id: String,
        what: &str,
    ) -> RemoteResult<()> {
        let local_storage_id = upload.local_storage_id.clone();
        let now_ms = session.clock.now_ms()?;
        let completed = session.store.write(move |store| {
            Ok(store
                .upload()
                .complete(&local_storage_id, &storage_id, now_ms)?)
        })?;
        if completed {
            Ok(())
        } else {
            Err(RemoteError::Protocol(format!(
                "{what} upload {} could not be completed",
                upload.local_storage_id
            )))
        }
    }

    /// Reserves the upload: answers the file an earlier attempt bound to it, or `None` once the
    /// host's POST of its bytes is under way as the lane's [`Post`].
    async fn reserve(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        upload: &PendingUpload,
        content: u64,
    ) -> RemoteResult<(Option<String>, RemoteTick)> {
        let replica = session.replica()?;
        let request = Upload {
            replica: &replica,
            pending: upload,
            runtime: &session.config.runtime,
        }
        .reserve()?;
        let (reserved, tick) = Self::push(session, pushes, request).await?;
        let upload_url = match Reservation::decode(reserved)? {
            Reservation::Bound(storage_id) => return Ok((Some(storage_id), tick)),
            Reservation::Url(upload_url) => upload_url,
        };
        Self::held(session, upload)?;
        let transfer = self.uploader.upload(RemoteUploadRequest {
            content,
            size: upload.size,
            content_type: upload.content_type.clone(),
            upload_url,
        });
        self.post = Some(Post {
            upload: upload.clone(),
            replica,
            transfer,
        });
        Ok((None, tick))
    }

    /// Binds the file the host's POST stored to the reservation, once this stay still holds the
    /// upload it claimed.
    async fn bind(
        session: &mut Session,
        pushes: &mut PushLane,
        upload: &PendingUpload,
        replica: &ReplicaId,
        reply: RemoteResult<RemoteUploadReply>,
    ) -> RemoteResult<(String, RemoteTick)> {
        let receipt = RemoteUploadReceipt::decode(&reply?)?;
        Self::held(session, upload)?;
        let request = Upload {
            replica,
            pending: upload,
            runtime: &session.config.runtime,
        }
        .bind(&receipt.storage_id);
        let (bound, tick) = Self::push(session, pushes, request).await?;
        Ok((Reservation::bound(bound)?, tick))
    }

    async fn push(
        session: &mut Session,
        pushes: &mut PushLane,
        args: ConvexArgs,
    ) -> RemoteResult<(Value, RemoteTick)> {
        let (result, tick) = session
            .mutation(pushes, protocol::push_function()?, args)
            .await?;
        let FunctionResult::Value(value) = result else {
            return Err(function_result_error(WIRE_ENDPOINT_PUSH, &result));
        };
        Ok((value, tick))
    }

    /// Fails unless this stay still holds the upload claimed.
    fn held(session: &Session, upload: &PendingUpload) -> RemoteResult<()> {
        let local_storage_id = upload.local_storage_id.clone();
        let held = session
            .store
            .read(move |store| Ok(store.upload().lease().held(&local_storage_id)?))?;
        if held.is_some() {
            Ok(())
        } else {
            Err(RemoteError::Protocol(format!(
                "claimed upload {} lost its lease",
                upload.local_storage_id
            )))
        }
    }
}

/// One claimed upload and what completing it needs.
enum Claimed {
    Mapped(PendingUpload, String),
    Unsent(PendingUpload, u64),
    /// Dropped, with why.
    Unsendable(String),
}
