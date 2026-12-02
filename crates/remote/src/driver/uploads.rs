//! Draining pending uploads through the push endpoint's reservations and the host's POST.

use std::collections::BTreeSet;

use storage::{
    EmbeddedStore, IdMappingContent, PendingUpload, StorageError, UploadClaim, UploadLeaseWrite,
    UploadPlace, UploadReceipt, WIRE_ENDPOINT_PUSH,
};

use super::{
    Effect,
    ops::{Host, OpId, Retry, Waiter},
    session::{Session, function_result_error},
};
use crate::{
    RemoteError, RemoteResult, RemoteTick, protocol,
    push::ReplicaId,
    sync::{FunctionResult, Returned, Value},
    upload::{RemoteUploadReceipt, RemoteUploadReply, RemoteUploadRequest, Reservation, Upload},
};

/// The upload lane: the host's blob transfer between a push that reserves the upload and one
/// that binds the file it stored.
///
/// The transfer runs beside the driver, never inside a turn: a reservation that answers an upload
/// URL hands the host its POST (`Effect::Upload`), and pushes, feeds and pages carry on while the
/// bytes move. The POST's answer (`Input::Uploaded`) keeps the file it stored as the upload's
/// receipt and binds it: a binding that fails leaves the receipt for a retry to bind, so a file's
/// bytes are posted once. The lane moves one file at a time, so a replica holds at most one
/// unbound reservation.
///
/// A POST outlives its lane (docs/spec/files/upload.yaml, Orphan): its operation carries the claim it was
/// issued under ([`Posted`]), and its answer is kept as its upload's receipt in the partition the
/// upload was claimed in, whichever driver takes it, if any, and wherever the store stands then.
/// Until it comes, no walk claims that upload again.
#[derive(Default)]
pub(super) struct Uploads {
    /// Every upload the lane holds claimed, which [`Self::abandon`] lets go of however the driver
    /// ends, but the one its POST in flight holds: a claim of this stay passes by an upload this
    /// stay holds.
    claimed: BTreeSet<String>,
    walk: Walk,
    step: Step,
    /// The last walk released an upload it could not move: the next waits for the host's
    /// reconnect clock, and the lane has not ended a walk without failure since.
    retry: Retry,
    /// The clock fired since the walk that failed: the next turn walks again.
    owed: bool,
    /// docs/spec/files/upload.yaml, Twice
    struck: BTreeSet<String>,
}

/// The lane's walk of the upload queue, from its front to its end, once: a request or a POST
/// pauses it and its answer carries it on. Each claim passes the place of the one before, so an
/// upload the deployment refused never stands in front of those behind it. The uploads it could
/// not move stay claimed until it ends, so no claim of the walk meets them again, and are then
/// released for the next walk.
#[derive(Default)]
struct Walk {
    after: Option<UploadPlace>,
    failed: Vec<String>,
}

/// What the lane waits on.
#[derive(Default)]
enum Step {
    #[default]
    Idle,
    /// The reservation of `upload`, whose bytes `content` holds.
    Reserving { upload: PendingUpload, content: u64 },
    /// The host's POST `op` of `upload`'s bytes.
    Posting { op: OpId, upload: PendingUpload },
    /// The binding of the file its receipt names to `upload`.
    Binding { upload: PendingUpload },
}

/// What the deployment answered a reservation or a binding: its value; its refusal of the
/// upload, `EMBEDDED_INVALID_ARGUMENT`, which a reservation asking again would only repeat but a
/// binding's new reservation and POST may cure; or its rejection of the file a binding names,
/// `EMBEDDED_REJECTED`, which no attempt cures (docs/spec/files/upload.yaml, Bind).
enum Answer {
    Value(Returned),
    Refused(RemoteError),
    Rejected(RemoteError),
}

/// A POST the lane issued: the claim its answer settles, the replica whose reservation issued its
/// URL, and the content its bytes are read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Posted {
    pub(crate) claim: UploadClaim,
    pub(crate) replica: [u8; 16],
    pub(crate) content: u64,
}

