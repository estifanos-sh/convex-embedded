//! Draining pending uploads through the push endpoint's reservations and the host uploader.

use std::task::{Context, Poll};

use storage::{
    IdMappingContent, PendingUpload, UploadLeaseWrite, UploadPlace, UploadReceipt,
    WIRE_ENDPOINT_PUSH,
};

use super::{
    dispatch::PushLane,
    retry::Retry,
    session::{function_result_error, Session},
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
    walk: Walk,
    /// Paces the walks after one that released an upload it could not move.
    retry: Retry,
    /// When the lane next owes a drain: after a walk that released an upload, twice the last wait.
    due: Option<u64>,
}

/// The lane's walk of the upload queue, from its front to its end, once: a POST pauses it and the
/// POST's answer carries it on. Each claim passes the place of the one before, so an upload the
/// deployment refused never stands in front of those behind it. The uploads it could not move
/// stay claimed until it ends, so no claim of the walk meets them again, and are then released
/// for the next walk.
#[derive(Default)]
struct Walk {
    after: Option<UploadPlace>,
    failed: Vec<String>,
}

/// A file whose bytes the host is posting: the upload this stay holds claimed, the replica its
/// reservation names, and the host's transfer.
struct Post {
    upload: PendingUpload,
    replica: [u8; 16],
    transfer: RemoteUploadFuture<'static>,
}

/// What the deployment answered a reservation or a binding: its value, or its refusal of the
/// upload, `EMBEDDED_INVALID_ARGUMENT`, which asking again would only repeat.
enum Answer {
    Value(Value),
    Refused(RemoteError),
}

/// What reserving an upload came to: the file an earlier attempt bound to it, a POST of its bytes
/// under way, or the deployment's refusal of it.
enum Reserved {
    Bound(String),
    Posting,
    Refused(RemoteError),
}

