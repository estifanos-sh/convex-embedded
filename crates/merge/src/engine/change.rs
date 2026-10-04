use crate::hash::{HashMap, HashSet};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use super::{
    ContainerActivity, Engine, MaterializedCellEntry, MaterializedMapEntry,
    MaterializedSequenceEntry, MaterializedTextMark, MaterializedTextScalar, MaterializedTreeEntry,
};
use crate::change::{
    CellChange, CellEntry, CellTag, ChangeActors, ChangeAddress, ChangeItem, ChangeOrigin,
    ContainerChange, ContainerStateTag, ContainerTag, CountChange, CountTag, MapChange, MapEntry,
    MapTag, ResetChange, ResetTag, ScalarRun, SequenceChange, SequenceEntry, SequenceTag,
    SetChange, SetTag, TextChange, TextMarkChange, TextMarkEntry, TextMarkTag, TextRun, TextTag,
    TreeChange, TreeEntry, TreeTag,
};
use crate::protocol::{CanonicalValue, ContainerKind, Group, Operation};

const CHANGE_ITEM_LIMIT: usize = 256;
const CHANGE_BYTE_LIMIT: usize = 262_144;
const OWNER_DEPTH_LIMIT: usize = 64;

/// One container's materialized value, kept from before a delivery.
#[derive(Clone)]
enum KeptValue {
    Cell(Option<MaterializedCellEntry>),
    Count(Option<String>),
    Set(Vec<CanonicalValue>),
    Map(Vec<MaterializedMapEntry>),
    Sequence(Vec<MaterializedSequenceEntry>),
    /// A sequence the delivery only inserts into and retracts from: the change is read off the
    /// delivery, and all the baseline keeps is which of the elements it retracts were rendered —
    /// the whole sequence would cost each delivered group the length of the list.
    SequenceEdits(SequenceKept),
    /// A map the delivery only assigns and retracts keys of: the entries of those keys alone.
    MapKeys(BTreeMap<String, Option<MaterializedMapEntry>>),
    Text(Arc<[MaterializedTextScalar]>),
    /// A text the delivery only inserts into, retracts from, and marks: the change is read off
    /// the delivery, and all the baseline keeps is which of the scalars it retracts were
    /// rendered and the marked spans as they read — the whole text would cost the keystroke the
    /// length of the document.
    TextEdits {
        visible: HashSet<String>,
        marked: Vec<MaterializedTextScalar>,
    },
    Tree(Vec<MaterializedTreeEntry>),
    /// Where the tree's journal stood: a tree change is read off it rather than diffed.
    TreeMark(super::tree::Mark),
}

/// The text inserts and retracts `groups` aim at `container`, when they are all that aims at
/// it: the kind of delivery a keystroke makes, whose change is exactly its operations.
fn text_edits<'a>(groups: &'a [Group], container: &str) -> Option<Vec<&'a Operation>> {
    let mut edits = Vec::new();
    for operation in groups.iter().flat_map(|group| group.operations.iter()) {
        if operation.container_id() != Some(container) {
            continue;
        }
        if !matches!(
            operation,
            Operation::TextInsert { .. }
                | Operation::TextRetract { .. }
                | Operation::TextMarkAssign { .. }
                | Operation::TextMarkRetract { .. }
        ) {
            return None;
        }
        edits.push(operation);
    }
    (!edits.is_empty()).then_some(edits)
}

/// The visible scalars, with their marks, across the span each mark in `edits` names.
fn marked_spans(
    materialized: super::Materialized<'_>,
    container: &str,
    edits: &[&Operation],
) -> Vec<MaterializedTextScalar> {
    edits
        .iter()
        .filter_map(|operation| match operation {
            Operation::TextMarkAssign { scalar_ids, .. }
            | Operation::TextMarkRetract { scalar_ids, .. } => Some(scalar_ids),
            _ => None,
        })
        .flat_map(|scalar_ids| materialized.text_marked_span(container, scalar_ids))
        .collect()
}

/// What a sequence baseline keeps of the elements a delivery retracts or moves: which of them
/// rendered, and where each moved one rendered, as its rendered neighbours.
#[derive(Clone, Default)]
struct SequenceKept {
    visible: HashSet<String>,
    moved: HashMap<String, (Option<String>, Option<String>)>,
}

/// The sequence inserts, moves and retracts `groups` aim at `container`, when they are all that
/// aims at it.
fn sequence_edits<'a>(groups: &'a [Group], container: &str) -> Option<Vec<&'a Operation>> {
    let mut edits = Vec::new();
    for operation in groups.iter().flat_map(|group| group.operations.iter()) {
        if operation.container_id() != Some(container) {
            continue;
        }
        if !matches!(
            operation,
            Operation::SequenceInsert { .. }
                | Operation::SequenceMove { .. }
                | Operation::SequenceRetract { .. }
        ) {
            return None;
        }
        edits.push(operation);
    }
    (!edits.is_empty()).then_some(edits)
}

