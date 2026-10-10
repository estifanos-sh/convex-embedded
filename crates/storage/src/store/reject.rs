use merge::witness::{split, Base, Witness};

use super::{FieldAt, FxHashMap, Txn};
use crate::keyspace::merge::Place;
use crate::StorageError;

const GROUP: std::ops::Range<usize> = 4..28;

impl Txn<'_> {
    // A rejected root takes every pending group that causally depends on it out of
    // materialization with it; an accepted descendant of a rejected group cannot exist. No
    // pending context holds a rejected group (its descendants went with it, and nothing authors
    // against one), so a context reaches the root only through the root's actor or a chain of
    // pending bases: the pending witnesses alone decide it, never the field's history.
    pub(super) fn merge_reject_descendants(
        &self,
        at: &FieldAt<'_>,
        root: &[u8],
    ) -> Result<(), StorageError> {
        let root: [u8; 24] = root
            .get(GROUP)
            .and_then(|id| id.try_into().ok())
            .ok_or_else(|| {
                StorageError::Unsatisfiable("rejected merge group is malformed".into())
            })?;
        let (actor, counter) = split(&root);
        let mut pending: FxHashMap<[u8; 24], (crate::types::EffectId, Witness)> =
            FxHashMap::default();
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.effects_pending(Place::new(&identity, at), &mut |effect_id, payload| {
                let group = merge::decode_group(payload)
                    .map_err(|error| StorageError::Inadmissible(error.refusal()))?;
                if let Some(id) = payload.get(GROUP).and_then(|id| id.try_into().ok()) {
                    pending.insert(id, (*effect_id, group.witness));
                }
                Ok(true)
            })
        })?;
        drop(identity);
        let mut knows: FxHashMap<[u8; 24], bool> = FxHashMap::default();
        let mut rejected = Vec::new();
        for (id, (effect_id, _)) in &pending {
            let mut path = Vec::new();
            let mut group = *id;
            let verdict = loop {
                if let Some(&verdict) = knows.get(&group) {
                    break verdict;
                }
                let Some((_, witness)) = pending.get(&group) else {
                    break false;
                };
                path.push(group);
                if group == root
                    || witness
                        .changes
                        .binary_search_by(|change| change.actor.cmp(&actor))
                        .is_ok_and(|index| witness.changes[index].counter >= counter)
                {
                    break true;
                }
                let Base::Group(base) = witness.base else {
                    break false;
                };
                let (base_actor, base_counter) = split(&base);
                if base_actor == actor && base_counter >= counter {
                    break true;
                }
                group = base;
            };
            knows.extend(path.into_iter().map(|group| (group, verdict)));
            if verdict {
                rejected.push(effect_id);
            }
        }
        for effect_id in rejected {
            self.merge_effect_status_write(
                at,
                effect_id,
                crate::types::MergeEffectStatus::Rejected,
                None,
            )?;
        }
        Ok(())
    }
}
