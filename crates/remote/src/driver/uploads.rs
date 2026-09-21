//! Draining pending uploads through `embedded:upload` and the host uploader.

use convex::base_client::FunctionResult;
use storage::{IdMappingContent, PendingUpload, UploadLeaseWrite, WIRE_ENDPOINT_UPLOAD};

use super::{
    dispatch::PushLane,
    session::{function_result_error, Session},
    UPLOAD_DRAIN_LIMIT,
};
use crate::{
    codec, protocol, upload,
    upload::{RemoteUploadRequest, RemoteUploader},
    RemoteError, RemoteResult, RemoteTick,
};

/// The upload lane: the host's blob transfer behind the `embedded:upload` lease protocol.
pub(super) struct Uploads {
    uploader: Box<dyn RemoteUploader + Send>,
}

impl Uploads {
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
        let owner = format!("remote:{}", session.replica()?.as_str());
        for _ in 0..UPLOAD_DRAIN_LIMIT {
            let Some(claimed) = Self::claim(session, &owner)? else {
                break;
            };
            let (upload, blob) = match claimed {
                Claimed::Mapped(upload, storage_id) => {
                    Self::complete(session, &upload, &owner, storage_id, "mapped")?;
                    continue;
                }
                Claimed::Unsent(upload, blob) => (upload, blob),
            };
            match self
                .upload_claimed(session, pushes, &upload, blob, &owner)
                .await
            {
                Ok((storage_id, upload_tick)) => {
                    tick.merge(upload_tick);
                    Self::complete(session, &upload, &owner, storage_id, "claimed")?;
                }
                Err(error) => {
                    let owner = owner.clone();
                    let now_ms = session.clock.now_ms()?;
                    session.store.write(move |store| {
                        Ok(store.upload().lease().write(UploadLeaseWrite::Pending {
                            local_storage_id: upload.local_storage_id,
                            owner,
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
    fn claim(session: &Session, owner: &str) -> RemoteResult<Option<Claimed>> {
        let (now_ms, lease_until) = Self::lease(session)?;
        let owner = owner.to_owned();
        session.store.write(move |store| {
            let Some(upload) = store.upload().lease().write(UploadLeaseWrite::Claimed {
                local_storage_id: None,
                owner,
                now_ms,
                lease_until,
            })?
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
        owner: &str,
        storage_id: String,
        what: &str,
    ) -> RemoteResult<()> {
        let local_storage_id = upload.local_storage_id.clone();
        let owner = owner.to_owned();
        let now_ms = session.clock.now_ms()?;
        let completed = session.store.write(move |store| {
            Ok(store
                .upload()
                .complete(&local_storage_id, &owner, &storage_id, now_ms)?)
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
        owner: &str,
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
        let args = upload::args(upload, &session.config.runtime)?;
        let (result, result_tick) = session
            .mutation(pushes, protocol::upload_function()?, args)
            .await?;
        let FunctionResult::Value(value) = result else {
            return Err(function_result_error(WIRE_ENDPOINT_UPLOAD, &result));
        };
        let upload_url = upload::UploadUrl::decode(value)?;
        Self::renew_lease(session, upload, owner)?;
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
            return Err(RemoteError::Protocol(
                "upload response returned empty storageId".to_owned(),
            ));
        }
        Self::renew_lease(session, upload, owner)?;
        Ok((receipt.storage_id, result_tick))
    }

    fn renew_lease(session: &Session, upload: &PendingUpload, owner: &str) -> RemoteResult<()> {
        let (now_ms, lease_until) = Self::lease(session)?;
        let (local_storage_id, owner) = (upload.local_storage_id.clone(), owner.to_owned());
        let renewed = session.store.write(move |store| {
            Ok(store.upload().lease().write(UploadLeaseWrite::Claimed {
                local_storage_id: Some(local_storage_id),
                owner,
                now_ms,
                lease_until,
            })?)
        })?;
        if renewed.is_some() {
            Ok(())
        } else {
            Err(RemoteError::Protocol(format!(
                "claimed upload {} lost its lease",
                upload.local_storage_id
            )))
        }
    }

    /// A lease taken now runs until the operation timeout.
    fn lease(session: &Session) -> RemoteResult<(i64, i64)> {
        let now_ms = session.clock.now_ms()?;
        let lease_until = now_ms.saturating_add(
            i64::try_from(session.config.timing.operation_timeout.as_millis()).unwrap_or(i64::MAX),
        );
        Ok((now_ms, lease_until))
    }
}

/// One claimed upload and what completing it needs.
enum Claimed {
    Mapped(PendingUpload, String),
    Unsent(PendingUpload, Vec<u8>),
}