/// The map keys `groups` assign or retract in `container`, when that is all that aims at it.
fn map_keys(groups: &[Group], container: &str) -> Option<BTreeSet<String>> {
    let mut keys = BTreeSet::new();
    for operation in groups.iter().flat_map(|group| group.operations.iter()) {
        if operation.container_id() != Some(container) {
            continue;
        }
        match operation {
            Operation::MapAssign { key, .. } | Operation::MapRetract { key, .. } => {
                keys.insert(key.clone());
            }
            _ => return None,
        }
    }
    (!keys.is_empty()).then_some(keys)
}

/// What a change derivation reads of the engine as it stood before a delivery, kept instead of
/// the engine itself: the activity and kind of the containers the delivery can change, and the
/// values of the ones it can change the value of. A delivery of text operations alone reaches
/// only the containers it names; anything structural — a create, a retraction, a visibility
/// control — can activate or retire a whole subtree, so it keeps every container's activity and
/// the values under the containers it names. A whole baseline keeps every container, with how
/// it was addressed: a container the delivery retires is still named by what it was.
#[derive(Clone)]
pub struct ChangeBaseline {
    activity: HashMap<String, Option<ContainerActivity>>,
    addresses: HashMap<String, (ChangeAddress, Vec<ChangeAddress>)>,
    values: HashMap<String, KeptValue>,
    whole: bool,
    /// The groups a keyed baseline was taken for: a text they only insert into and retract from
    /// is derived from them rather than compared.
    delivery: Vec<Group>,
}

impl ChangeBaseline {
    /// How many retracted scalars of text `id` the baseline kept as rendered, when it kept only
    /// the text's edits.
    #[cfg(feature = "testkit")]
    #[must_use]
    pub fn visible_edits(&self, id: &str) -> Option<usize> {
        match self.values.get(id)? {
            KeptValue::TextEdits { visible, .. } => Some(visible.len()),
            _ => None,
        }
    }

    fn activity(&self, id: &str, after: Option<ContainerActivity>) -> Option<ContainerActivity> {
        self.activity
            .get(id)
            .copied()
            .unwrap_or(if self.whole { None } else { after })
    }

    fn cell(&self, id: &str) -> Option<&MaterializedCellEntry> {
        match self.values.get(id) {
            Some(KeptValue::Cell(value)) => value.as_ref(),
            _ => None,
        }
    }

    fn count(&self, id: &str) -> Option<&String> {
        match self.values.get(id) {
            Some(KeptValue::Count(value)) => value.as_ref(),
            _ => None,
        }
    }

    fn set(&self, id: &str) -> &[CanonicalValue] {
        match self.values.get(id) {
            Some(KeptValue::Set(value)) => value,
            _ => &[],
        }
    }

    fn map(&self, id: &str) -> &[MaterializedMapEntry] {
        match self.values.get(id) {
            Some(KeptValue::Map(value)) => value,
            _ => &[],
        }
    }

    fn sequence(&self, id: &str) -> &[MaterializedSequenceEntry] {
        match self.values.get(id) {
            Some(KeptValue::Sequence(value)) => value,
            _ => &[],
        }
    }

    fn text(&self, id: &str) -> &[MaterializedTextScalar] {
        match self.values.get(id) {
            Some(KeptValue::Text(value)) => value,
            _ => &[],
        }
    }

    fn tree(&self, id: &str) -> Option<&KeptValue> {
        self.values.get(id)
    }
}

pub(super) struct ChangeCommit<'a> {
    before: &'a ChangeBaseline,
    after: &'a Engine,
    origin: ChangeOrigin,
    version: u64,
    /// The containers whose values may differ, when the caller knows them; every container's
    /// activity is still compared. `None` compares every value.
    touched: Option<&'a BTreeSet<String>>,
    /// Set when a tree's journal no longer reaches its baseline: more changed than one change
    /// version carries, so the change collapses to a reset.
    beyond: std::cell::Cell<bool>,
}

/// Whether delivering `group` can publish or retire a container, which a change derivation can
/// only read off the whole engine. Anything else keeps the containers it touches.
fn structural(engine: &Engine, group: &Group) -> bool {
    let materialized = engine.materialized();
    group.operations.iter().any(|operation| match operation {
        Operation::TextInsert { .. }
        | Operation::TextRetract { .. }
        | Operation::TextMarkAssign { .. }
        | Operation::TextMarkRetract { .. }
        | Operation::SequenceMove { .. } => false,
        Operation::SequenceInsert { value, .. }
        | Operation::MapAssign { value, .. }
        | Operation::TreeInsert { value, .. } => holds_container(value),
        Operation::SequenceRetract {
            container_id,
            element_id,
            ..
        } => materialized
            .sequence_entry(container_id, element_id)
            .flatten()
            .is_some_and(|entry| holds_container(&entry.value)),
        Operation::MapRetract {
            container_id, key, ..
        } => materialized
            .map_entry(container_id, key)
            .flatten()
            .is_some_and(|entry| holds_container(&entry.value)),
        // A tree placement can carry a whole subtree into or out of the live tree, so it is
        // plain only when no node of the tree owns a container.
        Operation::TreeMove { container_id, .. } | Operation::TreeRetract { container_id, .. } => {
            engine.creates.values().any(|record| {
                engine.op_container.get(&record.owner).map(String::as_str)
                    == Some(container_id.as_str())
            })
        }
        _ => true,
    })
}