/// What a POST's answer left on its upload.
pub(crate) enum Settled {
    /// The file it stored is the upload's receipt, and the lane that issued it still holds the
    /// upload claimed, to bind it.
    Held(UploadReceipt),
    /// The claim is let go for the next walk of its partition, the file kept as the receipt when
    /// the POST stored one.
    Released,
    /// The transfer failed, or the claim no longer holds its upload: the lane's walk fails it.
    Failed(RemoteError),
    Refused(RemoteError),
}

impl Posted {
    /// Settles the POST's answer `reply` on the upload its claim names, in the partition that
    /// claim was taken in and only while it still holds the upload: whatever partition the store
    /// stands in, nothing else is written. With `hold`, and while the store stands in that
    /// partition in the stay that claimed it, the claim stays for the issuing lane to bind.
    pub(crate) fn settle(
        &self,
        store: &EmbeddedStore,
        reply: Result<RemoteUploadReply, String>,
        hold: bool,
        now_ms: i64,
    ) -> Result<Settled, StorageError> {
        let receipt = reply
            .map_err(RemoteError::Transport)
            .and_then(|reply| RemoteUploadReceipt::decode(&reply))
            .map(|receipt| UploadReceipt {
                storage_id: receipt.storage_id,
                replica: self.replica,
            });
        let leases = store.upload().lease();
        if hold && leases.current(&self.claim) {
            return Ok(match receipt {
                Ok(receipt)
                    if store
                        .upload()
                        .receipt()
                        .keep(&self.claim, &receipt, now_ms)? =>
                {
                    Settled::Held(receipt)
                }
                Ok(_) => Settled::Failed(lost(self.claim.local_storage_id())),
                Err(error @ RemoteError::Protocol(_)) => Settled::Refused(error),
                Err(error) => Settled::Failed(error),
            });
        }
        leases.release(&self.claim, receipt.as_ref().ok(), now_ms)?;
        Ok(Settled::Released)
    }
}

impl Uploads {
    /// Whether the lane waits for the host's reconnect clock.
    pub(super) fn retrying(&self) -> bool {
        self.retry.waiting()
    }

    /// Whether a walk failed and no walk has ended without failure since.
    pub(super) fn failing(&self) -> bool {
        self.retry.failing()
    }

    /// The reconnect clock fired, or the network came up: the next turn walks again.
    pub(super) fn retry(&mut self) {
        if self.retry.waiting() {
            self.retry.fired();
            self.owed = true;
        }
    }

    /// Whether the clock fired for a walk that has not run yet.
    pub(super) const fn owed(&self) -> bool {
        self.owed
    }

    /// Carries the lane's walk on until a request or a POST pauses it or the walk ends, and moves
    /// nothing while one is under way or the lane waits for the clock.
    pub(super) fn drain(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        // A reservation names the epoch the store replicated: the lane stays owed until the
        // identity read that names it (docs/spec/sync/reset.md, Pushed).
        if !matches!(self.step, Step::Idle) || self.retry.waiting() || session.epoch()?.is_none() {
            return Ok(tick);
        }
        self.owed = false;
        if !session
            .store
            .read(|store| Ok(store.upload().has_pending()?))?
        {
            return Ok(tick);
        }
        self.walk_on(session, &mut tick)?;
        Ok(tick)
    }

    /// The deployment answered the reservation or binding on the wire. `next` carries the walk on
    /// after a binding; a lane fenced from replay pauses there.
    pub(super) fn answered(
        &mut self,
        session: &mut Session,
        result: FunctionResult,
        next: bool,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        match std::mem::take(&mut self.step) {
            Step::Reserving { upload, content } => {
                let reserved = match Self::classify(result) {
                    Ok(Answer::Value(reserved)) => Reservation::decode(&reserved).map(Some),
                    Ok(Answer::Refused(error) | Answer::Rejected(error)) => {
                        tick.diagnostic(error.cause());
                        Ok(None)
                    }
                    Err(error) => Err(error),
                };
                match reserved {
                    Ok(Some(Reservation::Bound(storage_id))) => {
                        self.complete(session, &mut tick, &upload, storage_id, "reserved")?;
                    }
                    Ok(Some(Reservation::Url(upload_url))) => {
                        if let Some(claim) = Self::claimed(session, &upload)? {
                            self.post(session, upload, content, upload_url, claim)?;
                            return Ok(tick);
                        }
                        let error = lost(&upload.local_storage_id);
                        self.failed(&mut tick, upload, error)?;
                    }
                    Ok(None) => self.delete(session, &upload)?,
                    Err(error @ RemoteError::Protocol(_)) => {
                        self.strike(session, &mut tick, upload, &error)?;
                    }
                    Err(error) => self.failed(&mut tick, upload, error)?,
                }
                self.walk_on(session, &mut tick)?;
            }
            Step::Binding { upload } => match self.bound(session, &mut tick, &upload, result) {
                Ok(None) => {
                    if next {
                        self.walk_on(session, &mut tick)?;
                    }
                }
                Ok(Some(error)) | Err(error @ RemoteError::Protocol(_)) => {
                    if self.strike(session, &mut tick, upload, &error)? && next {
                        self.walk_on(session, &mut tick)?;
                    } else {
                        self.end(session)?;
                    }
                }
                Err(error) => {
                    self.walk.failed.push(upload.local_storage_id);
                    self.end(session)?;
                    Self::survive(&mut tick, error)?;
                }
            },
            step @ (Step::Idle | Step::Posting { .. }) => {
                self.step = step;
                session.ops.stale = session.ops.stale.saturating_add(1);
            }
        }
        Ok(tick)
    }

