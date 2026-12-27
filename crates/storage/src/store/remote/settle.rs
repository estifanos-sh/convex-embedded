use super::super::{OriginKind, StorageError, Txn};
use crate::data::put_path;
use crate::keyspace::writes::Copy;
use crate::push::Image;

/// docs/spec/storage/layout.md, `RoomKeys`
fn placed(pushed: &crate::room::Pushed) -> Result<(u64, u32), StorageError> {
    let header = sequence::room::Header::decode(&pushed.header, [0; 32])
        .map_err(|refusal| StorageError::unread("a pushed frame's header", &refusal))?;
    let author = (u64::from(header.author.account) << 32) | u64::from(header.author.device);
    Ok((author, header.turn))
}

impl Txn<'_> {
    /// docs/spec/storage/migration.md, Policy; docs/spec/sync/peers.yaml, Unsigned
    pub(in super::super) fn cut_frames_settle(
        &self,
        op_id: &str,
    ) -> Result<Option<crate::store::outbox::CutFrames>, StorageError> {
        let Some(first) = self.queued_frames(op_id)?.into_iter().next() else {
            return Ok(None);
        };
        Ok(Some(crate::store::outbox::CutFrames {
            mutation_id: op_id.to_owned(),
            room: first.room,
            header: first.header,
            rooms: self.push_frames_settle(op_id, &|_, _| true)?,
        }))
    }

    /// docs/spec/sync/peers.yaml, Own, Unsigned, Unmade
    pub(in crate::store) fn push_frames_settle(
        &self,
        op_id: &str,
        takes: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Vec<(String, Vec<u32>)>, StorageError> {
        let frames = self.queued_frames(op_id)?;
        let mut settled = Vec::with_capacity(frames.len());
        if frames.is_empty() {
            return Ok(settled);
        }
        let identity = self.identity_key.read();
        let mut answered = Vec::with_capacity(frames.len());
        self.driver.keys(&mut |keys| {
            settled.clear();
            answered.clear();
            for pushed in &frames {
                let (author, turn) = placed(pushed)?;
                let (units, record) =
                    keys.room_answered(&identity, &pushed.room, (author, turn), &mut |frame| {
                        crate::room::listed(frame, &pushed.room, takes)
                    })?;
                settled.push((pushed.room.clone(), units));
                if let Some(record) = record {
                    let turn = u64::from(turn);
                    answered.push(((pushed.room.as_str(), author, turn), record));
                }
            }
            Ok(())
        })?;
        // docs/spec/storage/outbox.md, Kept
        let mut items = crate::outbox::ItemRecord::new(&identity);
        for (key, record) in &answered {
            items.framed(*key, record);
        }
        items.unpushed(op_id);
        drop(identity);
        self.driver.outbox_items(items)?;
        let rooms: std::collections::BTreeSet<&str> =
            frames.iter().map(|pushed| pushed.room.as_str()).collect();
        for room in rooms {
            self.origin_delete(
                OriginKind::PushFrames,
                &crate::keyspace::origin::framed_key(room, op_id.as_bytes()),
            )?;
        }
        self.origin_delete(OriginKind::PushRooms, op_id.as_bytes())?;
        Ok(settled)
    }

    /// docs/spec/mutations/revisions.yaml, Archive; docs/spec/sync/pages.yaml, Applied
    pub(in super::super) fn room_archive(
        &self,
        written: &super::super::revision::Written,
        (table, local_id): (&str, &str),
        accepted: Option<&value::Value>,
        (own, left): (Option<&Image>, &super::super::revision::Left),
    ) -> Result<(Image, Option<Vec<String>>), StorageError> {
        let wrote = written.get(table, local_id);
        let deleted = matches!(wrote, Some(super::super::revision::Wrote::Deleted));
        // docs/spec/mutations/revisions.yaml, Archive
        let removed = if accepted.is_some() {
            None
        } else {
            let writes = self.writes();
            match writes.copy(writes.doc(table, local_id)?)? {
                Some(Copy::Gone { last, .. }) => Some(value::Value::Object(last)),
                _ => None,
            }
        };
        let accepted = accepted.or(removed.as_ref());
        let (own, made, named) = match own {
            Some(Image::Value {
                value: value::Value::Object(own),
                creation_time,
                collaborative,
                ..
            }) => (Some(own), *creation_time, collaborative.as_slice()),
            _ => (None, 0.0, Default::default()),
        };
        if deleted || (wrote.is_none() && accepted.is_none() && named.is_empty()) {
            let image = Image::Deleted {
                table: table.to_owned(),
                row_id: local_id.to_owned(),
            };
            return Ok((image, None));
        }
        // docs/spec/mutations/revisions.yaml, Patch
        let clears = match (accepted, wrote) {
            (None, Some(super::super::revision::Wrote::Set { unset, .. })) => Some(unset.clone()),
            (None, None) => Some(Vec::new()),
            _ => None,
        };
        let mut row = match accepted {
            Some(value::Value::Object(row)) => row.clone(),
            _ => value::Object::new(),
        };
        let creation_time = match row.remove("_creationTime") {
            Some(value::Value::Float64(created)) => created,
            _ => made,
        };
        row.remove("_id");
        let (set, unset) = match wrote {
            Some(super::super::revision::Wrote::Set { set, unset }) => (Some(set), &unset[..]),
            Some(super::super::revision::Wrote::Made(set)) => (Some(set), Default::default()),
            Some(super::super::revision::Wrote::Deleted) | None => (None, Default::default()),
        };
        for field in unset {
            row.remove(field);
        }
        let plain = set.into_iter().flat_map(value::Object::iter);
        for (field, value) in plain.filter(|(field, _)| !field.starts_with('_')) {
            row.insert(field, value.clone());
        }
        // docs/spec/mutations/revisions.yaml, Named;
        // docs/spec/mutations/revisions.yaml, Shown
        let merge: Vec<String> = self
            .store()
            .def(table)?
            .merge_fields
            .iter()
            .map(|def| def.field.clone())
            .collect();
        for field in named {
            put_path(&mut row, field, None);
        }
        let left = left.of(table, local_id);
        let collaborative = super::super::revision::archive_collaborative(
            &mut row,
            &merge,
            removed.is_some(),
            own,
            &left,
        );
        let image = Image::Value {
            table: table.to_owned(),
            row_id: local_id.to_owned(),
            value: value::Value::Object(row),
            collaborative,
            creation_time,
        };
        Ok((image, clears))
    }
}