fn holds_container(value: &CanonicalValue) -> bool {
    match value {
        CanonicalValue::Container { .. } => true,
        CanonicalValue::Array { items } => items.iter().any(holds_container),
        CanonicalValue::Object { entries } => {
            entries.iter().any(|entry| holds_container(&entry.value))
        }
        _ => false,
    }
}

/// `engine.changes().since(before, ...)`: the journal items one engine's state adds to another.
#[derive(Clone, Copy)]
pub struct Changes<'a> {
    pub(super) engine: &'a Engine,
}

impl Changes<'_> {
    /// Keep what deriving the change of delivering `groups` will read of this engine. Taken
    /// before the delivery; [`Self::since`] reads it after.
    pub fn baseline(&self, groups: &[Group]) -> Result<ChangeBaseline, String> {
        let engine = self.engine;
        let whole = groups.iter().any(|group| structural(engine, group));
        let mut touched = BTreeSet::new();
        for group in groups {
            touched.extend(touched_containers(group));
        }
        let mut kept = ChangeBaseline {
            activity: HashMap::default(),
            addresses: HashMap::default(),
            values: HashMap::default(),
            whole,
            delivery: if whole { Vec::new() } else { groups.to_vec() },
        };
        let mut valued: Vec<String> = touched.iter().cloned().collect();
        if whole {
            kept.keep_containers(engine)?;
            let mut owned: HashMap<&str, Vec<&str>> = HashMap::default();
            for (id, record) in &engine.creates {
                if let Some(owner) = engine.op_container.get(&record.owner) {
                    owned.entry(owner).or_default().push(id);
                }
            }
            let mut pending: Vec<&str> = touched.iter().map(String::as_str).collect();
            let mut seen: BTreeSet<&str> = pending.iter().copied().collect();
            while let Some(id) = pending.pop() {
                for child in owned.get(id).into_iter().flatten() {
                    if seen.insert(child) {
                        valued.push((*child).to_owned());
                        pending.push(child);
                    }
                }
            }
        } else {
            for id in touched {
                let activity = engine.container(&id).activity();
                kept.activity.insert(id, activity);
            }
        }
        kept.keep_values(engine, valued);
        Ok(kept)
    }

    /// Keep every container of this engine, for a change whose delivery is not known ahead.
    pub fn whole(&self) -> Result<ChangeBaseline, String> {
        let engine = self.engine;
        let mut kept = ChangeBaseline {
            activity: HashMap::default(),
            addresses: HashMap::default(),
            values: HashMap::default(),
            whole: true,
            delivery: Vec::new(),
        };
        kept.keep_containers(engine)?;
        let ids = kept.activity.keys().cloned().collect::<Vec<_>>();
        kept.keep_values(engine, ids);
        Ok(kept)
    }
}

impl ChangeBaseline {
    fn keep_containers(&mut self, engine: &Engine) -> Result<(), String> {
        for id in engine.root_kinds.keys().chain(engine.creates.keys()) {
            let container = engine.container(id);
            self.activity.insert(id.clone(), container.activity());
            if let Some(kind) = container.kind() {
                self.addresses
                    .insert(id.clone(), (address(engine, id, kind), owners(engine, id)?));
            }
        }
        Ok(())
    }