    /// The host answered the POST `op`, which `posted` issued: the file it stored is kept as its
    /// upload's receipt. The lane's own POST binds it while the store stands where it claimed the
    /// upload; a failed transfer ends the walk, releasing its upload for the next, which waits for
    /// the clock. A POST an earlier driver issued, or one whose partition the store left, lets
    /// its claim go for that partition's next walk, owed now, as does the lane's own without
    /// `hold`, which ends its walk. Only a failure of the store ends the driver.
    pub(super) fn uploaded(
        &mut self,
        session: &mut Session,
        op: OpId,
        posted: &Posted,
        reply: Result<RemoteUploadReply, String>,
        hold: bool,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let own = matches!(self.step, Step::Posting { op: posting, .. } if posting == op);
        let hold = hold && !session.ops.mismatched;
        let settled = session
            .store
            .settle(posted, reply, own && hold, session.clock.now_ms())?;
        if !own {
            self.owed = true;
            return Ok(tick);
        }
        let Step::Posting { upload, .. } = std::mem::take(&mut self.step) else {
            return Ok(tick);
        };
        match settled {
            Settled::Held(receipt) => self.bind(session, upload, &receipt)?,
            Settled::Released => {
                self.claimed.remove(&upload.local_storage_id);
                self.owed = true;
                self.end(session)?;
            }
            Settled::Failed(error) => {
                self.walk.failed.push(upload.local_storage_id);
                self.end(session)?;
                Self::survive(&mut tick, error)?;
            }
            Settled::Refused(error) => {
                self.owed = self.strike(session, &mut tick, upload, &error)?;
                self.end(session)?;
            }
        }
        Ok(tick)
    }

    /// Lets go of every upload the lane holds claimed as the driver ends, so the next driver on
    /// this stay claims them again; a receipt stays with its upload. A POST in flight keeps its
    /// claim and its operation, which its answer settles.
    pub(super) fn abandon(&mut self, session: &mut Session) -> RemoteResult<()> {
        if let Step::Posting { upload, .. } = std::mem::take(&mut self.step) {
            self.claimed.remove(&upload.local_storage_id);
        }
        self.walk = Walk::default();
        let claimed = std::mem::take(&mut self.claimed);
        self.release(session, claimed.into_iter().collect())
    }

    /// Takes the walk's next uploads until one needs the deployment or the host, or the walk
    /// ends.
    fn walk_on(&mut self, session: &mut Session, tick: &mut RemoteTick) -> RemoteResult<()> {
        while let Some(claimed) = self.claim(session)? {
            match claimed {
                Claimed::Mapped(upload, storage_id) => {
                    self.complete(session, tick, &upload, storage_id, "mapped")?;
                }
                Claimed::Unsendable(reason) => tick.diagnostic(reason),
                Claimed::Posted(upload, receipt) => return self.bind(session, upload, &receipt),
                Claimed::Unsent(upload, content) => {
                    let replica = session.store.read(|store| Ok(store.replica().id()?))?;
                    let request = Upload {
                        replica: &Self::replica(replica)?,
                        pending: &upload,
                        runtime: &session.config.runtime,
                        epoch: &session.read_epoch()?,
                    }
                    .reserve();
                    match request {
                        Ok(request) => {
                            session.mutation(
                                Waiter::Upload,
                                protocol::push_function()?,
                                request,
                            )?;
                            self.step = Step::Reserving { upload, content };
                            return Ok(());
                        }
                        Err(error) => self.failed(tick, upload, error)?,
                    }
                }
            }
        }
        self.end(session)
    }

