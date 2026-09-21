use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap},
};

use super::{
    ContainerActivity, Engine, MaterializedMapEntry, MaterializedRegisterEntry,
    MaterializedSequenceEntry, MaterializedTextMark, MaterializedTextScalar, MaterializedTreeEntry,
};
use crate::change::{
    ChangeActors, ChangeAddress, ChangeItem, ChangeOrigin, ContainerChange, ContainerStateTag,
    ContainerTag, CountChange, CountTag, MapChange, MapEntry, MapTag, RegisterChange,
    RegisterEntry, RegisterTag, ResetChange, ResetTag, SequenceChange, SequenceEntry, SequenceTag,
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
    Register(Option<MaterializedRegisterEntry>),
    Count(Option<String>),
    Set(Vec<CanonicalValue>),
    Map(Vec<MaterializedMapEntry>),
    Sequence(Vec<MaterializedSequenceEntry>),
    Text(Vec<MaterializedTextScalar>),
    Tree(Result<Vec<MaterializedTreeEntry>, String>),
}

/// What a change derivation reads of the engine as it stood before a delivery, kept instead of
/// the engine itself: the activity and kind of the containers the delivery can change, and the
/// values of the ones it can change the value of. A delivery of text operations alone reaches
/// only the containers it names; anything structural — a create, a retraction, a visibility
/// control — can activate or retire a whole subtree, so it keeps every container's activity and
/// the values under the containers it names.
#[derive(Clone)]
pub struct ChangeBaseline {
    activity: HashMap<String, Option<ContainerActivity>>,
    values: HashMap<String, KeptValue>,
    whole: bool,
}

impl ChangeBaseline {
    /// The containers this baseline kept, when it kept them all.
    fn ids(&self) -> impl Iterator<Item = &str> {
        self.activity.keys().map(String::as_str)
    }
}

/// What a change is derived against: the engine as it stood, or what a baseline kept of it.
#[derive(Clone, Copy)]
pub enum ChangeBefore<'a> {
    Engine(&'a Engine),
    Kept(&'a ChangeBaseline),
}

impl ChangeBefore<'_> {
    fn activity(&self, id: &str, after: Option<ContainerActivity>) -> Option<ContainerActivity> {
        match self {
            Self::Engine(engine) => engine.container(id).activity(),
            Self::Kept(kept) => {
                kept.activity
                    .get(id)
                    .copied()
                    .unwrap_or(if kept.whole { None } else { after })
            }
        }
    }

    fn kept(&self, id: &str) -> Option<&KeptValue> {
        match self {
            Self::Engine(_) => None,
            Self::Kept(kept) => kept.values.get(id),
        }
    }

    fn register(&self, id: &str) -> Cow<'_, Option<MaterializedRegisterEntry>> {
        match self {
            Self::Engine(engine) => Cow::Owned(engine.materialized().register(id).flatten()),
            Self::Kept(_) => match self.kept(id) {
                Some(KeptValue::Register(value)) => Cow::Borrowed(value),
                _ => Cow::Owned(None),
            },
        }
    }

    fn count(&self, id: &str) -> Cow<'_, Option<String>> {
        match self {
            Self::Engine(engine) => Cow::Owned(engine.materialized().count(id)),
            Self::Kept(_) => match self.kept(id) {
                Some(KeptValue::Count(value)) => Cow::Borrowed(value),
                _ => Cow::Owned(None),
            },
        }
    }

    fn set(&self, id: &str) -> Cow<'_, [CanonicalValue]> {
        match self {
            Self::Engine(engine) => Cow::Owned(engine.materialized().set(id).unwrap_or_default()),
            Self::Kept(_) => match self.kept(id) {
                Some(KeptValue::Set(value)) => Cow::Borrowed(value.as_slice()),
                _ => Cow::Borrowed(&[]),
            },
        }
    }

    fn map(&self, id: &str) -> Cow<'_, [MaterializedMapEntry]> {
        match self {
            Self::Engine(engine) => Cow::Owned(engine.materialized().map(id).unwrap_or_default()),
            Self::Kept(_) => match self.kept(id) {
                Some(KeptValue::Map(value)) => Cow::Borrowed(value.as_slice()),
                _ => Cow::Borrowed(&[]),
            },
        }
    }

    fn sequence(&self, id: &str) -> Cow<'_, [MaterializedSequenceEntry]> {
        match self {
            Self::Engine(engine) => {
                Cow::Owned(engine.materialized().sequence(id).unwrap_or_default())
            }
            Self::Kept(_) => match self.kept(id) {
                Some(KeptValue::Sequence(value)) => Cow::Borrowed(value.as_slice()),
                _ => Cow::Borrowed(&[]),
            },
        }
    }

    fn text(&self, id: &str) -> Cow<'_, [MaterializedTextScalar]> {
        match self {
            Self::Engine(engine) => Cow::Owned(engine.materialized().text(id).unwrap_or_default()),
            Self::Kept(_) => match self.kept(id) {
                Some(KeptValue::Text(value)) => Cow::Borrowed(value.as_slice()),
                _ => Cow::Borrowed(&[]),
            },
        }
    }

    fn tree(&self, id: &str) -> Result<Cow<'_, [MaterializedTreeEntry]>, String> {
        match self {
            Self::Engine(engine) => engine
                .materialized()
                .tree(id)
                .map(|entries| Cow::Owned(entries.unwrap_or_default()))
                .map_err(|e| e.to_string()),
            Self::Kept(_) => match self.kept(id) {
                Some(KeptValue::Tree(Ok(value))) => Ok(Cow::Borrowed(value.as_slice())),
                Some(KeptValue::Tree(Err(error))) => Err(error.clone()),
                _ => Ok(Cow::Borrowed(&[])),
            },
        }
    }
}