    /// Keep the values of `ids`; a text the kept delivery only edits keeps only which of the
    /// scalars it retracts render.
    fn keep_values(&mut self, engine: &Engine, ids: Vec<String>) {
        let materialized = engine.materialized();
        for id in ids {
            let Some(kind) = engine.container(&id).kind() else {
                continue;
            };
            let value = match kind {
                ContainerKind::Cell => KeptValue::Cell(materialized.cell(&id).flatten()),
                ContainerKind::Count => KeptValue::Count(materialized.count(&id)),
                ContainerKind::Set => KeptValue::Set(materialized.set(&id).unwrap_or_default()),
                ContainerKind::Map => match map_keys(&self.delivery, &id) {
                    Some(keys) => KeptValue::MapKeys(
                        keys.into_iter()
                            .map(|key| {
                                let entry = materialized.map_entry(&id, &key).flatten();
                                (key, entry)
                            })
                            .collect(),
                    ),
                    None => KeptValue::Map(materialized.map(&id).unwrap_or_default()),
                },
                ContainerKind::Sequence => match sequence_edits(&self.delivery, &id) {
                    Some(edits) => {
                        let mut kept = SequenceKept::default();
                        for operation in edits {
                            match operation {
                                Operation::SequenceRetract { element_id, .. }
                                    if materialized
                                        .sequence_entry(&id, element_id)
                                        .flatten()
                                        .is_some() =>
                                {
                                    kept.visible.insert(element_id.clone());
                                }
                                Operation::SequenceMove { element_id, .. } => {
                                    if let Some(neighbours) =
                                        materialized.sequence_visible_neighbours(&id, element_id)
                                    {
                                        if materialized
                                            .sequence_entry(&id, element_id)
                                            .flatten()
                                            .is_some()
                                        {
                                            kept.moved.insert(element_id.clone(), neighbours);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        KeptValue::SequenceEdits(kept)
                    }
                    None => KeptValue::Sequence(materialized.sequence(&id).unwrap_or_default()),
                },
                ContainerKind::Text => match text_edits(&self.delivery, &id) {
                    Some(edits) => KeptValue::TextEdits {
                        visible: edits
                            .iter()
                            .filter_map(|operation| match operation {
                                Operation::TextRetract { scalar_ids, .. } => Some(scalar_ids),
                                _ => None,
                            })
                            .flatten()
                            .filter(|scalar| materialized.text_scalar_visible(&id, scalar))
                            .cloned()
                            .collect(),
                        marked: marked_spans(materialized, &id, &edits),
                    },
                    None => KeptValue::Text(materialized.text(&id).unwrap_or_default()),
                },
                ContainerKind::Tree => match materialized.tree_mark(&id) {
                    Some(mark) => KeptValue::TreeMark(mark),
                    None => KeptValue::Tree(materialized.tree(&id).unwrap_or_default()),
                },
            };
            self.values.insert(id, value);
        }
    }
}

impl Changes<'_> {
    /// Derive the change the deliveries since `before` made to this engine. Against a kept
    /// baseline, values are compared only in the containers `touched` names: a group names the
    /// containers its operations write and the ones its values publish, and a container it
    /// never mentions reads the same before and after. Against an earlier engine, every value
    /// is compared.
    pub fn since(
        &self,
        before: &ChangeBaseline,
        origin: ChangeOrigin,
        version: u64,
        touched: Option<&BTreeSet<String>>,
    ) -> Result<Vec<ChangeItem>, String> {
        ChangeCommit {
            before,
            after: self.engine,
            origin,
            version,
            touched,
            beyond: std::cell::Cell::new(false),
        }
        .derive()
    }
}

/// The containers a group's operations write, and the ones its values name.
#[must_use]
pub fn touched_containers(group: &crate::protocol::Group) -> BTreeSet<String> {
    fn collect(value: &CanonicalValue, into: &mut BTreeSet<String>) {
        match value {
            CanonicalValue::Container { container_id, .. } => {
                into.insert(container_id.clone());
            }
            CanonicalValue::Array { items } => {
                for item in items {
                    collect(item, into);
                }
            }
            CanonicalValue::Object { entries } => {
                for entry in entries {
                    collect(&entry.value, into);
                }
            }
            _ => {}
        }
    }
    let mut touched = BTreeSet::new();
    for operation in &group.operations {
        if let Some(container) = operation.container_id() {
            touched.insert(container.to_owned());
        }
        match operation {
            crate::protocol::Operation::ContainerCreate { id, .. } => {
                touched.insert(id.clone());
            }
            crate::protocol::Operation::CellAssign { value, .. }
            | crate::protocol::Operation::SetAdd { value, .. }
            | crate::protocol::Operation::SetRetract { value, .. }
            | crate::protocol::Operation::MapAssign { value, .. }
            | crate::protocol::Operation::SequenceInsert { value, .. }
            | crate::protocol::Operation::TextMarkAssign { value, .. }
            | crate::protocol::Operation::TreeInsert { value, .. } => collect(value, &mut touched),
            _ => {}
        }
    }
    touched
}

impl ChangeCommit<'_> {
    pub(super) fn derive(self) -> Result<Vec<ChangeItem>, String> {
        if matches!(self.origin, ChangeOrigin::Restore(_)) {
            return Ok(vec![self.reset()?]);
        }
        let mut items = Vec::new();
        let mut container_ids: BTreeSet<String> = self.before.activity.keys().cloned().collect();
        if self.before.whole {
            container_ids.extend(
                self.after
                    .root_kinds
                    .keys()
                    .chain(self.after.creates.keys())
                    .cloned(),
            );
        }
        let mut container_ids = container_ids.into_iter().collect::<Vec<_>>();
        container_ids.sort_by_key(|id| self.container_order(id));
        for container_id in container_ids {
            self.derive_container(&container_id, &mut items)?;
        }
        set_last(&mut items);
        if self.beyond.get() || items.len() > CHANGE_ITEM_LIMIT {
            return Ok(vec![self.reset()?]);
        }
        if crate::change::measure_change_version(&items, &production_actors(self.after))?
            > CHANGE_BYTE_LIMIT
        {
            return Ok(vec![self.reset()?]);
        }
        Ok(items)
    }

    /// How `id` is addressed: by the engine after, or by what a whole baseline kept of a
    /// container that is gone.
    fn addressing(&self, id: &str) -> Result<Option<(ChangeAddress, Vec<ChangeAddress>)>, String> {
        if let Some(kind) = self.after.container(id).kind() {
            return Ok(Some((
                address(self.after, id, kind),
                owners(self.after, id)?,
            )));
        }
        Ok(self.before.addresses.get(id).cloned())
    }

    fn container_order(&self, id: &str) -> (usize, String) {
        (
            self.addressing(id)
                .ok()
                .flatten()
                .map_or(usize::MAX, |(_, path)| path.len()),
            id.to_owned(),
        )
    }

    fn reset(&self) -> Result<ChangeItem, String> {
        let container = self
            .after
            .roots
            .first()
            .ok_or_else(|| "a change reset requires a root container".to_owned())?;
        Ok(ChangeItem::Reset(ResetChange {
            tag: ResetTag::Reset,
            version: self.version.to_string(),
            is_last: true,
            origin: self.origin.clone(),
            container: ChangeAddress {
                kind: container.kind,
                reference: None,
            },
            owners: Vec::new(),
        }))
    }

    fn derive_container(&self, id: &str, items: &mut Vec<ChangeItem>) -> Result<(), String> {
        let after_activity = self.after.container(id).activity();
        let before_activity = self.before.activity(id, after_activity);
        let Some((container, owners)) = self.addressing(id)? else {
            return Ok(());
        };
        let kind = container.kind;
        let compared = self
            .touched
            .is_none_or(|touched| touched.contains(id) || before_activity != after_activity);
        if after_activity == Some(ContainerActivity::Active) && compared {
            self.derive_value(id, kind, &container, &owners, items)?;
        }
        if before_activity != after_activity
            && (after_activity.is_some() || before_activity.is_some())
        {
            let activity = after_activity.unwrap_or(ContainerActivity::Dormant);
            items.push(ChangeItem::Container(ContainerChange {
                tag: ContainerTag::Container,
                version: self.version.to_string(),
                is_last: false,
                origin: self.origin.clone(),
                container,
                owners,
                state: match activity {
                    ContainerActivity::Active => ContainerStateTag::Active,
                    ContainerActivity::Dormant => ContainerStateTag::Dormant,
                },
            }));
        }
        Ok(())
    }

    fn derive_value(
        &self,
        id: &str,
        kind: ContainerKind,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) -> Result<(), String> {
        match kind {
            ContainerKind::Cell => self.derive_cell(id, container, owners, items),
            ContainerKind::Count => self.derive_count(id, container, owners, items),
            ContainerKind::Set => self.derive_set(id, container, owners, items),
            ContainerKind::Map => self.derive_map(id, container, owners, items),
            ContainerKind::Sequence => self.derive_sequence(id, container, owners, items),
            ContainerKind::Text => return self.derive_text(id, container, owners, items),
            ContainerKind::Tree => self.derive_tree(id, container, owners, items),
        }
        Ok(())
    }

    fn derive_cell(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) {
        let before = self.before.cell(id);
        let after = self.after.materialized().cell(id).flatten();
        if before != after.as_ref() {
            items.push(ChangeItem::Cell(CellChange {
                tag: CellTag::Cell,
                version: self.version.to_string(),
                is_last: false,
                origin: self.origin.clone(),
                container: container.clone(),
                owners: owners.to_vec(),
                value: after.map(cell_entry),
            }));
        }
    }

    fn derive_count(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) {
        let before = self.before.count(id);
        let after = self.after.materialized().count(id);
        if before != after.as_ref() {
            if let Some(value) = after {
                items.push(ChangeItem::Count(CountChange {
                    tag: CountTag::Count,
                    version: self.version.to_string(),
                    is_last: false,
                    origin: self.origin.clone(),
                    container: container.clone(),
                    owners: owners.to_vec(),
                    value,
                }));
            }
        }
    }

    #[expect(
        clippy::needless_collect,
        reason = "the set dedups and orders the union of both key sets, as the emitted change order requires"
    )]
    fn derive_set(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) {
        let before = keyed_values(self.before.set(id));
        let after = self.after.materialized().set(id).unwrap_or_default();
        let after = keyed_values(&after);
        for key in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
            if before.get(key) == after.get(key) {
                continue;
            }
            let (value, present) = after.get(key).map_or_else(
                || ((*before[key]).clone(), false),
                |value| ((**value).clone(), true),
            );
            items.push(ChangeItem::Set(SetChange {
                tag: SetTag::Set,
                version: self.version.to_string(),
                is_last: false,
                origin: self.origin.clone(),
                container: container.clone(),
                owners: owners.to_vec(),
                value,
                present,
            }));
        }
    }

