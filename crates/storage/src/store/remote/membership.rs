use super::super::{
    AuthoritativeApplyResult, FxHashSet, RemoteMember, ResultEntry, StorageError, Txn,
};
use crate::types::{Membership, PageRow};

use super::{Located, Membered, ResultDisclosure};

impl Txn<'_> {
    /// docs/spec/storage/layout.md, Memberships, Parts
    pub(in super::super) fn membership_snapshot_write(
        &self,
        subscription: &str,
        members: Option<(&Membership, &[PageRow])>,
        (stands, read_at): (bool, Option<i64>),
        (disclosure, located): (&ResultDisclosure<'_>, &Located),
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<Membered, StorageError> {
        let ResultDisclosure {
            retained,
            released,
            replacing,
        } = disclosure;
        let identity = self.identity_key.read();
        let (mut entered, mut exited) = (Vec::new(), Vec::new());
        let mut held = Vec::new();
        match members {
            None => {}
            Some((Membership::Changed { over, members }, carried)) => {
                held.extend(carried);
                (entered, exited) =
                    self.membership_changed(&identity, subscription, carried, (over, members))?;
            }
            Some((Membership::Whole(members), carried)) => {
                let incoming = members.iter().collect::<FxHashSet<_>>();
                if incoming.len() != members.len() {
                    return Err(StorageError::Unsatisfiable(
                        "remote pull membership contains a duplicate row".to_owned(),
                    ));
                }
                held.extend(
                    carried
                        .iter()
                        .filter(|holding| incoming.contains(&holding.member)),
                );
                let stored = self.driver.keys(&mut |keys| {
                    keys.held_unprinted_drop(&identity, subscription)?;
                    keys.memberships(&identity, subscription)
                })?;
                {
                    let held = stored.iter().collect::<FxHashSet<_>>();
                    entered.extend(
                        members
                            .iter()
                            .filter(|member| !held.contains(member))
                            .cloned(),
                    );
                }
                exited.extend(
                    stored
                        .into_iter()
                        .filter(|member| !incoming.contains(member)),
                );
            }
        }
        for member in &entered {
            self.store().def(&member.table)?;
            self.remote_listed_in(member, located)?;
        }
        self.membership_holdings_write(&identity, subscription, &held, &entered)?;
        if entered.is_empty() && exited.is_empty() && released.is_empty() {
            return Ok(Membered {
                deleted: 0,
                entered,
                exited,
                unlisted: Vec::new(),
            });
        }

        if !exited.is_empty() {
            self.driver.keys(&mut |keys| {
                let Some(page) = keys.membership_page(&identity, subscription)? else {
                    return Ok(());
                };
                for member in &exited {
                    keys.membership_write(&identity, page, member, false)?;
                }
                keys.membership_leave(&identity, subscription, page)
            })?;
        }
        if !exited.is_empty() && !stands {
            self.membership_keep(subscription, &exited, replacing)?;
        }

        let mut projection_deleted = 0;
        let mut unlisted = Vec::new();
        let mut leaving = exited.iter().cloned().collect::<FxHashSet<_>>();
        leaving.extend(released.iter().cloned());
        for exited in &leaving {
            if retained.contains(exited)
                || self.membership_row_has_edge(exited)?
                || self.result_member_disclosed(exited, replacing)?
            {
                continue;
            }
            self.fields_unlisting(exited.clone(), read_at)?;
            unlisted.extend(self.fields_named(std::slice::from_ref(exited))?);
            if self.membership_projection_delete(exited, projection)? {
                projection_deleted += 1;
            }
        }
        Ok(Membered {
            deleted: projection_deleted,
            entered,
            exited,
            unlisted,
        })
    }

    /// docs/spec/sync/pages.yaml, Unchanged, Rewritten
    pub(super) fn membership_changed(
        &self,
        identity: &str,
        subscription: &str,
        carried: &[PageRow],
        (over, members): (&[crate::types::RemotePrint], &[crate::types::RemotePrint]),
    ) -> Result<(Vec<RemoteMember>, Vec<RemoteMember>), StorageError> {
        let (mut entered, mut exited) = (Vec::new(), Vec::new());
        self.driver.keys(&mut |keys| {
            if keys.membership_page(identity, subscription)?.is_none() {
                entered.extend(carried.iter().map(|holding| holding.member.clone()));
                return Ok(());
            }
            let unprinted = keys.held_unprinted(identity, subscription)?;
            keys.held_unprinted_settle(identity, subscription, &unprinted, (over, members))?;
            let mut held = over
                .iter()
                .map(|print| (&*print.table, &*print.id))
                .collect::<FxHashSet<_>>();
            held.extend(
                unprinted
                    .iter()
                    .map(|row| (row.table.as_str(), row.server_document_id.as_str())),
            );
            entered.extend(
                carried
                    .iter()
                    .map(|holding| &holding.member)
                    .filter(|member| {
                        !held.contains(&(member.table.as_str(), member.server_document_id.as_str()))
                    })
                    .cloned(),
            );
            for print in members {
                held.remove(&(&*print.table, &*print.id));
            }
            exited.extend(held.into_iter().map(|(table, id)| RemoteMember {
                table: table.to_owned(),
                server_document_id: id.to_owned(),
            }));
            Ok(())
        })?;
        Ok((entered, exited))
    }

    pub(super) fn membership_holdings_write(
        &self,
        identity: &str,
        subscription: &str,
        held: &[&PageRow],
        entered: &[RemoteMember],
    ) -> Result<(), StorageError> {
        if held.is_empty() && entered.is_empty() {
            return Ok(());
        }
        self.driver.keys(&mut |keys| {
            let page = keys.membership_enter(identity, subscription)?;
            for holding in held {
                keys.membership_write(identity, page, &holding.member, true)?;
            }
            let carried = held
                .iter()
                .map(|holding| &holding.member)
                .collect::<FxHashSet<_>>();
            for member in entered {
                if !carried.contains(member) {
                    keys.membership_write(identity, page, member, true)?;
                }
            }
            Ok(())
        })
    }

    /// docs/spec/storage/layout.md, Parts
    pub(in super::super) fn membership_keep(
        &self,
        subscription: &str,
        members: &[RemoteMember],
        replacing: &[String],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let Some(page) = self
            .driver
            .keys(&mut |keys| keys.held_page_read(&identity, subscription))?
        else {
            return Ok(());
        };
        if page.result_key.is_empty()
            || replacing.contains(&ResultEntry::part_of(&page.result_key, &page.position))
        {
            return Ok(());
        }
        self.result_keep(&page.result_key, &page.position, members)
    }

    pub(in super::super) fn membership_row_has_edge(
        &self,
        member: &RemoteMember,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.membership_row_held(&identity, &member.table, &member.server_document_id)
        })
    }
}
