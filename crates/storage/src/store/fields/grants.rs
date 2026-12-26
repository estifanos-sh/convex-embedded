//! docs/spec/fields/log.yaml

use super::places::at_place;
use crate::error::StorageError;
use crate::fields::{Grant, Kept};
use crate::keyspace::fields::{FieldPlace, Place};
use crate::store::Txn;

impl Txn<'_> {
    /// docs/spec/sync/pages.yaml, Paired
    pub(in crate::store) fn fields_page_grants(
        &self,
        table: &str,
        row: &str,
        caps: &[(String, String, i64)],
    ) -> Result<(), StorageError> {
        if !self.row_has_pending_edit(table, row)? {
            return self.fields_grants(table, row, caps);
        }
        let head = self.remote_doc_read(table, row)?;
        self.fields_kept_grants(
            (table, row),
            head.and_then(|head| head.server_base).as_deref(),
            caps,
        )
    }

    /// docs/spec/sync/pages.yaml, Paired
    pub(in crate::store) fn fields_kept_grants(
        &self,
        (table, row): (&str, &str),
        base: Option<&str>,
        caps: &[(String, String, i64)],
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let mut landed = Vec::with_capacity(caps.len());
        for grant in caps {
            let at = Place {
                identity: &identity,
                table,
                row,
                field: &grant.0,
            };
            let kept = self.driver.keys(&mut |keys| {
                // docs/spec/fields/feeds.yaml, Reasked
                if keys.field_meta_read(at)?.is_some_and(|meta| meta.landed())
                    || keys
                        .field_grant_read(at)?
                        .is_none_or(|held| held.cap.is_empty())
                {
                    keys.field_kept_delete(at)?;
                    return Ok(false);
                }
                if let Some(base) = base {
                    keys.field_kept_write(
                        at,
                        &Kept {
                            base: base.to_owned(),
                            grant: Grant {
                                cap: grant.1.clone(),
                                up_to: grant.2,
                            },
                        },
                    )?;
                }
                Ok(true)
            })?;
            if !kept {
                landed.push(grant.clone());
            }
        }
        self.fields_grants(table, row, &landed)
    }

    /// docs/spec/sync/pages.yaml, Paired
    pub(in crate::store) fn fields_kept_apply(
        &self,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let kept = self.driver.keys(&mut |keys| {
            let kept = keys.field_kept_list(&identity, table, row)?;
            if !kept.is_empty() {
                keys.field_kept_clear(&identity, table, row)?;
            }
            Ok(kept)
        })?;
        if kept.is_empty() {
            return Ok(());
        }
        let Some(base) = self
            .remote_doc_read(table, row)?
            .and_then(|head| head.server_base)
        else {
            return Ok(());
        };
        let held = kept
            .into_iter()
            .filter(|(_, kept)| kept.base == base)
            .map(|(field, kept)| (field, kept.grant.cap, kept.grant.up_to))
            .collect::<Vec<_>>();
        self.fields_grants(table, row, &held)
    }

    /// docs/spec/sync/pages.yaml, Paired
    pub(in crate::store) fn fields_kept_clear(
        &self,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        self.driver
            .keys(&mut |keys| keys.field_kept_clear(&identity, table, row))
    }

    /// docs/spec/fields/feeds.yaml, Birth
    pub(crate) fn fields_births(
        &self,
        table: &str,
        row: &str,
        caps: &[(String, String, i64)],
    ) -> Result<(), StorageError> {
        let mut later = Vec::with_capacity(caps.len());
        for cap in caps {
            let held = self.fields_grant(table, row, &cap.0)?;
            if held.is_none_or(|(_, bound)| bound < cap.2) {
                later.push(cap.clone());
            }
        }
        self.fields_grants(table, row, &later)
    }

    /// docs/spec/fields/log.yaml, Feed
    pub(crate) fn fields_grants(
        &self,
        table: &str,
        row: &str,
        caps: &[(String, String, i64)],
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        for (field, cap, up_to) in caps {
            let at = Place {
                identity: &identity,
                table,
                row,
                field,
            };
            let followed = self.driver.keys(&mut |keys| {
                keys.field_grant_write(
                    at,
                    &Grant {
                        cap: cap.clone(),
                        up_to: *up_to,
                    },
                )?;
                Ok(keys.field_meta_read(at)?.is_some())
            })?;
            if followed {
                self.store().fields.lock().changed.insert((
                    table.to_owned(),
                    row.to_owned(),
                    field.clone(),
                ));
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Seeded
    pub(crate) fn fields_opened(
        &self,
        table: &str,
        row: &str,
        field: &str,
        cap: &str,
        up_to: i64,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = Place {
            identity: &identity,
            table,
            row,
            field,
        };
        self.driver.keys(&mut |keys| {
            if let Some(mut meta) = keys.field_meta_read(at)?
                && let Some(unlanded) = meta.unlanded_mut()
            {
                unlanded.grant = Grant {
                    cap: cap.to_owned(),
                    up_to,
                };
                unlanded.opened = true;
                keys.field_meta_write(at, &meta)?;
            }
            Ok(())
        })?;
        self.fields_grants(table, row, &[(field.to_owned(), cap.to_owned(), up_to)])
    }

    /// docs/spec/fields/feeds.yaml, Unrevoked; docs/spec/sync/pages.yaml, Rewritten
    pub(crate) fn fields_ungrant(
        &self,
        place: &FieldPlace,
        unprinted: &mut Vec<(String, [u8; 8])>,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        self.driver
            .keys(&mut |keys| keys.field_grant_delete(at_place(&identity, place)))?;
        self.remote_row_unprint(&place.0, &place.1, unprinted)?;
        self.fields_released(place)
    }

    /// docs/spec/sync/pages.yaml, Paired; docs/spec/fields/feeds.yaml, Reasked;
    /// docs/spec/fields/log.yaml, Lapsed
    pub(in crate::store) fn fields_read_grant(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<(String, i64)>, StorageError> {
        let identity = self.fields_identity();
        let place = Place {
            identity: &identity,
            table,
            row,
            field,
        };
        let kept = self
            .driver
            .keys(&mut |keys| keys.field_kept_read(place))?
            .map(|kept| kept.grant)
            .filter(|grant| !grant.cap.is_empty());
        match kept {
            Some(grant) => Ok(Some((grant.cap, grant.up_to))),
            None => self.fields_grant(table, row, field),
        }
    }

    pub(in crate::store) fn fields_grant(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<(String, i64)>, StorageError> {
        let identity = self.fields_identity();
        Ok(self
            .driver
            .keys(&mut |keys| {
                keys.field_grant_read(Place {
                    identity: &identity,
                    table,
                    row,
                    field,
                })
            })?
            .filter(|grant| !grant.cap.is_empty())
            .map(|grant| (grant.cap, grant.up_to)))
    }
}