    #[expect(
        clippy::needless_collect,
        reason = "the set dedups and orders the union of both key sets, as the emitted change order requires"
    )]
    fn derive_map(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) {
        if let Some(KeptValue::MapKeys(kept)) = self.before.values.get(id) {
            let materialized = self.after.materialized();
            for (key, before) in kept {
                let after = materialized.map_entry(id, key).flatten();
                if before == &after {
                    continue;
                }
                items.push(ChangeItem::Map(MapChange {
                    tag: MapTag::Map,
                    version: self.version.to_string(),
                    is_last: false,
                    origin: self.origin.clone(),
                    container: container.clone(),
                    owners: owners.to_vec(),
                    key: key.clone(),
                    value: after.map(map_entry),
                }));
            }
            return;
        }
        let before = keyed_map(self.before.map(id));
        let after = self.after.materialized().map(id).unwrap_or_default();
        let after = keyed_map(&after);
        for key in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
            if before.get(key) == after.get(key) {
                continue;
            }
            items.push(ChangeItem::Map(MapChange {
                tag: MapTag::Map,
                version: self.version.to_string(),
                is_last: false,
                origin: self.origin.clone(),
                container: container.clone(),
                owners: owners.to_vec(),
                key: (*key).to_owned(),
                value: after.get(key).map(|entry| map_entry((*entry).clone())),
            }));
        }
    }

    fn derive_sequence(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) {
        if let Some(KeptValue::SequenceEdits(kept)) = self.before.values.get(id) {
            self.derive_sequence_edits(id, kept, container, owners, items);
            return;
        }
        let before = self.before.sequence(id);
        let after = self.after.materialized().sequence(id).unwrap_or_default();
        if before == after {
            return;
        }
        let (prefix, suffix) = shared_edges(before, &after);
        items.push(ChangeItem::Sequence(SequenceChange {
            tag: SequenceTag::Sequence,
            version: self.version.to_string(),
            is_last: false,
            origin: self.origin.clone(),
            container: container.clone(),
            owners: owners.to_vec(),
            left: prefix
                .checked_sub(1)
                .map(|index| after[index].element_id.clone()),
            right: (suffix > 0).then(|| after[after.len() - suffix].element_id.clone()),
            removed: before[prefix..before.len() - suffix]
                .iter()
                .map(|entry| entry.element_id.clone())
                .collect(),
            values: after[prefix..after.len() - suffix]
                .iter()
                .cloned()
                .map(sequence_entry)
                .collect(),
        }));
    }

    /// The change a delivery of sequence inserts and retracts made, read off the operations: each
    /// insert that renders is one element between its rendered neighbours, and each retract
    /// removes the element it names when that was rendered before and is not now.
    fn derive_sequence_edits(
        &self,
        id: &str,
        kept: &SequenceKept,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) {
        let visible_before = &kept.visible;
        let after = self.after.materialized();
        let item = |left, right, removed, values| {
            ChangeItem::Sequence(SequenceChange {
                tag: SequenceTag::Sequence,
                version: self.version.to_string(),
                is_last: false,
                origin: self.origin.clone(),
                container: container.clone(),
                owners: owners.to_vec(),
                left,
                right,
                removed,
                values,
            })
        };
        for operation in sequence_edits(&self.before.delivery, id).unwrap_or_default() {
            match operation {
                Operation::SequenceInsert { element_id, .. } => {
                    let Some(entry) = after.sequence_entry(id, element_id).flatten() else {
                        continue;
                    };
                    let Some((left, right)) = after.sequence_visible_neighbours(id, element_id)
                    else {
                        continue;
                    };
                    items.push(item(left, right, Vec::new(), vec![sequence_entry(entry)]));
                }
                Operation::SequenceMove { element_id, .. } => {
                    let Some((left, right)) = kept.moved.get(element_id) else {
                        continue;
                    };
                    items.push(item(
                        left.clone(),
                        right.clone(),
                        vec![element_id.clone()],
                        Vec::new(),
                    ));
                    let Some(entry) = after.sequence_entry(id, element_id).flatten() else {
                        continue;
                    };
                    let Some((left, right)) = after.sequence_visible_neighbours(id, element_id)
                    else {
                        continue;
                    };
                    items.push(item(left, right, Vec::new(), vec![sequence_entry(entry)]));
                }
                Operation::SequenceRetract { element_id, .. } => {
                    if !visible_before.contains(element_id)
                        || after.sequence_entry(id, element_id).flatten().is_some()
                    {
                        continue;
                    }
                    let Some((left, right)) = after.sequence_visible_neighbours(id, element_id)
                    else {
                        continue;
                    };
                    items.push(item(left, right, vec![element_id.clone()], Vec::new()));
                }
                _ => {}
            }
        }
    }

    fn derive_text(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) -> Result<(), String> {
        if let Some(KeptValue::TextEdits { visible, marked }) = self.before.values.get(id) {
            self.derive_text_edits(id, visible, container, owners, items)?;
            let edits = text_edits(&self.before.delivery, id).unwrap_or_default();
            let after = marked_spans(self.after.materialized(), id, &edits);
            return derive_marks(self, container, owners, marked, &after, items);
        }
        let before = self.before.text(id);
        let after = self.after.materialized().text(id).unwrap_or_default();
        let before_plain = plain_scalars(before);
        let after_plain = plain_scalars(&after);
        if before_plain != after_plain {
            let (prefix, suffix) = shared_edges(&before_plain, &after_plain);
            let inserted = &after[prefix..after.len() - suffix];
            let mut values = Vec::new();
            if !inserted.is_empty() {
                values.push(TextRun {
                    text: inserted.iter().map(|scalar| scalar.value).collect(),
                    scalars: ScalarRun::coalesce(
                        inserted.iter().map(|scalar| scalar.scalar_id.as_str()),
                    )?,
                });
            }
            items.push(ChangeItem::Text(TextChange {
                tag: TextTag::Text,
                version: self.version.to_string(),
                is_last: false,
                origin: self.origin.clone(),
                container: container.clone(),
                owners: owners.to_vec(),
                left: prefix
                    .checked_sub(1)
                    .map(|index| after[index].scalar_id.clone()),
                right: (suffix > 0).then(|| after[after.len() - suffix].scalar_id.clone()),
                removed: ScalarRun::coalesce(
                    before[prefix..before.len() - suffix]
                        .iter()
                        .map(|scalar| scalar.scalar_id.as_str()),
                )?,
                values,
            }));
        }
        derive_marks(self, container, owners, before, &after, items)
    }

    /// The change a delivery of text inserts and retracts made, read off the operations: each
    /// insert that renders is a run between its rendered neighbours, and each retract removes
    /// the scalars it names that were rendered before and are not now. Marks that expanded over
    /// an inserted run are not reported; a reader that wants them reads the text.
    fn derive_text_edits(
        &self,
        id: &str,
        visible_before: &HashSet<String>,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) -> Result<(), String> {
        let after = self.after.materialized();
        let edits = text_edits(&self.before.delivery, id).unwrap_or_default();
        let item = |left, right, removed, values| {
            ChangeItem::Text(TextChange {
                tag: TextTag::Text,
                version: self.version.to_string(),
                is_last: false,
                origin: self.origin.clone(),
                container: container.clone(),
                owners: owners.to_vec(),
                left,
                right,
                removed,
                values,
            })
        };
        // Each item's neighbours are read off the text after the whole delivery, so inserts are
        // listed in the order they render and retracts after them: every left neighbour an item
        // names is then already placed by the time a reader applies it.
        let mut inserts = Vec::new();
        let mut retracts = Vec::new();
        for operation in edits {
            match operation {
                Operation::TextInsert {
                    id: operation_id,
                    text,
                    ..
                } => {
                    let Ok(count) = u32::try_from(text.chars().count()) else {
                        continue;
                    };
                    if count == 0 {
                        continue;
                    }
                    let first = format!("{operation_id}/0");
                    let last = format!("{operation_id}/{}", count - 1);
                    if !after.text_scalar_visible(id, &first) {
                        continue;
                    }
                    let Some((left, right)) = after.text_visible_neighbours(id, &first, &last)
                    else {
                        continue;
                    };
                    inserts.push((
                        after.text_visible_rank(id, &first),
                        item(
                            left,
                            right,
                            Vec::new(),
                            vec![TextRun {
                                text: text.clone(),
                                scalars: vec![ScalarRun {
                                    operation_id: operation_id.clone(),
                                    scalar_offset: 0,
                                    count,
                                }],
                            }],
                        ),
                    ));
                }
                Operation::TextRetract { scalar_ids, .. } => {
                    let removed: Vec<String> = scalar_ids
                        .iter()
                        .filter(|scalar| {
                            visible_before.contains(*scalar)
                                && !after.text_scalar_visible(id, scalar)
                        })
                        .cloned()
                        .collect();
                    let (Some(first), Some(last)) = (removed.first(), removed.last()) else {
                        continue;
                    };
                    let Some((left, right)) = after.text_visible_neighbours(id, first, last) else {
                        continue;
                    };
                    retracts.push(item(
                        left,
                        right,
                        ScalarRun::coalesce(removed.iter().map(String::as_str))?,
                        Vec::new(),
                    ));
                }
                _ => {}
            }
        }
        inserts.sort_by_key(|(rank, _)| *rank);
        items.extend(inserts.into_iter().map(|(_, item)| item));
        items.extend(retracts);
        Ok(())
    }

    fn derive_tree(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) {
        let changes = match self.before.tree(id) {
            Some(KeptValue::TreeMark(mark)) => {
                let Some(changes) = self.after.materialized().tree_changes(id, mark) else {
                    self.beyond.set(true);
                    return;
                };
                changes
            }
            kept => {
                let before = match kept {
                    Some(KeptValue::Tree(value)) => keyed_tree(value),
                    _ => BTreeMap::new(),
                };
                let after = self.after.materialized().tree(id).unwrap_or_default();
                let after = keyed_tree(&after);
                before
                    .keys()
                    .chain(after.keys())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .filter(|node_id| before.get(*node_id) != after.get(*node_id))
                    .map(|node_id| {
                        (
                            (*node_id).to_owned(),
                            before.get(node_id).map(|entry| (*entry).clone()),
                            after.get(node_id).map(|entry| (*entry).clone()),
                        )
                    })
                    .collect()
            }
        };
        for (node_id, previous, value) in changes {
            items.push(ChangeItem::Tree(TreeChange {
                tag: TreeTag::Tree,
                version: self.version.to_string(),
                is_last: false,
                origin: self.origin.clone(),
                container: container.clone(),
                owners: owners.to_vec(),
                node_id,
                previous: previous.map(tree_entry),
                value: value.map(tree_entry),
            }));
        }
    }
}

