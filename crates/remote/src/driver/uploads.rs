//! Draining pending uploads through the push endpoint's reservations and the host uploader.

use std::task::{Context, Poll};

use storage::{
    IdMappingContent, PendingUpload, UploadLeaseWrite, UploadReceipt, WIRE_ENDPOINT_PUSH,
};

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
/// answer is an event the actor hands to [`Self::posted`], which keeps the file it stored as the
/// upload's receipt and binds it: a binding that fails leaves the receipt for a retry to bind, so
/// a file's bytes are posted once. The lane moves one file at a time, so a replica holds at most
/// one unbound reservation.
pub(super) struct Uploads {
    uploader: Box<dyn RemoteUploader + Send>,
    post: Option<Post>,
    /// Every upload the lane holds claimed, which [`Self::abandon`] lets go of however the actor
    /// ends: a claim of this stay passes by an upload this stay holds.
    claimed: Vec<String>,
    /// Paces the drains after one that released an upload it could not move.
    retry: Retry,
    /// When the lane next owes a drain: after one that released an upload, twice the last wait.
    due: Option<u64>,
}

/// A file whose bytes the host is posting: the upload this stay holds claimed, the replica its
/// reservation names, and the host's transfer.
struct Post {
    upload: PendingUpload,
    replica: [u8; 16],
    transfer: RemoteUploadFuture<'static>,
}

/// What binding a stored file answered: the file bound, or the deployment's refusal of it, which
/// binding it again would only repeat.
enum Binding {
    Bound(String),
    Refused(RemoteError),
}

