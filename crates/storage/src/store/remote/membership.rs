//! Membership snapshots and what they withhold.

use super::super::{
    AuthoritativeApplyResult, FxHashSet, IdMappingContent, RemoteMember, ResultEntry, StorageError,
    Txn,
};
use crate::types::{Membership, PageRow};

use super::{Membered, ResultDisclosure};

impl Txn<'_> {
    /// Writes a subscription's membership as `members`, deleting and writing only the members
    /// that left or entered, against the committed membership the store keeps. A page that keeps
    /// what it holds names none (`None`) and reads none. The page's part keeps the members that
    /// left until its next write, unless it `stands` unchanged. Each row it carries (`PageRow`)
    /// is written with the fields the page discloses of it. Answers the members that entered and
    /// left, and deletes the projections of rows no result keeps.
    pub(in super::super) fn membership_snapshot_write(
        &self,
        subscription: &str,
        members: Option<(&Membership, &[PageRow], &[RemoteMember])>,
        (stands, read_at): (bool, Option<i64>),
        disclosure: &ResultDisclosure<'_>,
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
            Some((Membership::Changed { removed, .. }, carried, withheld)) => {
                held.extend(carried);
                (entered, exited) =
                    self.membership_changed(&identity, subscription, carried, removed, withheld)?;
            }
            Some((Membership::Whole(members), carried, _)) => {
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
                let stored = self
                    .driver
                    .keys(&mut |keys| keys.memberships(&identity, subscription))?;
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
        }
        self.membership_holdings_write(&identity, subscription, &held, &entered)?;
        if let Some((members, carried, withheld)) = members {
            self.membership_withheld_write(&identity, subscription, members, carried, withheld)?;
        }
        if entered.is_empty() && exited.is_empty() && released.is_empty() {
            return Ok(Membered {
                deleted: 0,
                entered,
                exited,
            });
        }

        if !exited.is_empty() {
            self.driver.keys(&mut |keys| {
                let Some(page) = keys.membership_page(&identity, subscription)? else {
                    return Ok(());
                };
                for member in &exited {
                    keys.membership_delete(&identity, page, member)?;
                }
                keys.membership_leave(&identity, subscription, page)
            })?;
        }
        if !exited.is_empty() && !stands {
            self.membership_keep(subscription, &exited, replacing)?;
        }

        let mut projection_deleted = 0;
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
            if self.membership_projection_delete(exited, projection)? {
                projection_deleted += 1;
            }
        }
        Ok(Membered {
            deleted: projection_deleted,
            entered,
            exited,
        })
    }

    /// The rows a `rows` answer carries that `subscription` does not hold yet, and those of
    /// `removed` it does: only what the answer changed is read, and the members it leaves alone
    /// stay.
    pub(super) fn membership_changed(
        &self,
        identity: &str,
        subscription: &str,
        carried: &[PageRow],
        removed: &[RemoteMember],
        withheld: &[RemoteMember],
    ) -> Result<(Vec<RemoteMember>, Vec<RemoteMember>), StorageError> {
        let (mut entered, mut exited) = (Vec::new(), Vec::new());
        self.driver.keys(&mut |keys| {
            let Some(page) = keys.membership_page(identity, subscription)? else {
                entered.extend(carried.iter().map(|holding| holding.member.clone()));
                return Ok(());
            };
            for holding in carried {
                let member = &holding.member;
                if !keys.membership_holds(
                    identity,
                    page,
                    &member.table,
                    &member.server_document_id,
                )? {
                    entered.push(member.clone());
                }
            }
            for member in removed.iter().chain(withheld) {
                if keys.membership_holds(
                    identity,
                    page,
                    &member.table,
                    &member.server_document_id,
                )? {
                    exited.push(member.clone());
                }
            }
            Ok(())
        })?;
        Ok((entered, exited))
    }

    /// docs/spec/sync/pages.yaml, Unreturned
    pub(super) fn membership_withheld_write(
        &self,
        identity: &str,
        subscription: &str,
        members: &Membership,
        carried: &[PageRow],
        withheld: &[RemoteMember],
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            let page = if withheld.is_empty() {
                keys.membership_page(identity, subscription)?
            } else {
                Some(keys.membership_enter(identity, subscription)?)
            };
            let Some(page) = page else {
                return Ok(());
            };
            let mut fresh = withheld.iter().collect::<FxHashSet<_>>();
            match members {
                Membership::Whole(_) => {
                    for member in keys.withheld(identity, page)? {
                        if !fresh.remove(&member) {
                            keys.withheld_delete(identity, page, &member)?;
                        }
                    }
                }
                Membership::Changed { removed, .. } => {
                    let left = carried.iter().map(|holding| &holding.member);
                    for member in removed.iter().chain(left) {
                        if keys.withheld_holds(identity, page, member)? {
                            keys.withheld_delete(identity, page, member)?;
                        }
                    }
                }
            }
            for member in fresh {
                keys.withheld_write(identity, page, member)?;
            }
            keys.membership_leave(identity, subscription, page)
        })
    }

    /// Writes each row a page write carries with the fields the page now discloses of it, whether
    /// or not it was a member, and each other row that `entered` with none: a restarted device
    /// rebuilds what each page discloses from these.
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
                keys.membership_write(identity, page, &holding.member)?;
            }
            let carried = held
                .iter()
                .map(|holding| &holding.member)
                .collect::<FxHashSet<_>>();
            for member in entered {
                if !carried.contains(member) {
                    keys.membership_write(identity, page, member)?;
                }
            }
            Ok(())
        })
    }

    /// Has the part the page under `subscription` holds of its query's result keep `members`,
    /// rows the page lets go of, unless this write replaces the part: a part discloses its page's
    /// members until its next write replaces or drops it.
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
            keys.membership_row_held(&identity, &member.table, &member.server_document_id, None)
        })
    }

    pub(in super::super) fn result_withheld_members(
        &self,
        key: &str,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let mut members = Vec::new();
            for subscription in keys.result_withheld(&identity, key)? {
                if let Some(page) = keys.membership_page(&identity, &subscription)? {
                    members.extend(keys.withheld(&identity, page)?);
                }
            }
            Ok(members)
        })
    }

    pub(in super::super) fn result_withholding(&self, key: &str) -> Result<Vec<u64>, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let mut pages = Vec::new();
            for subscription in keys.result_withheld(&identity, key)? {
                pages.extend(keys.membership_page(&identity, &subscription)?);
            }
            Ok(pages)
        })
    }

    pub(in super::super) fn row_withholding(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Vec<u64>, StorageError> {
        let Some(
            IdMappingContent::Mapped { convex_id: hosted }
            | IdMappingContent::Deleted {
                convex_id: Some(hosted),
            },
        ) = self
            .id_read(table, local_document_id)?
            .map(|held| held.mapping)
        else {
            return Ok(Vec::new());
        };
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.withheld_pages(&identity, table, &hosted))
    }
}