fn address(engine: &Engine, id: &str, kind: ContainerKind) -> ChangeAddress {
    ChangeAddress {
        kind,
        reference: (!engine.root_kinds.contains_key(id)).then(|| id.to_owned()),
    }
}

fn owners(engine: &Engine, id: &str) -> Result<Vec<ChangeAddress>, String> {
    let mut current = id;
    let mut result = Vec::new();
    while let Some(create) = engine.creates.get(current) {
        let Some(parent) = engine.op_container.get(&create.owner) else {
            // An image keeps a container's create but elides the operation that published it once
            // the slot no longer holds it: the container is dormant, and its path ends here.
            if engine.installed_below(&create.owner) {
                break;
            }
            return Err("container owner operation has no container".to_owned());
        };
        let kind = engine
            .container(parent)
            .kind()
            .ok_or_else(|| "container owner has unknown kind".to_owned())?;
        result.push(address(engine, parent, kind));
        if result
            .iter()
            .filter(|address| address.reference.is_some())
            .count()
            > OWNER_DEPTH_LIMIT
        {
            return Err("container owner path exceeds 64".to_owned());
        }
        current = parent;
    }
    result.reverse();
    Ok(result)
}

fn cell_entry(entry: MaterializedCellEntry) -> CellEntry {
    CellEntry {
        operation_id: entry.operation_id,
        value: entry.value,
    }
}