impl Uploads {
    #[must_use]
    pub(super) fn new(uploader: Box<dyn RemoteUploader + Send>) -> Self {
        Self {
            uploader,
            post: None,
            claimed: Vec::new(),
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
    /// then owes once its wait ends. A failure of the session or the store ends the drain, as
    /// does a binding of a receipt that fails: its reservation is the replica's open one, which
    /// the next reservation would retire.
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
        let released = self.release(session, failed);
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

    /// Keeps the file the POST in flight stored as its upload's receipt and binds it, then, when
    /// `next`, moves the uploads behind it. A failed transfer or binding releases its upload for
    /// the drain the lane then owes, with its receipt when the POST stored one, and is reported as
    /// a diagnostic, as is a lost session: only a failure of the store ends the actor.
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
        let bound = match Self::receive(session, &upload, replica, reply) {
            Ok(receipt) => self.bound(session, pushes, &upload, &receipt).await,
            Err(error) => Err(error),
        };
        match bound {
            Ok(bound) => {
                tick.merge(bound);
                self.retry.reset();
                self.pace(session, false);
            }
            Err(error) => {
                self.pace(session, true);
                self.release(session, vec![upload.local_storage_id])?;
                Self::survive(&mut tick, error)?;
                return Ok(tick);
            }
        }
        if next {
            tick.merge(self.resume(session, pushes).await?);
        }
        Ok(tick)
    }

    /// Lets go of every upload the lane holds claimed as the actor ends, a POST in flight's
    /// among them, so the next actor on this stay claims them again; a receipt stays with its
    /// upload.
    pub(super) fn abandon(&mut self, session: &Session) -> RemoteResult<()> {
        self.post = None;
        let claimed = std::mem::take(&mut self.claimed);
        self.release(session, claimed)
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

    fn release(&mut self, session: &Session, uploads: Vec<String>) -> RemoteResult<()> {
        if uploads.is_empty() {
            return Ok(());
        }
        self.claimed.retain(|held| !uploads.contains(held));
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
            let Some(claimed) = self.claim(session)? else {
                break;
            };
            let (upload, content) = match claimed {
                Claimed::Mapped(upload, storage_id) => {
                    self.complete(session, &upload, storage_id, "mapped")?;
                    continue;
                }
                Claimed::Unsendable(reason) => {
                    tick.diagnostic(reason);
                    continue;
                }
                Claimed::Posted(upload, receipt) => {
                    match self.bound(session, pushes, &upload, &receipt).await {
                        Ok(bound) => tick.merge(bound),
                        Err(error) => {
                            failed.push(upload.local_storage_id);
                            if !matches!(error, RemoteError::Protocol(_)) {
                                return Err(error);
                            }
                            tick.diagnostic(error.describe());
                            return Ok(());
                        }
                    }
                    continue;
                }
                Claimed::Unsent(upload, content) => (upload, content),
            };
            match self.reserve(session, pushes, &upload, content).await {
                Ok((Some(storage_id), reserved)) => {
                    tick.merge(reserved);
                    self.complete(session, &upload, storage_id, "reserved")?;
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
    /// earlier attempt already mapped, the receipt of a POST that stored its file, or the content
    /// that holds the bytes to send. An upload whose bytes the store does not hold as it names
    /// them is dropped instead: they can never be sent, and the deployment binds only bytes its
    /// digest names.
    fn claim(&mut self, session: &Session) -> RemoteResult<Option<Claimed>> {
        let claimed = Self::next(session)?;
        if let Some(
            Claimed::Mapped(upload, _) | Claimed::Posted(upload, _) | Claimed::Unsent(upload, _),
        ) = &claimed
        {
            self.claimed.push(upload.local_storage_id.clone());
        }
        Ok(claimed)
    }

    fn next(session: &Session) -> RemoteResult<Option<Claimed>> {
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
            if let Some(receipt) = upload.receipt.clone() {
                return Ok(Some(Claimed::Posted(upload, receipt)));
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
        &mut self,
        session: &Session,
        upload: &PendingUpload,
        storage_id: String,
        what: &str,
    ) -> RemoteResult<()> {
        self.claimed.retain(|held| *held != upload.local_storage_id);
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
        let replica = session.store.read(|store| Ok(store.replica().id()?))?;
        let request = Upload {
            replica: &Self::replica(replica)?,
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

    /// Keeps the file the host's POST stored as the upload's receipt, before anything binds it,
    /// once this stay still holds the upload it claimed.
    fn receive(
        session: &Session,
        upload: &PendingUpload,
        replica: [u8; 16],
        reply: RemoteResult<RemoteUploadReply>,
    ) -> RemoteResult<UploadReceipt> {
        let receipt = UploadReceipt {
            storage_id: RemoteUploadReceipt::decode(&reply?)?.storage_id,
            replica,
        };
        let local_storage_id = upload.local_storage_id.clone();
        let kept = receipt.clone();
        let now_ms = session.clock.now_ms()?;
        let held = session.store.write(move |store| {
            Ok(store
                .upload()
                .receipt()
                .write(&local_storage_id, Some(kept), now_ms)?)
        })?;
        if held {
            Ok(receipt)
        } else {
            Err(Self::lost(upload))
        }
    }

    /// Binds the file `receipt` names and completes its upload. A refusal forgets the receipt,
    /// so the upload posts again; any other failure keeps it, so a retry binds the same file.
    async fn bound(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        upload: &PendingUpload,
        receipt: &UploadReceipt,
    ) -> RemoteResult<RemoteTick> {
        let (binding, tick) = Self::bind(session, pushes, upload, receipt).await?;
        match binding {
            Binding::Bound(storage_id) => {
                self.complete(session, upload, storage_id, "posted")?;
                Ok(tick)
            }
            Binding::Refused(error) => {
                let local_storage_id = upload.local_storage_id.clone();
                let now_ms = session.clock.now_ms()?;
                session.store.write(move |store| {
                    store
                        .upload()
                        .receipt()
                        .write(&local_storage_id, None, now_ms)?;
                    Ok(())
                })?;
                Err(error)
            }
        }
    }

    /// Binds the file `receipt` names to the reservation of the replica it was posted under. The
    /// deployment refuses a binding only as `EMBEDDED_INVALID_ARGUMENT`; any other failure may
    /// not recur.
    async fn bind(
        session: &mut Session,
        pushes: &mut PushLane,
        upload: &PendingUpload,
        receipt: &UploadReceipt,
    ) -> RemoteResult<(Binding, RemoteTick)> {
        let request = Upload {
            replica: &Self::replica(receipt.replica)?,
            pending: upload,
            runtime: &session.config.runtime,
        }
        .bind(&receipt.storage_id);
        let (result, tick) = session
            .mutation(pushes, protocol::push_function()?, request)
            .await?;
        let refused = matches!(
            &result,
            FunctionResult::ConvexError(error) if Self::code(&error.data) == Some("EMBEDDED_INVALID_ARGUMENT")
        );
        let FunctionResult::Value(bound) = result else {
            let error = function_result_error(WIRE_ENDPOINT_PUSH, &result);
            return if refused {
                Ok((Binding::Refused(error), tick))
            } else {
                Err(error)
            };
        };
        Ok((Binding::Bound(Reservation::bound(bound)?), tick))
    }

    fn code(data: &Value) -> Option<&str> {
        match data {
            Value::Object(fields) => match fields.get("code") {
                Some(Value::String(code)) => Some(code.as_str()),
                _ => None,
            },
            _ => None,
        }
    }

    fn replica(bytes: [u8; 16]) -> RemoteResult<ReplicaId> {
        ReplicaId::decode(bytes)
            .ok_or_else(|| RemoteError::protocol("the store has no replica identity"))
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
            Err(Self::lost(upload))
        }
    }

    #[cold]
    #[inline(never)]
    fn lost(upload: &PendingUpload) -> RemoteError {
        RemoteError::Protocol(format!(
            "claimed upload {} lost its lease",
            upload.local_storage_id
        ))
    }
}

/// One claimed upload and what completing it needs.
enum Claimed {
    Mapped(PendingUpload, String),
    /// Its POST stored the file its receipt names, which is left to bind.
    Posted(PendingUpload, UploadReceipt),
    Unsent(PendingUpload, u64),
    /// Dropped, with why.
    Unsendable(String),
}