    /// Binds the file `receipt` names to the reservation of the replica it was posted under.
    fn bind(
        &mut self,
        session: &mut Session,
        upload: PendingUpload,
        receipt: &UploadReceipt,
    ) -> RemoteResult<()> {
        let request = Upload {
            replica: &Self::replica(receipt.replica)?,
            pending: &upload,
            runtime: &session.config.runtime,
            epoch: &session.read_epoch()?,
        }
        .bind(&receipt.storage_id);
        session.mutation(Waiter::Upload, protocol::push_function()?, request)?;
        self.step = Step::Binding { upload };
        Ok(())
    }

    /// Hands the host the POST of `upload`'s bytes, which `content` holds, to `upload_url`, under
    /// the claim the lane holds on it.
    fn post(
        &mut self,
        session: &mut Session,
        upload: PendingUpload,
        content: u64,
        upload_url: String,
        claim: UploadClaim,
    ) -> RemoteResult<()> {
        let replica = session.store.read(|store| Ok(store.replica().id()?))?;
        let op = session.ops.issue(Host::Post(Posted {
            claim,
            replica,
            content,
        }))?;
        session.effects.push(Effect::Upload {
            op,
            request: RemoteUploadRequest {
                size: upload.size,
                content_type: upload.content_type.clone(),
                upload_url,
            },
        });
        self.step = Step::Posting { op, upload };
        Ok(())
    }

    /// An upload the walk could not move: it stays claimed until the walk ends, reported as a
    /// diagnostic when the deployment answered so.
    fn failed(
        &mut self,
        tick: &mut RemoteTick,
        upload: PendingUpload,
        error: RemoteError,
    ) -> RemoteResult<()> {
        self.walk.failed.push(upload.local_storage_id);
        if !matches!(error, RemoteError::Protocol(_)) {
            return Err(error);
        }
        tick.diagnostic(error.cause());
        Ok(())
    }

    fn strike(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        upload: PendingUpload,
        error: &RemoteError,
    ) -> RemoteResult<bool> {
        if self.struck.contains(&upload.local_storage_id) {
            tick.diagnostic(error.cause());
            self.delete(session, &upload)?;
            return Ok(true);
        }
        tick.notice(error.cause());
        self.struck.insert(upload.local_storage_id.clone());
        self.walk.failed.push(upload.local_storage_id);
        Ok(false)
    }

    /// Ends the walk, releasing what it could not move: the next walk then waits for the clock.
    fn end(&mut self, session: &Session) -> RemoteResult<()> {
        let walk = std::mem::take(&mut self.walk);
        self.retry = if walk.failed.is_empty() {
            Retry::Clear
        } else {
            Retry::Waiting
        };
        self.release(session, walk.failed)
    }

    /// docs/spec/files/upload.yaml, One
    fn survive(tick: &mut RemoteTick, error: RemoteError) -> RemoteResult<()> {
        if matches!(error, RemoteError::Protocol(_)) {
            tick.diagnostic(error.cause());
        } else if error.is_transient() {
            tick.notice(error.cause());
        } else {
            return Err(error);
        }
        Ok(())
    }

