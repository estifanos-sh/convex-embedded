//! docs/spec/sync/remote.yaml, Uploaded

use crate::store::Access::Partition;
use std::collections::BTreeSet;

use storage::{
    PendingUpload, StorageError, UploadClaim, UploadLeaseWrite, UploadPlace, UploadReceipt,
    WIRE_ENDPOINT_PUSH,
};

use super::signed::Signed;
use super::{
    Effect,
    identity::function_result_error,
    link::Session,
    ops::{OpId, Retry, Waiter},
};
use crate::{
    RemoteError, RemoteResult, RemoteTick,
    envelope::UploadAnswer,
    protocol,
    push::ReplicaId,
    sync::{FunctionResult, Returned, Value},
    upload::{RemoteUploadReceipt, RemoteUploadReply, RemoteUploadRequest, Upload},
};

/// docs/spec/files/upload.yaml, Orphan
#[derive(Default)]
pub(super) struct Uploads {
    /// docs/spec/sync/remote.yaml, Uploaded
    claimed: BTreeSet<String>,
    walk: Walk,
    step: Step,
    /// docs/spec/sync/remote.yaml, Uploaded
    retry: Retry,
    /// docs/spec/files/upload.yaml, Twice
    struck: BTreeSet<String>,
}

/// docs/spec/sync/remote.yaml, Uploaded
#[derive(Default)]
struct Walk {
    after: Option<UploadPlace>,
    failed: Vec<String>,
}

/// docs/spec/sync/remote.yaml, Uploaded, Owed
#[derive(Default)]
enum Step {
    #[default]
    Rest,
    /// docs/spec/sync/remote.yaml, Owed
    Owed,
    /// docs/spec/sync/remote.yaml, Uploaded; docs/spec/storage/end.md, Failed
    Open {
        claimed: Option<Claimed>,
        pass: Pass,
    },
    /// docs/spec/sync/remote.yaml, Uploaded
    Reserved {
        upload: PendingUpload,
        content: u64,
        pass: Pass,
    },
    /// docs/spec/sync/remote.yaml, Uploaded
    Posted {
        op: OpId,
        upload: PendingUpload,
        pass: Pass,
    },
    /// docs/spec/sync/remote.yaml, Uploaded
    Bound { upload: PendingUpload, pass: Pass },
    /// docs/spec/sync/remote.yaml, Uploaded
    Ended { pass: Pass },
    /// docs/spec/files/upload.yaml, Partitioned
    Unbound,
}

/// docs/spec/sync/remote.yaml, Owed
#[derive(Clone, Copy)]
enum Pass {
    Clear,
    Owed,
}

/// docs/spec/files/upload.yaml, Bind, Partitioned
enum Bind {
    Ended,
    Unbound,
    Refused(RemoteError),
}

/// docs/spec/files/upload.yaml, Bind
enum Answer {
    Value(Returned),
    Refused(RemoteError),
    Rejected(RemoteError),
}

/// docs/spec/sync/remote.yaml, Uploaded
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Posted {
    pub(crate) claim: UploadClaim,
    pub(crate) replica: [u8; 16],
    pub(crate) content: u64,
}

/// docs/spec/sync/remote.yaml, Uploaded
pub(crate) enum Settled {
    /// docs/spec/sync/remote.yaml, Uploaded
    Held(UploadReceipt),
    /// docs/spec/sync/remote.yaml, Uploaded
    Released,
    /// docs/spec/sync/remote.yaml, Uploaded
    Failed(RemoteError),
    Refused(RemoteError),
}

