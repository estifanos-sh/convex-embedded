use super::super::{
    AuthoritativeApplyResult, FxHashMap, FxHashSet, RemoteMember, ResultEntry, StorageError, Txn,
};
use crate::types::{Membership, RemotePrint};

use super::{Located, Membered, ResultDisclosure};

/// docs/spec/sync/pages.yaml, Unchanged
type Moved<'a> = (
    Vec<RemoteMember>,
    Vec<RemoteMember>,
    Vec<(&'a RemotePrint, bool)>,
);

impl Txn<'_> {
    /// docs/spec/storage/layout.md, Memberships, Parts
    pub(in super::super) fn membership_snapshot_write(
        &self,
        subscription: &str,
        members: Option<&Membership>,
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
        if let Some(members) = members {
            let moved;
            (entered, exited, moved) = self.membership_moved(&identity, subscription, members)?;
            for member in &entered {
                self.store().def(&member.table)?;
                self.remote_listed_in(member, located)?;
            }
            self.membership_prints_write(&identity, subscription, &moved)?;
        }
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
                    keys.membership_delete(&identity, page, member)?;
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
            unlisted
                .extend(self.fields_named(std::slice::from_ref(exited), &super::Ids::default())?);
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
    fn membership_moved<'a>(
        &self,
        identity: &str,
        subscription: &str,
        members: &'a Membership,
    ) -> Result<Moved<'a>, StorageError> {
        let member = |print: &RemotePrint| RemoteMember {
            table: print.table.to_string(),
            server_document_id: print.id.to_string(),
        };
        let members = match members {
            Membership::Changed {
                entered,
                moved,
                exited,
                ..
            } => {
                return Ok((
                    entered.iter().map(member).collect(),
                    exited.iter().map(member).collect(),
                    entered
                        .iter()
                        .map(|print| (print, true))
                        .chain(moved.iter().map(|print| (print, false)))
                        .collect(),
                ));
            }
            Membership::Whole(members) => members,
        };
        let over = self
            .driver
            .keys(&mut |keys| keys.held_prints(identity, subscription))?;
        let mut held = over
            .iter()
            .map(|print| ((&*print.table, &*print.id), print))
            .collect::<FxHashMap<_, _>>();
        let (mut entered, mut moved) = (Vec::new(), Vec::new());
        for print in members.iter() {
            match held.remove(&(&*print.table, &*print.id)) {
                Some(before) if before == print => {}
                Some(_) => moved.push((print, false)),
                None => {
                    entered.push(member(print));
                    moved.push((print, true));
                }
            }
        }
        Ok((entered, held.into_values().map(member).collect(), moved))
    }

    /// docs/spec/sync/pages.yaml, Lent
    pub(in super::super) fn membership_lent(
        &self,
        pull: &crate::types::RemotePageWrite,
        lender: Option<&str>,
    ) -> Result<bool, StorageError> {
        let Some(lender) = lender else {
            return Ok(true);
        };
        let staged = pull
            .projections
            .iter()
            .map(|row| (row.table.as_str(), row.server_document_id.as_str()))
            .collect::<FxHashSet<_>>();
        let identity = self.identity_key.read();
        let held = self
            .driver
            .keys(&mut |keys| keys.held_prints(&identity, lender))?;
        let lent = held
            .iter()
            .filter(|print| !print.rewritten)
            .map(|print| ((&*print.table, &*print.id), print.print))
            .collect::<FxHashMap<_, _>>();
        let (listed, moved): (&[RemotePrint], &[RemotePrint]) = match &pull.members {
            Membership::Whole(members) => (members, &[]),
            Membership::Changed { entered, moved, .. } => (entered, moved),
        };
        Ok(listed
            .iter()
            .chain(moved)
            .filter(|member| !staged.contains(&(&*member.table, &*member.id)))
            .all(|member| lent.get(&(&*member.table, &*member.id)) == Some(&member.print)))
    }

    fn membership_prints_write(
        &self,
        identity: &str,
        subscription: &str,
        moved: &[(&RemotePrint, bool)],
    ) -> Result<(), StorageError> {
        if moved.is_empty() {
            return Ok(());
        }
        self.driver.keys(&mut |keys| {
            let page = keys.membership_enter(identity, subscription)?;
            for (print, entered) in moved {
                keys.membership_write(identity, page, print, *entered)?;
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