pub(super) struct ChangeCommit<'a> {
    before: ChangeBefore<'a>,
    after: &'a Engine,
    origin: ChangeOrigin,
    version: u64,
    /// The containers whose values may differ, when the caller knows them; every container's
    /// activity is still compared. `None` compares every value.
    touched: Option<&'a BTreeSet<String>>,
}

fn structural(group: &Group) -> bool {
    group.operations.iter().any(|operation| {
        !matches!(
            operation,
            Operation::TextInsert { .. }
                | Operation::TextRetract { .. }
                | Operation::TextMarkAssign { .. }
                | Operation::TextMarkRetract { .. }
        )
    })
}

/// `engine.changes().since(before, ...)`: the journal items one engine's state adds to another.
#[derive(Clone, Copy)]
pub struct Changes<'a> {
    pub(super) engine: &'a Engine,
}

impl Changes<'_> {
    /// Keep what deriving the change of delivering `groups` will read of this engine. Taken
    /// before the delivery; [`Self::since`] reads it after.
    #[must_use]
    pub fn baseline(&self, groups: &[Group]) -> ChangeBaseline {
        let engine = self.engine;
        let whole = groups.iter().any(structural);
        let mut touched = BTreeSet::new();
        for group in groups {
            touched.extend(touched_containers(group));
        }
        let mut kept = ChangeBaseline {
            activity: HashMap::new(),
            values: HashMap::new(),
            whole,
        };
        let mut valued: Vec<String> = touched.iter().cloned().collect();
        if whole {
            for id in engine.root_kinds.keys().chain(engine.creates.keys()) {
                kept.activity
                    .insert(id.clone(), engine.container(id).activity());
            }
            let mut owned: HashMap<&str, Vec<&str>> = HashMap::new();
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
            for id in &touched {
                kept.activity
                    .insert(id.clone(), engine.container(id).activity());
            }
        }
        let materialized = engine.materialized();
        for id in valued {
            let Some(kind) = engine.container(&id).kind() else {
                continue;
            };
            let value = match kind {
                ContainerKind::Register => {
                    KeptValue::Register(materialized.register(&id).flatten())
                }
                ContainerKind::Count => KeptValue::Count(materialized.count(&id)),
                ContainerKind::Set => KeptValue::Set(materialized.set(&id).unwrap_or_default()),
                ContainerKind::Map => KeptValue::Map(materialized.map(&id).unwrap_or_default()),
                ContainerKind::Sequence => {
                    KeptValue::Sequence(materialized.sequence(&id).unwrap_or_default())
                }
                ContainerKind::Text => KeptValue::Text(materialized.text(&id).unwrap_or_default()),
                ContainerKind::Tree => KeptValue::Tree(
                    materialized
                        .tree(&id)
                        .map(Option::unwrap_or_default)
                        .map_err(|e| e.to_string()),
                ),
            };
            kept.values.insert(id, value);
        }
        kept
    }

    /// Derive the change the deliveries since `before` made to this engine. Against a kept
    /// baseline, values are compared only in the containers `touched` names: a group names the
    /// containers its operations write and the ones its values publish, and a container it
    /// never mentions reads the same before and after. Against an earlier engine, every value
    /// is compared.
    pub fn since(
        &self,
        before: ChangeBefore<'_>,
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
            crate::protocol::Operation::RegisterAssign { value, .. }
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
        let mut container_ids: BTreeSet<String> = match &self.before {
            ChangeBefore::Engine(before) => before
                .root_kinds
                .keys()
                .chain(before.creates.keys())
                .cloned()
                .collect(),
            ChangeBefore::Kept(kept) => kept.ids().map(str::to_owned).collect(),
        };
        if !matches!(&self.before, ChangeBefore::Kept(kept) if !kept.whole) {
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
        if items.len() > CHANGE_ITEM_LIMIT {
            return Ok(vec![self.reset()?]);
        }
        if crate::change::measure_change_version(&items, &production_actors(self.after))?
            > CHANGE_BYTE_LIMIT
        {
            return Ok(vec![self.reset()?]);
        }
        Ok(items)
    }

    /// The engine that addresses `id`: the one after, or the one before for a container that is
    /// gone — which only a whole engine can tell.
    fn addressing(&self, id: &str) -> Option<&Engine> {
        if self.after.container(id).kind().is_some() {
            return Some(self.after);
        }
        match self.before {
            ChangeBefore::Engine(before) => Some(before),
            ChangeBefore::Kept(_) => None,
        }
    }

    fn container_order(&self, id: &str) -> (usize, String) {
        (
            self.addressing(id)
                .and_then(|engine| owners(engine, id).ok())
                .map_or(usize::MAX, |path| path.len()),
            id.to_owned(),
        )
    }

    fn reset(&self) -> Result<ChangeItem, String> {
        let container = self
            .after
            .roots
            .first()
            .or_else(|| match self.before {
                ChangeBefore::Engine(before) => before.roots.first(),
                ChangeBefore::Kept(_) => None,
            })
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
        let Some(engine) = self.addressing(id) else {
            return Ok(());
        };
        let Some(kind) = engine.container(id).kind() else {
            return Ok(());
        };
        let container = address(engine, id, kind);
        let owners = owners(engine, id)?;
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
            ContainerKind::Register => self.derive_register(id, container, owners, items),
            ContainerKind::Count => self.derive_count(id, container, owners, items),
            ContainerKind::Set => self.derive_set(id, container, owners, items),
            ContainerKind::Map => self.derive_map(id, container, owners, items),
            ContainerKind::Sequence => self.derive_sequence(id, container, owners, items),
            ContainerKind::Text => self.derive_text(id, container, owners, items),
            ContainerKind::Tree => self.derive_tree(id, container, owners, items)?,
        }
        Ok(())
    }

    fn derive_register(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) {
        let before = self.before.register(id);
        let after = self.after.materialized().register(id).flatten();
        if *before != after {
            items.push(ChangeItem::Register(RegisterChange {
                tag: RegisterTag::Register,
                version: self.version.to_string(),
                is_last: false,
                origin: self.origin.clone(),
                container: container.clone(),
                owners: owners.to_vec(),
                value: after.map(register_entry),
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
        if *before != after {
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

    fn derive_set(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) {
        let before = self.before.set(id);
        let before = keyed_values(&before);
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

    fn derive_map(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) {
        let before = self.before.map(id);
        let before = keyed_map(&before);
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
        let before = self.before.sequence(id);
        let after = self.after.materialized().sequence(id).unwrap_or_default();
        if before == after {
            return;
        }
        let (prefix, suffix) = shared_edges(&before, &after);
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

    fn derive_text(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) {
        let before = self.before.text(id);
        let after = self.after.materialized().text(id).unwrap_or_default();
        let before_plain = plain_scalars(&before);
        let after_plain = plain_scalars(&after);
        if before_plain != after_plain {
            let (prefix, suffix) = shared_edges(&before_plain, &after_plain);
            let inserted = &after[prefix..after.len() - suffix];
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
                removed: before[prefix..before.len() - suffix]
                    .iter()
                    .map(|scalar| scalar.scalar_id.clone())
                    .collect(),
                values: (!inserted.is_empty())
                    .then(|| TextRun {
                        text: inserted.iter().map(|scalar| scalar.value).collect(),
                        scalar_ids: inserted
                            .iter()
                            .map(|scalar| scalar.scalar_id.clone())
                            .collect(),
                    })
                    .into_iter()
                    .collect(),
            }));
        }
        derive_marks(self, container, owners, &before, &after, items);
    }

    fn derive_tree(
        &self,
        id: &str,
        container: &ChangeAddress,
        owners: &[ChangeAddress],
        items: &mut Vec<ChangeItem>,
    ) -> Result<(), String> {
        let before = self.before.tree(id)?;
        let before = keyed_tree(&before);
        let after = self
            .after
            .materialized()
            .tree(id)
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        let after = keyed_tree(&after);
        for node_id in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
            if before.get(node_id) == after.get(node_id) {
                continue;
            }
            items.push(ChangeItem::Tree(TreeChange {
                tag: TreeTag::Tree,
                version: self.version.to_string(),
                is_last: false,
                origin: self.origin.clone(),
                container: container.clone(),
                owners: owners.to_vec(),
                node_id: (*node_id).to_owned(),
                previous: before
                    .get(node_id)
                    .map(|entry| tree_entry((*entry).clone())),
                value: after.get(node_id).map(|entry| tree_entry((*entry).clone())),
            }));
        }
        Ok(())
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
        let parent = engine
            .op_container
            .get(&create.owner)
            .ok_or_else(|| "container owner operation has no container".to_owned())?;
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

fn register_entry(entry: MaterializedRegisterEntry) -> RegisterEntry {
    RegisterEntry {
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

fn keyed_marks(
    values: &[MaterializedTextScalar],
) -> BTreeMap<(String, String), MaterializedTextMark> {
    values
        .iter()
        .flat_map(|scalar| {
            scalar
                .marks
                .iter()
                .cloned()
                .map(|mark| ((scalar.scalar_id.clone(), mark.key.clone()), mark))
        })
        .collect()
}

fn derive_marks(
    commit: &ChangeCommit<'_>,
    container: &ChangeAddress,
    owners: &[ChangeAddress],
    before: &[MaterializedTextScalar],
    after: &[MaterializedTextScalar],
    items: &mut Vec<ChangeItem>,
) {
    let visible_after = after
        .iter()
        .map(|scalar| scalar.scalar_id.as_str())
        .collect::<BTreeSet<_>>();
    let before = keyed_marks(before);
    let after = keyed_marks(after);
    for selector in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
        if !visible_after.contains(selector.0.as_str()) {
            continue;
        }
        if before.get(selector) == after.get(selector) {
            continue;
        }
        let (scalar_id, key) = selector;
        items.push(ChangeItem::TextMark(TextMarkChange {
            tag: TextMarkTag::TextMark,
            version: commit.version.to_string(),
            is_last: false,
            origin: commit.origin.clone(),
            container: container.clone(),
            owners: owners.to_vec(),
            key: key.clone(),
            scalar_ids: vec![scalar_id.clone()],
            value: after.get(selector).map(|mark| TextMarkEntry {
                key: mark.key.clone(),
                operation_id: mark.operation_id.clone(),
                value: mark.value.clone(),
            }),
        }));
    }
}

fn set_last(items: &mut [ChangeItem]) {
    let last = items.len().checked_sub(1);
    for (index, item) in items.iter_mut().enumerate() {
        let is_last = Some(index) == last;
        match item {
            ChangeItem::Reset(change) => change.is_last = is_last,
            ChangeItem::Register(change) => change.is_last = is_last,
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

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;
    use crate::change::{
        BaselineOrigin, BaselineTag, OrdinaryKindTag, OrdinaryOrigin, OriginSource, RecoveryOrigin,
        RecoveryTag, RefusalRemoveTag, RestoreOrigin, RestoreTag, VisibilityKindTag,
        VisibilityOrigin,
    };
    use crate::protocol::{Container, ContainerOwner, Group, Operation, TextMarkAffinity};

    const ACTOR: &str = "a11ce00000000000000000000000000a";
    const OTHER: &str = "b0b0000000000000000000000000000b";

    fn engine(kind: ContainerKind) -> Engine {
        Engine::new(
            "1",
            &[Container {
                id: "field".to_owned(),
                kind,
            }],
        )
        .expect("engine")
    }

    fn group(
        actor: &str,
        counter: u64,
        dependencies: Vec<String>,
        operations: Vec<Operation>,
    ) -> Group {
        Group {
            id: format!("{actor}:{counter}"),
            actor_id: actor.to_owned(),
            counter: counter.to_string(),
            epoch: "1".to_owned(),
            dependency_group_ids: dependencies,
            context_root: None,
            context: Vec::new(),
            operations,
        }
    }

    fn ordinary(counter: u64) -> ChangeOrigin {
        ChangeOrigin::Ordinary(OrdinaryOrigin {
            source: OriginSource::Authoring,
            group_kind: OrdinaryKindTag::Ordinary,
            group_id: format!("{ACTOR}:{counter}"),
        })
    }

    fn derive(before: &Engine, after: &Engine, origin: ChangeOrigin) -> Vec<ChangeItem> {
        after
            .changes()
            .since(ChangeBefore::Engine(before), origin, 7, None)
            .expect("derived change")
    }

    #[test]
    fn every_container_family_derives_from_materialized_before_and_after_cuts() {
        let cases = [
            (
                ContainerKind::Register,
                Operation::RegisterAssign {
                    id: format!("{ACTOR}:1:0"),
                    container_id: "field".to_owned(),
                    value: CanonicalValue::String {
                        value: "value".to_owned(),
                    },
                },
                "register",
            ),
            (
                ContainerKind::Count,
                Operation::CountAdd {
                    id: format!("{ACTOR}:1:0"),
                    container_id: "field".to_owned(),
                    delta: "3".to_owned(),
                },
                "count",
            ),
            (
                ContainerKind::Set,
                Operation::SetAdd {
                    id: format!("{ACTOR}:1:0"),
                    container_id: "field".to_owned(),
                    value: CanonicalValue::String {
                        value: "member".to_owned(),
                    },
                },
                "set",
            ),
            (
                ContainerKind::Map,
                Operation::MapAssign {
                    id: format!("{ACTOR}:1:0"),
                    container_id: "field".to_owned(),
                    key: "key".to_owned(),
                    value: CanonicalValue::String {
                        value: "value".to_owned(),
                    },
                },
                "map",
            ),
            (
                ContainerKind::Sequence,
                Operation::SequenceInsert {
                    id: format!("{ACTOR}:1:0"),
                    container_id: "field".to_owned(),
                    element_id: format!("{ACTOR}:1:0"),
                    after_position_id: None,
                    value: CanonicalValue::String {
                        value: "value".to_owned(),
                    },
                },
                "sequence",
            ),
            (
                ContainerKind::Text,
                Operation::TextInsert {
                    id: format!("{ACTOR}:1:0"),
                    container_id: "field".to_owned(),
                    after_scalar_id: None,
                    text: "🧪".to_owned(),
                },
                "text",
            ),
            (
                ContainerKind::Tree,
                Operation::TreeInsert {
                    id: format!("{ACTOR}:1:0"),
                    container_id: "field".to_owned(),
                    node_id: format!("{ACTOR}:1:0"),
                    parent_node_id: None,
                    after_position_id: None,
                    value: CanonicalValue::String {
                        value: "node".to_owned(),
                    },
                },
                "tree",
            ),
        ];
        for (kind, operation, expected) in cases {
            let before = engine(kind);
            let mut after = before.clone();
            after
                .deliver(&group(ACTOR, 1, Vec::new(), vec![operation]))
                .expect("delivery");
            let items = derive(&before, &after, ordinary(1));
            assert_eq!(items.len(), 1, "{expected}");
            assert_eq!(items[0].type_name(), expected);
            assert!(item_is_last(&items[0]));
        }
    }

    #[test]
    fn text_marks_and_dynamic_owner_paths_are_derived_from_rich_state() {
        let before = engine(ContainerKind::Map);
        let mut after = before.clone();
        after
            .deliver(&group(
                ACTOR,
                1,
                Vec::new(),
                vec![
                    Operation::ContainerCreate {
                        id: format!("{ACTOR}:1:0"),
                        kind: ContainerKind::Text,
                        owner: ContainerOwner {
                            operation_id: format!("{ACTOR}:1:1"),
                            path: Vec::new(),
                        },
                    },
                    Operation::MapAssign {
                        id: format!("{ACTOR}:1:1"),
                        container_id: "field".to_owned(),
                        key: "body".to_owned(),
                        value: CanonicalValue::Container {
                            container_id: format!("{ACTOR}:1:0"),
                            kind: ContainerKind::Text,
                        },
                    },
                    Operation::TextInsert {
                        id: format!("{ACTOR}:1:2"),
                        container_id: format!("{ACTOR}:1:0"),
                        after_scalar_id: None,
                        text: "a".to_owned(),
                    },
                    Operation::TextMarkAssign {
                        id: format!("{ACTOR}:1:3"),
                        container_id: format!("{ACTOR}:1:0"),
                        scalar_ids: vec![format!("{ACTOR}:1:2/0")],
                        key: "bold".to_owned(),
                        value: CanonicalValue::Boolean { value: true },
                        affinity: Some(TextMarkAffinity {
                            start: crate::protocol::MarkBoundaryAffinity::Fixed,
                            end: crate::protocol::MarkBoundaryAffinity::Fixed,
                        }),
                    },
                ],
            ))
            .expect("delivery");
        let items = derive(&before, &after, ordinary(1));
        assert_eq!(
            items.iter().map(ChangeItem::type_name).collect::<Vec<_>>(),
            ["map", "text", "textMark", "container"]
        );
        let text = items
            .iter()
            .find_map(|item| match item {
                ChangeItem::Text(change) => Some(change),
                _ => None,
            })
            .expect("text change");
        assert_eq!(
            text.owners,
            vec![ChangeAddress {
                kind: ContainerKind::Map,
                reference: None
            }]
        );
        assert!(item_is_last(items.last().expect("last item")));
    }

    #[test]
    fn oversized_change_derivation_collapses_to_reset() {
        let before = engine(ContainerKind::Map);
        let mut after = before.clone();
        let payload = "x".repeat(196_000);
        after
            .deliver(&group(
                ACTOR,
                1,
                Vec::new(),
                vec![Operation::MapAssign {
                    id: format!("{ACTOR}:1:0"),
                    container_id: "field".to_owned(),
                    key: "first".to_owned(),
                    value: CanonicalValue::String {
                        value: payload.clone(),
                    },
                }],
            ))
            .expect("first delivery");
        after
            .deliver(&group(
                OTHER,
                1,
                Vec::new(),
                vec![Operation::MapAssign {
                    id: format!("{OTHER}:1:0"),
                    container_id: "field".to_owned(),
                    key: "second".to_owned(),
                    value: CanonicalValue::String { value: payload },
                }],
            ))
            .expect("second delivery");

        let items = derive(&before, &after, ordinary(1));
        assert!(matches!(items.as_slice(), [ChangeItem::Reset(_)]));
    }

    #[test]
    fn overlong_change_derivation_collapses_to_reset() {
        let before = engine(ContainerKind::Map);
        let mut after = before.clone();
        for counter in 1..=257_u64 {
            let container = format!("{ACTOR}:{counter}:0");
            let assignment = format!("{ACTOR}:{counter}:1");
            after
                .deliver(&group(
                    ACTOR,
                    counter,
                    Vec::new(),
                    vec![
                        Operation::ContainerCreate {
                            id: container.clone(),
                            kind: ContainerKind::Register,
                            owner: ContainerOwner {
                                operation_id: assignment.clone(),
                                path: Vec::new(),
                            },
                        },
                        Operation::MapAssign {
                            id: assignment,
                            container_id: "field".to_owned(),
                            key: format!("key-{counter}"),
                            value: CanonicalValue::Container {
                                container_id: container,
                                kind: ContainerKind::Register,
                            },
                        },
                    ],
                ))
                .expect("delivery");
        }

        let items = derive(&before, &after, ordinary(257));
        assert!(matches!(items.as_slice(), [ChangeItem::Reset(_)]));
    }

    #[test]
    fn losing_delivery_yields_no_items() {
        let mut before = engine(ContainerKind::Register);
        let first = group(
            ACTOR,
            1,
            Vec::new(),
            vec![Operation::RegisterAssign {
                id: format!("{ACTOR}:1:0"),
                container_id: "field".to_owned(),
                value: CanonicalValue::String {
                    value: "first".to_owned(),
                },
            }],
        );
        before.deliver(&first).expect("first");
        before
            .deliver(&group(
                ACTOR,
                2,
                vec![first.id.clone()],
                vec![Operation::RegisterAssign {
                    id: format!("{ACTOR}:2:0"),
                    container_id: "field".to_owned(),
                    value: CanonicalValue::String {
                        value: "winner".to_owned(),
                    },
                }],
            ))
            .expect("winner");
        let mut after = before.clone();
        after
            .deliver(&group(
                OTHER,
                1,
                Vec::new(),
                vec![Operation::RegisterAssign {
                    id: format!("{OTHER}:1:0"),
                    container_id: "field".to_owned(),
                    value: CanonicalValue::String {
                        value: "loser".to_owned(),
                    },
                }],
            ))
            .expect("loser");
        assert!(derive(
            &before,
            &after,
            ChangeOrigin::Ordinary(OrdinaryOrigin {
                source: OriginSource::Import,
                group_kind: OrdinaryKindTag::Ordinary,
                group_id: format!("{OTHER}:1"),
            })
        )
        .is_empty());
    }

    #[test]
    fn canonical_order_last_marker_and_overflow_reset_are_stable() {
        let before = engine(ContainerKind::Map);
        let mut small = before.clone();
        small
            .deliver(&group(
                ACTOR,
                1,
                Vec::new(),
                vec![
                    Operation::MapAssign {
                        id: format!("{ACTOR}:1:0"),
                        container_id: "field".to_owned(),
                        key: "z".to_owned(),
                        value: CanonicalValue::Null,
                    },
                    Operation::MapAssign {
                        id: format!("{ACTOR}:1:1"),
                        container_id: "field".to_owned(),
                        key: "a".to_owned(),
                        value: CanonicalValue::Null,
                    },
                ],
            ))
            .expect("small");
        let items = derive(&before, &small, ordinary(1));
        let keys = items
            .iter()
            .filter_map(|item| match item {
                ChangeItem::Map(change) => Some(change.key.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(keys, ["a", "z"]);
        assert!(!item_is_last(&items[0]));
        assert!(item_is_last(&items[1]));

        let mut large = before.clone();
        let operations = (0..257)
            .map(|index| Operation::MapAssign {
                id: format!("{ACTOR}:1:{index}"),
                container_id: "field".to_owned(),
                key: format!("{index:04}"),
                value: CanonicalValue::Null,
            })
            .collect();
        large
            .deliver(&group(ACTOR, 1, Vec::new(), operations))
            .expect("large");
        let overflow = derive(&before, &large, ordinary(1));
        assert_eq!(overflow.len(), 1);
        assert!(matches!(overflow[0], ChangeItem::Reset(_)));
    }

    #[test]
    fn every_registered_origin_variant_is_representable() {
        #[derive(Deserialize)]
        struct Fixture {
            change: FixtureChange,
        }
        #[derive(Deserialize)]
        struct FixtureChange {
            actions: Vec<FixtureAction>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct FixtureAction {
            source: String,
            group_kind: Option<String>,
        }
        let fixture: Fixture = serde_json::from_str(include_str!(
            "../../../../protocol/merge/binding/behavior.json"
        ))
        .expect("behavior fixture");
        let registered = fixture
            .change
            .actions
            .iter()
            .map(|action| (action.source.as_str(), action.group_kind.as_deref()))
            .collect::<BTreeSet<_>>();
        assert!(registered.contains(&("authoring", Some("ordinary"))));
        assert!(registered.contains(&("import", Some("ordinary"))));
        assert!(registered.contains(&("authoring", Some("visibility"))));
        assert!(registered.contains(&("import", Some("visibility"))));
        assert!(registered.contains(&("recovery", None)));
        assert!(registered.contains(&("restore", None)));
        let origins = [
            ChangeOrigin::Ordinary(OrdinaryOrigin {
                source: OriginSource::Authoring,
                group_kind: OrdinaryKindTag::Ordinary,
                group_id: format!("{ACTOR}:1"),
            }),
            ChangeOrigin::Ordinary(OrdinaryOrigin {
                source: OriginSource::Import,
                group_kind: OrdinaryKindTag::Ordinary,
                group_id: format!("{ACTOR}:1"),
            }),
            ChangeOrigin::Visibility(VisibilityOrigin {
                source: OriginSource::Authoring,
                group_kind: VisibilityKindTag::Visibility,
                group_id: format!("{ACTOR}:1"),
                target_group_id: format!("{OTHER}:1"),
                visible: false,
            }),
            ChangeOrigin::Visibility(VisibilityOrigin {
                source: OriginSource::Import,
                group_kind: VisibilityKindTag::Visibility,
                group_id: format!("{ACTOR}:1"),
                target_group_id: format!("{OTHER}:1"),
                visible: true,
            }),
            ChangeOrigin::Recovery(RecoveryOrigin {
                tag: RecoveryTag::Recovery,
                group_id: format!("{ACTOR}:1"),
                action: RefusalRemoveTag::RefusalRemove,
            }),
            ChangeOrigin::Restore(RestoreOrigin {
                tag: RestoreTag::Restore,
                previous_epoch: "1".to_owned(),
                epoch: "2".to_owned(),
            }),
            ChangeOrigin::Baseline(BaselineOrigin {
                tag: BaselineTag::Baseline,
            }),
        ];
        assert_eq!(origins.len(), 7);
    }

    fn item_is_last(item: &ChangeItem) -> bool {
        match item {
            ChangeItem::Reset(change) => change.is_last,
            ChangeItem::Register(change) => change.is_last,
            ChangeItem::Count(change) => change.is_last,
            ChangeItem::Set(change) => change.is_last,
            ChangeItem::Map(change) => change.is_last,
            ChangeItem::Sequence(change) => change.is_last,
            ChangeItem::Text(change) => change.is_last,
            ChangeItem::TextMark(change) => change.is_last,
            ChangeItem::Tree(change) => change.is_last,
            ChangeItem::Container(change) => change.is_last,
        }
    }
}