impl Posted {
    /// docs/spec/sync/remote.yaml, Uploaded
    pub(crate) fn settle(
        &self,
        store: &storage::Step<'_>,
        reply: Result<(u32, &str), &str>,
        hold: bool,
        now_ms: i64,
    ) -> Result<Settled, StorageError> {
        let receipt = reply
            .map_err(|error| RemoteError::Transport(error.to_owned()))
            .and_then(RemoteUploadReceipt::decode)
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
    /// docs/spec/sync/remote.yaml, Uploaded
    pub(super) fn retrying(&self) -> bool {
        self.retry.waiting()
    }

    /// docs/spec/sync/remote.yaml, Uploaded
    pub(super) fn failing(&self) -> bool {
        self.retry.failing()
    }

    /// docs/spec/sync/remote.yaml, Uploaded
    pub(super) fn retry(&mut self) {
        if self.retry.waiting() {
            self.retry.fired();
            self.owe();
        }
    }

    /// docs/spec/sync/remote.yaml, Owed
    pub(super) fn owe(&mut self) {
        match &mut self.step {
            Step::Rest | Step::Owed => self.step = Step::Owed,
            Step::Unbound => {}
            Step::Open { pass, .. }
            | Step::Reserved { pass, .. }
            | Step::Posted { pass, .. }
            | Step::Bound { pass, .. }
            | Step::Ended { pass } => *pass = Pass::Owed,
        }
    }

    /// docs/spec/files/upload.yaml, Partitioned
    pub(super) fn rebind(&mut self) {
        if let Step::Unbound = self.step {
            self.step = Step::Owed;
        }
    }

    /// docs/spec/sync/remote.yaml, Owed
    pub(super) const fn owed(&self) -> bool {
        matches!(self.step, Step::Owed | Step::Open { .. })
    }

    /// docs/spec/sync/remote.yaml, Uploaded, Owed
    pub(super) fn drain(
        &mut self,
        signed: Signed<'_>,
        session: &mut Session,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        // docs/spec/sync/reset.md, Pushed
        if !self.owed() || self.retry.waiting() || session.epoch()?.is_none() {
            return Ok(());
        }
        if let Step::Open { .. } = self.step {
            return self.walking(signed, session, tick);
        }
        if session
            .store
            .step(Partition, |store| Ok(store.upload().has_pending()?))?
        {
            self.walk_on(signed, session, tick, Pass::Clear)
        } else {
            self.end(session, Pass::Clear)
        }
    }

    /// docs/spec/sync/remote.yaml, Uploaded
    pub(super) fn answered(
        &mut self,
        signed: Signed<'_>,
        session: &mut Session,
        result: FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        match &self.step {
            Step::Reserved {
                upload,
                content,
                pass,
            } => {
                let upload = upload.clone();
                let (content, pass) = (*content, *pass);
                let reserved = match Self::classify(result) {
                    Ok(Answer::Value(reserved)) => UploadAnswer::decode(reserved.bytes()).map(Some),
                    Ok(Answer::Refused(error) | Answer::Rejected(error)) => {
                        tick.diagnostic(error.cause());
                        Ok(None)
                    }
                    Err(error) => Err(error),
                };
                match reserved {
                    Ok(Some(UploadAnswer::Stored { storage_id })) => {
                        self.complete(session, tick, &upload, storage_id, "reserved")?;
                    }
                    Ok(Some(UploadAnswer::Unbound)) => {
                        self.unbind(session, &upload, pass)?;
                        return Ok(());
                    }
                    Ok(Some(UploadAnswer::Url { upload_url })) => {
                        if let Some(claim) = Self::claimed(session, &upload)? {
                            self.post(signed, session, upload, content, upload_url, claim, pass)?;
                            return Ok(());
                        }
                        let error = lost(&upload.local_storage_id);
                        self.failed(tick, upload, error)?;
                    }
                    Ok(None) => self.delete(session, &upload)?,
                    Err(error @ RemoteError::Protocol(_)) => {
                        self.strike(session, tick, upload, &error)?;
                    }
                    Err(error) => self.failed(tick, upload, error)?,
                }
                self.walk_on(signed, session, tick, pass)?;
            }
            Step::Bound { upload, pass } => {
                let (upload, pass) = (upload.clone(), *pass);
                match self.bound(session, tick, &upload, result) {
                    Ok(Bind::Unbound) => self.unbind(session, &upload, pass)?,
                    // docs/spec/sync/remote.yaml, Owed
                    Ok(Bind::Ended) => {
                        self.step = Step::Owed;
                        self.walk_on(signed, session, tick, pass)?;
                    }
                    Ok(Bind::Refused(error)) | Err(error @ RemoteError::Protocol(_)) => {
                        let struck = self.strike(session, tick, upload, &error)?;
                        self.step = Step::Owed;
                        if struck {
                            self.walk_on(signed, session, tick, pass)?;
                        } else {
                            self.end(session, pass)?;
                        }
                    }
                    Err(error @ RemoteError::Storage(_)) => return Err(error),
                    Err(error) => {
                        self.step = Step::Owed;
                        self.walk.failed.push(upload.local_storage_id);
                        self.end(session, pass)?;
                        Self::survive(tick, error)?;
                    }
                }
            }
            Step::Rest
            | Step::Owed
            | Step::Open { .. }
            | Step::Posted { .. }
            | Step::Ended { .. }
            | Step::Unbound => {
                session.ops.stale = session.ops.stale.saturating_add(1);
            }
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Uploaded
    pub(super) fn uploaded(
        &mut self,
        session: &mut Session,
        op: OpId,
        reply: &Result<RemoteUploadReply, String>,
        hold: bool,
    ) -> RemoteResult<Option<Settled>> {
        let own = matches!(self.step, Step::Posted { op: posting, .. } if posting == op);
        let Some(posted) = session.ops.post(op)? else {
            return Ok(None);
        };
        let settled = session.store.step(crate::store::Access::Session, |store| {
            Ok(posted.settle(
                store,
                reply
                    .as_ref()
                    .map(|r| (r.status, r.body.as_str()))
                    .map_err(String::as_str),
                own && hold,
                session.clock.now_ms(),
            )?)
        })?;
        session.ops.posted(op);
        if !own {
            self.owe();
        }
        Ok(own.then_some(settled))
    }

    pub(super) fn settled(
        &mut self,
        session: &mut Session,
        settled: &Settled,
        signed: Option<Signed<'_>>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<bool> {
        let Step::Posted { upload, pass, .. } = &self.step else {
            return Ok(false);
        };
        let mut pass = *pass;
        match settled {
            Settled::Held(receipt) => {
                if let Some(signed) = signed {
                    self.bind(signed, session, upload.clone(), receipt, pass)?;
                } else {
                    // docs/spec/sync/auth/switch.yaml, Paused
                    let id = upload.local_storage_id.clone();
                    Self::release(session, std::iter::once(&id))?;
                    self.claimed.remove(&id);
                    self.end(session, Pass::Owed)?;
                }
                return Ok(false);
            }
            Settled::Released => {
                self.claimed.remove(&upload.local_storage_id);
                pass = Pass::Owed;
            }
            Settled::Failed(error) => {
                self.walk.failed.push(upload.local_storage_id.clone());
                if matches!(error, RemoteError::Transport(_)) {
                    tick.notice(error.cause());
                } else {
                    tick.diagnostic(error.cause());
                }
            }
            Settled::Refused(error) => {
                if self.strike(session, tick, upload.clone(), error)? {
                    pass = Pass::Owed;
                }
            }
        }
        self.step = Step::Ended { pass };
        Ok(true)
    }

    /// docs/spec/sync/remote.yaml, Uploaded
    pub(super) fn ended(&mut self, session: &Session) -> RemoteResult<()> {
        let Step::Ended { pass } = self.step else {
            return Ok(());
        };
        self.end(session, pass)
    }

    /// docs/spec/sync/remote.yaml, Uploaded; docs/spec/files/upload.yaml, Release
    pub(super) fn abandon(&mut self, session: &mut Session) -> RemoteResult<()> {
        let posted = match &self.step {
            Step::Posted { upload, .. } => Some(&upload.local_storage_id),
            _ => None,
        };
        Self::release(
            session,
            self.claimed.iter().filter(|id| Some(*id) != posted),
        )?;
        // docs/spec/sync/remote.yaml, Owed
        self.step = Step::Owed;
        self.walk = Walk::default();
        self.claimed.clear();
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Uploaded
    fn walk_on(
        &mut self,
        signed: Signed<'_>,
        session: &mut Session,
        tick: &mut RemoteTick,
        pass: Pass,
    ) -> RemoteResult<()> {
        self.step = Step::Open {
            claimed: None,
            pass,
        };
        self.walking(signed, session, tick)
    }

    /// docs/spec/sync/remote.yaml, Uploaded
    fn walking(
        &mut self,
        signed: Signed<'_>,
        session: &mut Session,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        while let Step::Open { claimed, pass } = &self.step {
            let pass = *pass;
            let Some(claimed) = claimed.clone() else {
                let claimed = self.claim(session)?;
                if claimed.is_none() {
                    return self.end(session, pass);
                }
                self.step = Step::Open { claimed, pass };
                continue;
            };
            match claimed {
                Claimed::Leased(upload) => {
                    let claimed = Some(Self::read(session, upload)?);
                    self.step = Step::Open { claimed, pass };
                    continue;
                }
                Claimed::Mapped(upload, storage_id) => {
                    self.complete(session, tick, &upload, storage_id, "mapped")?;
                }
                Claimed::Unsendable(upload, reason) => {
                    self.delete(session, &upload)?;
                    tick.diagnostic(reason);
                }
                Claimed::Posted(upload, receipt) => {
                    return self.bind(signed, session, upload, &receipt, pass);
                }
                Claimed::Unsent(upload, content, handle) => {
                    let replica = session
                        .store
                        .step(Partition, |store| Ok(store.replica().id()?))?;
                    let request = Upload {
                        replica: &ReplicaId::held(storage::Replica {
                            id: replica,
                            key: None,
                        })?,
                        partition: &session.store.partition()?,
                        pending: &upload,
                        runtime: &session.config.runtime,
                        epoch: &session.read_epoch()?,
                    }
                    .reserve(handle.as_deref());
                    match request {
                        Ok(request) => {
                            session.mutation(
                                Waiter::Upload,
                                protocol::push_function()?,
                                request,
                            )?;
                            self.step = Step::Reserved {
                                upload,
                                content,
                                pass,
                            };
                            return Ok(());
                        }
                        Err(error) => self.failed(tick, upload, error)?,
                    }
                }
            }
            self.step = Step::Open {
                claimed: None,
                pass,
            };
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Uploaded
    fn bind(
        &mut self,
        _: Signed<'_>,
        session: &mut Session,
        upload: PendingUpload,
        receipt: &UploadReceipt,
        pass: Pass,
    ) -> RemoteResult<()> {
        let request = Upload {
            replica: &ReplicaId::held(storage::Replica {
                id: receipt.replica,
                key: None,
            })?,
            partition: &session.store.partition()?,
            pending: &upload,
            runtime: &session.config.runtime,
            epoch: &session.read_epoch()?,
        }
        .bind(&receipt.storage_id);
        session.mutation(Waiter::Upload, protocol::push_function()?, request)?;
        self.step = Step::Bound { upload, pass };
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "docs/spec/sync/remote.yaml, Uploaded"
    )]
    /// docs/spec/sync/remote.yaml, Uploaded
    fn post(
        &mut self,
        _: Signed<'_>,
        session: &mut Session,
        upload: PendingUpload,
        content: u64,
        upload_url: String,
        claim: UploadClaim,
        pass: Pass,
    ) -> RemoteResult<()> {
        let replica = session
            .store
            .step(Partition, |store| Ok(store.replica().id()?))?;
        let op = session.ops.upload(Posted {
            claim,
            replica,
            content,
        })?;
        session.effects.push(Effect::Upload {
            op,
            request: RemoteUploadRequest {
                size: upload.size,
                content_type: upload.content_type.clone(),
                upload_url,
            },
        });
        self.step = Step::Posted { op, upload, pass };
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Uploaded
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

    /// docs/spec/sync/remote.yaml, Uploaded, Owed
    fn end(&mut self, session: &Session, pass: Pass) -> RemoteResult<()> {
        Self::release(session, self.walk.failed.iter())?;
        let walk = std::mem::take(&mut self.walk);
        self.retry = if walk.failed.is_empty() {
            Retry::Clear
        } else {
            Retry::Backoff
        };
        for upload in walk.failed {
            self.claimed.remove(&upload);
        }
        self.step = match pass {
            Pass::Clear => Step::Rest,
            Pass::Owed => Step::Owed,
        };
        Ok(())
    }

    /// docs/spec/files/upload.yaml, One
    fn survive(tick: &mut RemoteTick, error: RemoteError) -> RemoteResult<()> {
        match error {
            RemoteError::Protocol(_) => tick.diagnostic(error.cause()),
            RemoteError::Transport(_) => tick.notice(error.cause()),
            _ => return Err(error),
        }
        Ok(())
    }

    /// docs/spec/files/upload.yaml, Partitioned
    fn unbind(
        &mut self,
        session: &Session,
        upload: &PendingUpload,
        pass: Pass,
    ) -> RemoteResult<()> {
        Self::release(session, std::iter::once(&upload.local_storage_id))?;
        self.claimed.remove(&upload.local_storage_id);
        self.end(session, pass)?;
        self.step = Step::Unbound;
        Ok(())
    }

    fn release<'a>(
        session: &Session,
        uploads: impl Iterator<Item = &'a String>,
    ) -> RemoteResult<()> {
        let mut uploads = uploads.peekable();
        if uploads.peek().is_none() {
            return Ok(());
        }
        let now_ms = session.clock.now_ms();
        session.store.step(Partition, move |store| {
            for local_storage_id in uploads {
                store.upload().lease().write(UploadLeaseWrite::Unclaimed {
                    local_storage_id: local_storage_id.clone(),
                    now_ms,
                })?;
            }
            Ok(())
        })
    }

    /// docs/spec/sync/remote.yaml, Uploaded
    fn claim(&mut self, session: &Session) -> RemoteResult<Option<Claimed>> {
        let now_ms = session.clock.now_ms();
        let (after, posting) = (self.walk.after.clone(), session.ops.posts());
        let leased = session.store.step(Partition, move |store| {
            Ok(store.upload().lease().write(UploadLeaseWrite::Claimed {
                now_ms,
                after,
                posting,
            })?)
        })?;
        self.walk.after = leased.as_ref().map(PendingUpload::place);
        if let Some(upload) = &leased {
            self.claimed.insert(upload.local_storage_id.clone());
        }
        Ok(leased.map(Claimed::Leased))
    }

    /// docs/spec/sync/remote.yaml, Uploaded
    fn read(session: &Session, upload: PendingUpload) -> RemoteResult<Claimed> {
        session.store.step(Partition, move |store| {
            let mapped = value::RowId::decode(&upload.local_storage_id)
                .map(|id| store.id().mapping("_storage", id))
                .transpose()?
                .flatten()
                .and_then(|mapping| mapping.mapping.hosted().map(str::to_owned));
            if let Some(storage_id) = mapped {
                return Ok(Claimed::Mapped(upload, storage_id));
            }
            if let Some(receipt) = upload.receipt.clone() {
                return Ok(Claimed::Posted(upload, receipt));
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
                Some(body) if !upload.sealed => {
                    return Ok(Claimed::Unsent(upload, body.content, None));
                }
                // docs/spec/fields/sealed.yaml, Stated
                Some(body) => match store
                    .file()
                    .head(body.content)?
                    .as_deref()
                    .map(seal::sealed_under)
                {
                    Some(Ok(under)) => {
                        let handle = value::Hex::encode(&under.handle);
                        return Ok(Claimed::Unsent(upload, body.content, Some(handle)));
                    }
                    _ => format!(
                        "pending upload {} is stated sealed and is no envelope",
                        upload.local_storage_id
                    ),
                },
            };
            Ok(Claimed::Unsendable(upload, unsendable))
        })
    }

    /// docs/spec/sync/remote.yaml, Uploaded
    fn complete(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        upload: &PendingUpload,
        storage_id: String,
        what: &str,
    ) -> RemoteResult<()> {
        let local_storage_id = upload.local_storage_id.clone();
        let now_ms = session.clock.now_ms();
        let completed = session.store.step(Partition, move |store| {
            Ok(store
                .upload()
                .complete(&local_storage_id, &storage_id, now_ms)?)
        })?;
        self.claimed.remove(&upload.local_storage_id);
        self.struck.remove(&upload.local_storage_id);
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

    /// docs/spec/sync/remote.yaml, Uploaded
    fn delete(&mut self, session: &Session, upload: &PendingUpload) -> RemoteResult<()> {
        let local_storage_id = upload.local_storage_id.clone();
        session.store.step(Partition, move |store| {
            store.upload().delete(&local_storage_id)?;
            Ok(())
        })?;
        self.claimed.remove(&upload.local_storage_id);
        self.struck.remove(&upload.local_storage_id);
        Ok(())
    }

    /// docs/spec/files/upload.yaml, Bind
    fn bound(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        upload: &PendingUpload,
        result: FunctionResult,
    ) -> RemoteResult<Bind> {
        match Self::classify(result)? {
            Answer::Value(bound) => match UploadAnswer::decode(bound.bytes())? {
                UploadAnswer::Stored { storage_id } => {
                    self.complete(session, tick, upload, storage_id, "posted")?;
                    Ok(Bind::Ended)
                }
                UploadAnswer::Unbound => Ok(Bind::Unbound),
                UploadAnswer::Url { .. } => Err(RemoteError::protocol(
                    "upload binding must answer storageId or unbound",
                )),
            },
            Answer::Refused(error) => {
                let local_storage_id = upload.local_storage_id.clone();
                let now_ms = session.clock.now_ms();
                session.store.step(Partition, move |store| {
                    store.upload().receipt().forget(&local_storage_id, now_ms)?;
                    Ok(())
                })?;
                Ok(Bind::Refused(error))
            }
            Answer::Rejected(error) => {
                tick.diagnostic(error.cause());
                self.delete(session, upload)?;
                Ok(Bind::Ended)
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

    /// docs/spec/sync/remote.yaml, Uploaded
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

    /// docs/spec/sync/remote.yaml, Uploaded
    fn claimed(session: &Session, upload: &PendingUpload) -> RemoteResult<Option<UploadClaim>> {
        let local_storage_id = upload.local_storage_id.clone();
        session.store.step(Partition, move |store| {
            Ok(store.upload().lease().claim(&local_storage_id)?)
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn lost(local_storage_id: &str) -> RemoteError {
    RemoteError::Protocol(format!("claimed upload {local_storage_id} lost its lease"))
}

/// docs/spec/sync/remote.yaml, Uploaded
#[derive(Clone)]
enum Claimed {
    /// docs/spec/storage/end.md, Failed
    Leased(PendingUpload),
    Mapped(PendingUpload, String),
    /// docs/spec/sync/remote.yaml, Uploaded
    Posted(PendingUpload, UploadReceipt),
    /// docs/spec/fields/sealed.yaml, Stated
    Unsent(PendingUpload, u64, Option<String>),
    /// docs/spec/sync/remote.yaml, Uploaded
    Unsendable(PendingUpload, String),
}