impl Uploads {
    #[must_use]
    pub(super) fn new(uploader: Box<dyn RemoteUploader + Send>) -> Self {
        Self {
            uploader,
            post: None,
            claimed: Vec::new(),
            walk: Walk::default(),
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

    /// Carries the lane's walk on until a reservation starts a POST or the walk ends, and moves
    /// nothing while a POST is in flight. One upload's failure never fails its siblings': an
    /// upload whose bytes the store does not hold as it names them, or whose reservation the
    /// deployment refused, is dropped, so replays naming its file settle refused, and one that
    /// failed otherwise stays claimed through the walk and is released at its end for the next,
    /// which the lane then owes once its wait ends. A failure of the session or the store ends the
    /// walk, as does a binding of a receipt that fails: its reservation is the replica's open one,
    /// which the next reservation would retire.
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
        let drained = self.send(session, pushes, &mut tick).await;
        let ended = if drained.is_ok() && self.post.is_some() {
            Ok(())
        } else {
            self.end(session)
        };
        drained?;
        ended?;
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
    /// `next`, carries the walk on. A failed transfer or binding ends the walk, releasing its
    /// upload for the next, which the lane then owes, with its receipt when the POST stored one,
    /// and is reported as a diagnostic, as is a lost session: only a failure of the store ends the
    /// actor.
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
                self.walk.failed.push(upload.local_storage_id);
                self.end(session)?;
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
        self.walk = Walk::default();
        let claimed = std::mem::take(&mut self.claimed);
        self.release(session, claimed)
    }

    /// Ends the walk, releasing what it could not move.
    fn end(&mut self, session: &Session) -> RemoteResult<()> {
        let walk = std::mem::take(&mut self.walk);
        self.pace(session, !walk.failed.is_empty());
        self.release(session, walk.failed)
    }

    /// When the lane next owes a drain: once its wait ends after a walk that `failed`, else when
    /// a pull or a file asks.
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
    ) -> RemoteResult<()> {
        while let Some(claimed) = self.claim(session)? {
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
                            self.walk.failed.push(upload.local_storage_id);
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
                Ok((Reserved::Bound(storage_id), reserved)) => {
                    tick.merge(reserved);
                    self.complete(session, &upload, storage_id, "reserved")?;
                }
                Ok((Reserved::Posting, reserved)) => {
                    tick.merge(reserved);
                    return Ok(());
                }
                Ok((Reserved::Refused(error), reserved)) => {
                    tick.merge(reserved);
                    self.delete(session, &upload)?;
                    tick.diagnostic(error.describe());
                }
                Err(error) => {
                    self.walk.failed.push(upload.local_storage_id);
                    if !matches!(error, RemoteError::Protocol(_)) {
                        return Err(error);
                    }
                    tick.diagnostic(error.describe());
                }
            }
        }
        Ok(())
    }

    /// Claim the walk's next pending upload, with what completing it needs: the hosted storage id
    /// an earlier attempt already mapped, the receipt of a POST that stored its file, or the
    /// content that holds the bytes to send. An upload whose bytes the store does not hold as it
    /// names them is dropped instead: they can never be sent, and the deployment binds only bytes
    /// its digest names.
    fn claim(&mut self, session: &Session) -> RemoteResult<Option<Claimed>> {
        let (claimed, place) = Self::next(session, self.walk.after.take())?;
        self.walk.after = place;
        if let Some(
            Claimed::Mapped(upload, _) | Claimed::Posted(upload, _) | Claimed::Unsent(upload, _),
        ) = &claimed
        {
            self.claimed.push(upload.local_storage_id.clone());
        }
        Ok(claimed)
    }

    /// The upload claimed past `after`, and its place, which the walk's next claim passes.
    fn next(
        session: &Session,
        after: Option<UploadPlace>,
    ) -> RemoteResult<(Option<Claimed>, Option<UploadPlace>)> {
        let now_ms = session.clock.now_ms()?;
        session.store.write(move |store| {
            let Some(upload) = store
                .upload()
                .lease()
                .write(UploadLeaseWrite::Claimed { now_ms, after })?
            else {
                return Ok((None, None));
            };
            let place = Some(upload.place());
            let mapped = store
                .id()
                .read("_storage", &upload.local_storage_id)?
                .and_then(|mapping| match mapping.mapping {
                    IdMappingContent::Mapped { convex_id } => Some(convex_id),
                    IdMappingContent::Local | IdMappingContent::Deleted { .. } => None,
                });
            if let Some(storage_id) = mapped {
                return Ok((Some(Claimed::Mapped(upload, storage_id)), place));
            }
            if let Some(receipt) = upload.receipt.clone() {
                return Ok((Some(Claimed::Posted(upload, receipt)), place));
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
                Some(body) => return Ok((Some(Claimed::Unsent(upload, body.content)), place)),
            };
            store.upload().delete(&upload.local_storage_id)?;
            Ok((Some(Claimed::Unsendable(unsendable)), place))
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

    /// Reserves the upload: answers the file an earlier attempt bound to it, or the POST of its
    /// bytes under way as the lane's [`Post`].
    async fn reserve(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        upload: &PendingUpload,
        content: u64,
    ) -> RemoteResult<(Reserved, RemoteTick)> {
        let replica = session.store.read(|store| Ok(store.replica().id()?))?;
        let request = Upload {
            replica: &Self::replica(replica)?,
            pending: upload,
            runtime: &session.config.runtime,
        }
        .reserve()?;
        let (reserved, tick) = Self::push(session, pushes, request).await?;
        let reserved = match reserved {
            Answer::Value(reserved) => reserved,
            Answer::Refused(error) => return Ok((Reserved::Refused(error), tick)),
        };
        let upload_url = match Reservation::decode(reserved)? {
            Reservation::Bound(storage_id) => return Ok((Reserved::Bound(storage_id), tick)),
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
        Ok((Reserved::Posting, tick))
    }

    /// Drops an upload the deployment refused to reserve, as one whose bytes the store does not
    /// hold: no upload will map its file, so replays naming it settle refused.
    fn delete(&mut self, session: &Session, upload: &PendingUpload) -> RemoteResult<()> {
        self.claimed.retain(|held| *held != upload.local_storage_id);
        let local_storage_id = upload.local_storage_id.clone();
        session.store.write(move |store| {
            store.upload().delete(&local_storage_id)?;
            Ok(())
        })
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
            Answer::Value(bound) => {
                self.complete(session, upload, Reservation::bound(bound)?, "posted")?;
                Ok(tick)
            }
            Answer::Refused(error) => {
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

    /// Binds the file `receipt` names to the reservation of the replica it was posted under.
    async fn bind(
        session: &mut Session,
        pushes: &mut PushLane,
        upload: &PendingUpload,
        receipt: &UploadReceipt,
    ) -> RemoteResult<(Answer, RemoteTick)> {
        let request = Upload {
            replica: &Self::replica(receipt.replica)?,
            pending: upload,
            runtime: &session.config.runtime,
        }
        .bind(&receipt.storage_id);
        Self::push(session, pushes, request).await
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

    /// Pushes a reservation or a binding. The deployment refuses an upload only as
    /// `EMBEDDED_INVALID_ARGUMENT`; any other failure may not recur.
    async fn push(
        session: &mut Session,
        pushes: &mut PushLane,
        args: ConvexArgs,
    ) -> RemoteResult<(Answer, RemoteTick)> {
        let (result, tick) = session
            .mutation(pushes, protocol::push_function()?, args)
            .await?;
        let refused = matches!(
            &result,
            FunctionResult::ConvexError(error) if Self::code(&error.data) == Some("EMBEDDED_INVALID_ARGUMENT")
        );
        let FunctionResult::Value(value) = result else {
            let error = function_result_error(WIRE_ENDPOINT_PUSH, &result);
            return if refused {
                Ok((Answer::Refused(error), tick))
            } else {
                Err(error)
            };
        };
        Ok((Answer::Value(value), tick))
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
