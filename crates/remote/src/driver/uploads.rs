//! Draining pending uploads through the push endpoint's reservations and the host uploader.

use storage::{IdMappingContent, PendingUpload, UploadLeaseWrite, WIRE_ENDPOINT_PUSH};

use super::{
    dispatch::PushLane,
    session::{function_result_error, Session},
    UPLOAD_DRAIN_LIMIT,
};
use crate::{
    codec, protocol,
    sync::{FunctionResult, Value},
    upload::{RemoteUploadRequest, RemoteUploader, Reservation, Upload},
    ConvexArgs, RemoteError, RemoteResult, RemoteTick,
};

/// The upload lane: the host's blob transfer between a push that reserves the upload and one
/// that binds the file it stored.
pub(super) struct Uploads {
    uploader: Box<dyn RemoteUploader + Send>,
}

impl Uploads {
    #[must_use]
    pub(super) fn new(uploader: Box<dyn RemoteUploader + Send>) -> Self {
        Self { uploader }
    }

    pub(super) async fn drain(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if !session
            .store
            .read(|store| Ok(store.upload().has_pending()?))?
        {
            return Ok(tick);
        }
        for _ in 0..UPLOAD_DRAIN_LIMIT {
            let Some(claimed) = Self::claim(session)? else {
                break;
            };
            let (upload, blob) = match claimed {
                Claimed::Mapped(upload, storage_id) => {
                    Self::complete(session, &upload, storage_id, "mapped")?;
                    continue;
                }
                Claimed::Unsent(upload, blob) => (upload, blob),
            };
            match self.upload_claimed(session, pushes, &upload, blob).await {
                Ok((storage_id, upload_tick)) => {
                    tick.merge(upload_tick);
                    Self::complete(session, &upload, storage_id, "claimed")?;
                }
                Err(error) => {
                    let now_ms = session.clock.now_ms()?;
                    session.store.write(move |store| {
                        Ok(store.upload().lease().write(UploadLeaseWrite::Pending {
                            local_storage_id: upload.local_storage_id,
                            now_ms,
                        })?)
                    })?;
                    return Err(error);
                }
            }
        }
        Ok(tick)
    }

    /// Claim the next pending upload, with what completing it needs: the hosted storage id an
    /// earlier attempt already mapped, or the local bytes to send.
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
            let blob = store
                .blob()
                .read(&upload.local_storage_id)?
                .ok_or_else(|| {
                    RemoteError::Protocol(format!(
                        "pending upload {} is missing local blob bytes",
                        upload.local_storage_id
                    ))
                })?;
            Ok(Some(Claimed::Unsent(upload, blob)))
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

    async fn upload_claimed(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        upload: &PendingUpload,
        bytes: Vec<u8>,
    ) -> RemoteResult<(String, RemoteTick)> {
        let size = i64::try_from(bytes.len()).map_err(|_| {
            RemoteError::Protocol(format!(
                "pending upload {} is too large to size as i64",
                upload.local_storage_id
            ))
        })?;
        if size != upload.size {
            return Err(RemoteError::Protocol(format!(
                "pending upload {} size mismatch: queue={}, blob={}",
                upload.local_storage_id, upload.size, size
            )));
        }
        if codec::sha256_hex(&bytes) != upload.sha256 {
            return Err(RemoteError::Protocol(format!(
                "pending upload {} sha256 mismatch",
                upload.local_storage_id
            )));
        }
        let replica = session.replica()?;
        // The binding is sent after a round trip that borrows the session mutably.
        let runtime = session.config.runtime.clone();
        let request = Upload {
            replica: &replica,
            pending: upload,
            runtime: &runtime,
        };
        let (reserved, mut tick) = Self::push(session, pushes, request.reserve()?).await?;
        let upload_url = match Reservation::decode(reserved)? {
            Reservation::Bound(storage_id) => return Ok((storage_id, tick)),
            Reservation::Url(upload_url) => upload_url,
        };
        Self::held(session, upload)?;
        let receipt = self
            .uploader
            .upload(RemoteUploadRequest {
                bytes,
                content_type: upload.content_type.clone(),
                local_storage_id: upload.local_storage_id.clone(),
                sha256: upload.sha256.clone(),
                size: upload.size,
                upload_url,
            })
            .await?;
        if receipt.storage_id.is_empty() {
            return Err(RemoteError::protocol(
                "upload response returned empty storageId",
            ));
        }
        Self::held(session, upload)?;
        let (bound, bind_tick) =
            Self::push(session, pushes, request.bind(&receipt.storage_id)).await?;
        tick.merge(bind_tick);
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

    /// Fails unless this store instance still holds the upload claimed.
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
    Unsent(PendingUpload, Vec<u8>),
}
