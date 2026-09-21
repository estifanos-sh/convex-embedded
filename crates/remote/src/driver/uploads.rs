//! Draining pending uploads through `embedded:upload` and the host uploader.

use std::time::Duration;

use convex::base_client::FunctionResult;
use storage::{IdMappingContent, PendingUpload, UploadLeaseWrite, WIRE_ENDPOINT_UPLOAD};

use super::{session::function_result_error, RemoteDriver, UPLOAD_DRAIN_LIMIT};
use crate::codec;
use crate::{
    protocol,
    store::{RemoteClock, RemoteStore},
    transport::RemoteTransport,
    upload,
    upload::{RemoteUploadRequest, RemoteUploader},
    RemoteError, RemoteResult, RemoteTick,
};

/// Pending uploads through `embedded:upload` and the host uploader.
pub(super) struct Uploads<'a, T: RemoteTransport, S, C, U> {
    pub(super) driver: &'a mut RemoteDriver<T, S, C, U>,
}

impl<T, S, C, U> Uploads<'_, T, S, C, U>
where
    T: RemoteTransport,
    S: RemoteStore,
    C: RemoteClock,
    U: RemoteUploader,
{
    pub(super) async fn drain(&mut self) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if !self.driver.store.upload().has_pending()? {
            return Ok(tick);
        }
        let owner = self.upload_owner()?;
        for _ in 0..UPLOAD_DRAIN_LIMIT {
            let now_ms = self.driver.clock.now_ms()?;
            let lease_until_ms = now_ms.saturating_add(duration_millis_i64(
                self.driver.config.timing.operation_timeout,
            ));
            let Some(upload) =
                self.driver
                    .store
                    .upload()
                    .lease()
                    .write(UploadLeaseWrite::Claimed {
                        local_storage_id: None,
                        owner: owner.clone(),
                        now_ms,
                        lease_until: lease_until_ms,
                    })?
            else {
                break;
            };
            if let Some(storage_id) = self.mapped_storage_id(&upload.local_storage_id)? {
                let completed = self.driver.store.upload().complete(
                    &upload.local_storage_id,
                    &owner,
                    &storage_id,
                    self.driver.clock.now_ms()?,
                )?;
                if !completed {
                    return Err(RemoteError::Protocol(format!(
                        "mapped upload {} could not be completed",
                        upload.local_storage_id
                    )));
                }
                continue;
            }
            match self.upload_claimed(&upload).await {
                Ok((storage_id, upload_tick)) => {
                    tick.merge(upload_tick);
                    let completed = self.driver.store.upload().complete(
                        &upload.local_storage_id,
                        &owner,
                        &storage_id,
                        self.driver.clock.now_ms()?,
                    )?;
                    if !completed {
                        return Err(RemoteError::Protocol(format!(
                            "claimed upload {} could not be completed",
                            upload.local_storage_id
                        )));
                    }
                }
                Err(error) => {
                    let pending =
                        self.driver
                            .store
                            .upload()
                            .lease()
                            .write(UploadLeaseWrite::Pending {
                                local_storage_id: upload.local_storage_id.clone(),
                                owner: owner.clone(),
                                now_ms: self.driver.clock.now_ms()?,
                            });
                    if let Err(pending_error) = pending {
                        return Err(RemoteError::Storage(pending_error));
                    }
                    return Err(error);
                }
            }
        }
        Ok(tick)
    }

    fn mapped_storage_id(&self, local_storage_id: &str) -> RemoteResult<Option<String>> {
        let Some(mapping) = self.driver.store.id().read("_storage", local_storage_id)? else {
            return Ok(None);
        };
        Ok(match mapping.mapping {
            IdMappingContent::Mapped { convex_id } => Some(convex_id),
            IdMappingContent::Local | IdMappingContent::Deleted { .. } => None,
        })
    }

    async fn upload_claimed(
        &mut self,
        upload: &PendingUpload,
    ) -> RemoteResult<(String, RemoteTick)> {
        let bytes = self
            .driver
            .store
            .blob()
            .read(&upload.local_storage_id)?
            .ok_or_else(|| {
                RemoteError::Protocol(format!(
                    "pending upload {} is missing local blob bytes",
                    upload.local_storage_id
                ))
            })?;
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
        let sha256 = codec::sha256_hex(&bytes);
        if sha256 != upload.sha256 {
            return Err(RemoteError::Protocol(format!(
                "pending upload {} sha256 mismatch",
                upload.local_storage_id
            )));
        }
        let args = upload::args(upload, &self.driver.config.runtime)?;
        let (result, result_tick) = self
            .driver
            .session()
            .mutation_with_tick(protocol::upload_function()?, args)
            .await?;
        let FunctionResult::Value(value) = result else {
            return Err(function_result_error(WIRE_ENDPOINT_UPLOAD, &result));
        };
        let upload_url = upload::decode_upload_url(value)?;
        let owner = self.upload_owner()?;
        self.upload_lease_write(upload, &owner)?;
        let receipt = self
            .driver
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
        self.upload_lease_write(upload, &owner)?;
        Ok((receipt.storage_id, result_tick))
    }

    fn upload_lease_write(&self, upload: &PendingUpload, owner: &str) -> RemoteResult<()> {
        let now_ms = self.driver.clock.now_ms()?;
        let lease_until_ms = now_ms.saturating_add(duration_millis_i64(
            self.driver.config.timing.operation_timeout,
        ));
        let claimed = self
            .driver
            .store
            .upload()
            .lease()
            .write(UploadLeaseWrite::Claimed {
                local_storage_id: Some(upload.local_storage_id.clone()),
                owner: owner.to_owned(),
                now_ms,
                lease_until: lease_until_ms,
            })?;
        if claimed.is_some() {
            Ok(())
        } else {
            Err(RemoteError::Protocol(format!(
                "claimed upload {} lost its lease",
                upload.local_storage_id
            )))
        }
    }

    fn upload_owner(&self) -> RemoteResult<String> {
        Ok(format!("remote:{}", self.driver.replica()?.as_str()))
    }
}

fn duration_millis_i64(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}