    fn release(&mut self, session: &Session, uploads: Vec<String>) -> RemoteResult<()> {
        if uploads.is_empty() {
            return Ok(());
        }
        for upload in &uploads {
            self.claimed.remove(upload);
        }
        let now_ms = session.clock.now_ms();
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
            self.claimed.insert(upload.local_storage_id.clone());
        }
        Ok(claimed)
    }

    /// The upload claimed past `after`, and its place, which the walk's next claim passes. An
    /// upload a POST still unanswered holds is passed by.
    fn next(
        session: &Session,
        after: Option<UploadPlace>,
    ) -> RemoteResult<(Option<Claimed>, Option<UploadPlace>)> {
        let now_ms = session.clock.now_ms();
        let posting = session.ops.posts();
        session.store.write(move |store| {
            let Some(upload) = store.upload().lease().write(UploadLeaseWrite::Claimed {
                now_ms,
                after,
                posting,
            })?
            else {
                return Ok((None, None));
            };
            let place = Some(upload.place());
            let mapped = value::RowId::decode(&upload.local_storage_id)
                .map(|id| store.id().mapping("_storage", id))
                .transpose()?
                .flatten()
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

    /// Completes `upload` as the file the deployment stored as `storage_id`: the store files it
    /// under that id, and the rows naming it are named to `tick`.
    fn complete(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        upload: &PendingUpload,
        storage_id: String,
        what: &str,
    ) -> RemoteResult<()> {
        self.claimed.remove(&upload.local_storage_id);
        self.struck.remove(&upload.local_storage_id);
        let local_storage_id = upload.local_storage_id.clone();
        let now_ms = session.clock.now_ms();
        let completed = session.store.write(move |store| {
            Ok(store
                .upload()
                .complete(&local_storage_id, &storage_id, now_ms)?)
        })?;
        if let Some(commit) = completed {
            tick.rows_applied += commit.rows.len();
            tick.committed(&commit);
            Ok(())
        } else {
            Err(RemoteError::Protocol(format!(
                "{what} upload {} could not be completed",
                upload.local_storage_id
            )))
        }
    }

    /// Drops an upload the deployment refused to reserve, as one whose bytes the store does not
    /// hold: no upload will map its file, so replays naming it settle refused.
    fn delete(&mut self, session: &Session, upload: &PendingUpload) -> RemoteResult<()> {
        self.claimed.remove(&upload.local_storage_id);
        self.struck.remove(&upload.local_storage_id);
        let local_storage_id = upload.local_storage_id.clone();
        session.store.write(move |store| {
            store.upload().delete(&local_storage_id)?;
            Ok(())
        })
    }

    /// docs/spec/files/upload.yaml, Bind
    fn bound(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        upload: &PendingUpload,
        result: FunctionResult,
    ) -> RemoteResult<Option<RemoteError>> {
        match Self::classify(result)? {
            Answer::Value(bound) => {
                self.complete(session, tick, upload, Reservation::bound(&bound)?, "posted")?;
                Ok(None)
            }
            Answer::Refused(error) => {
                let local_storage_id = upload.local_storage_id.clone();
                let now_ms = session.clock.now_ms();
                session.store.write(move |store| {
                    store.upload().receipt().forget(&local_storage_id, now_ms)?;
                    Ok(())
                })?;
                Ok(Some(error))
            }
            Answer::Rejected(error) => {
                tick.diagnostic(error.cause());
                self.delete(session, upload)?;
                Ok(None)
            }
        }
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

    /// A reservation's or binding's answer. The deployment refuses an upload only as
    /// `EMBEDDED_INVALID_ARGUMENT` and rejects a bound file only as `EMBEDDED_REJECTED`; any other
    /// failure may not recur.
    fn classify(result: FunctionResult) -> RemoteResult<Answer> {
        let code = match &result {
            FunctionResult::ConvexError(error) => Self::code(&error.data),
            _ => None,
        };
        let answer: fn(RemoteError) -> Answer = match code {
            Some("EMBEDDED_INVALID_ARGUMENT") => Answer::Refused,
            Some("EMBEDDED_REJECTED") => Answer::Rejected,
            _ => {
                let FunctionResult::Value(value) = result else {
                    return Err(function_result_error(WIRE_ENDPOINT_PUSH, &result));
                };
                return Ok(Answer::Value(value));
            }
        };
        Ok(answer(function_result_error(WIRE_ENDPOINT_PUSH, &result)))
    }

    /// The claim this stay holds on `upload`, which its POST carries.
    fn claimed(session: &Session, upload: &PendingUpload) -> RemoteResult<Option<UploadClaim>> {
        let local_storage_id = upload.local_storage_id.clone();
        session
            .store
            .read(move |store| Ok(store.upload().lease().claim(&local_storage_id)?))
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn lost(local_storage_id: &str) -> RemoteError {
    RemoteError::Protocol(format!("claimed upload {local_storage_id} lost its lease"))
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