fn map_entry(entry: MaterializedMapEntry) -> MapEntry {
    MapEntry {
        key: entry.key,
        operation_id: entry.operation_id,
        value: entry.value,
    }
}

fn sequence_entry(entry: MaterializedSequenceEntry) -> SequenceEntry {
    SequenceEntry {
        id: entry.element_id,
        position_id: entry.position_id,
        value: entry.value,
    }
}

fn tree_entry(entry: MaterializedTreeEntry) -> TreeEntry {
    TreeEntry {
        id: entry.node_id,
        parent_node_id: entry.parent_node_id,
        position_id: entry.position_id,
        value: entry.value,
    }
}

fn keyed_values(values: &[CanonicalValue]) -> BTreeMap<String, &CanonicalValue> {
    values
        .iter()
        .map(|value| {
            (
                serde_json::to_string(value).expect("canonical value"),
                value,
            )
        })
        .collect()
}

fn keyed_map(values: &[MaterializedMapEntry]) -> BTreeMap<&str, &MaterializedMapEntry> {
    values
        .iter()
        .map(|entry| (entry.key.as_str(), entry))
        .collect()
}

fn keyed_tree(values: &[MaterializedTreeEntry]) -> BTreeMap<&str, &MaterializedTreeEntry> {
    values
        .iter()
        .map(|entry| (entry.node_id.as_str(), entry))
        .collect()
}

fn shared_edges<T: PartialEq>(before: &[T], after: &[T]) -> (usize, usize) {
    let prefix = before
        .iter()
        .zip(after)
        .take_while(|(left, right)| left == right)
        .count();
    let suffix = before[prefix..]
        .iter()
        .rev()
        .zip(after[prefix..].iter().rev())
        .take_while(|(left, right)| left == right)
        .count();
    (prefix, suffix)
}

fn plain_scalars(values: &[MaterializedTextScalar]) -> Vec<(&str, char)> {
    values
        .iter()
        .map(|scalar| (scalar.scalar_id.as_str(), scalar.value))
        .collect()
}

fn keyed_marks(values: &[MaterializedTextScalar]) -> BTreeMap<(&str, &str), &MaterializedTextMark> {
    values
        .iter()
        .flat_map(|scalar| {
            scalar
                .marks
                .iter()
                .map(|mark| ((scalar.scalar_id.as_str(), mark.key.as_str()), mark))
        })
        .collect()
}

#[expect(
    clippy::needless_collect,
    reason = "the set dedups and orders the union of both key sets, as the emitted change order requires"
)]
fn derive_marks(
    commit: &ChangeCommit<'_>,
    container: &ChangeAddress,
    owners: &[ChangeAddress],
    before: &[MaterializedTextScalar],
    after: &[MaterializedTextScalar],
    items: &mut Vec<ChangeItem>,
) -> Result<(), String> {
    let visible_after = after
        .iter()
        .map(|scalar| scalar.scalar_id.as_str())
        .collect::<BTreeSet<_>>();
    let before = keyed_marks(before);
    let after = keyed_marks(after);
    for selector in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
        if !visible_after.contains(selector.0) {
            continue;
        }
        if before.get(selector) == after.get(selector) {
            continue;
        }
        let (scalar_id, key) = *selector;
        items.push(ChangeItem::TextMark(TextMarkChange {
            tag: TextMarkTag::TextMark,
            version: commit.version.to_string(),
            is_last: false,
            origin: commit.origin.clone(),
            container: container.clone(),
            owners: owners.to_vec(),
            key: key.to_owned(),
            scalars: ScalarRun::coalesce([scalar_id])?,
            value: after.get(selector).map(|mark| TextMarkEntry {
                key: mark.key.clone(),
                operation_id: mark.operation_id.clone(),
                value: mark.value.clone(),
            }),
        }));
    }
    Ok(())
}

fn set_last(items: &mut [ChangeItem]) {
    let last = items.len().checked_sub(1);
    for (index, item) in items.iter_mut().enumerate() {
        let is_last = Some(index) == last;
        match item {
            ChangeItem::Reset(change) => change.is_last = is_last,
            ChangeItem::Cell(change) => change.is_last = is_last,
            ChangeItem::Count(change) => change.is_last = is_last,
            ChangeItem::Set(change) => change.is_last = is_last,
            ChangeItem::Map(change) => change.is_last = is_last,
            ChangeItem::Sequence(change) => change.is_last = is_last,
            ChangeItem::Text(change) => change.is_last = is_last,
            ChangeItem::TextMark(change) => change.is_last = is_last,
            ChangeItem::Tree(change) => change.is_last = is_last,
            ChangeItem::Container(change) => change.is_last = is_last,
        }
    }
}

fn production_actors(engine: &Engine) -> ChangeActors {
    engine
        .actors
        .iter()
        .map(|actor| (actor.to_string(), actor.to_string()))
        .collect()
}
