//! Test-only decoder and fact-index subject for the hosted transaction contract.
#![expect(
    unreachable_pub,
    reason = "integration-test support is public only within this test crate"
)]

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const FORMAT: &str = "convex-crdt-hosted-transaction/v2";
const STATUS: &str = "reference-contract";
const PROOF: &str = "test-only-not-real-convex";

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fixture {
    pub format: String,
    pub status: String,
    pub proof: String,
    pub identity_vectors: Vec<IdentityVector>,
    pub cases: Vec<Case>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IdentityVector {
    pub token_identifier: String,
    pub replay_id: String,
    pub identity_key: String,
    pub outer_owner: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub name: String,
    pub initial: Initial,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Initial {
    pub lineages: Vec<Lineage>,
    pub groups: Vec<GroupRow>,
    pub actors: Vec<ActorRow>,
    pub settlements: Vec<Settlement>,
    pub mappings: Vec<Mapping>,
    pub ordinary_effects: u64,
    pub bundles: Vec<Bundle>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Lineage {
    Final {
        id: String,
        table: String,
        #[serde(rename = "rowId")]
        row_id: String,
        field: String,
        #[serde(rename = "originalFieldId")]
        original_field_id: String,
        epoch: u64,
        state: FinalState,
        detached: bool,
    },
    Alias {
        id: String,
        key: String,
        epoch: u64,
        state: AliasState,
        #[serde(rename = "originalFieldId")]
        original_field_id: String,
        detached: bool,
    },
}

impl Lineage {
    fn id(&self) -> &str {
        match self {
            Self::Final { id, .. } | Self::Alias { id, .. } => id,
        }
    }

    fn epoch(&self) -> u64 {
        match self {
            Self::Final { epoch, .. } | Self::Alias { epoch, .. } => *epoch,
        }
    }

    fn is_active(&self) -> bool {
        matches!(
            self,
            Self::Final {
                state: FinalState::Active,
                ..
            } | Self::Alias {
                state: AliasState::Active,
                ..
            }
        )
    }

    fn activate_alias(&mut self) {
        if let Self::Alias { state, .. } = self {
            *state = AliasState::Active;
        }
    }
}

fn canonical_lineage(lineage: &Lineage) -> String {
    match lineage {
        Lineage::Final {
            table,
            row_id,
            field,
            ..
        } => serde_json::to_string(&("final", table, row_id, field)).expect("lineage key"),
        Lineage::Alias { key, .. } => serde_json::to_string(&("alias", key)).expect("lineage key"),
    }
}

fn canonical_member(
    lineages: &HashMap<String, Lineage>,
    lineage: &str,
    group_id: &str,
) -> (String, String) {
    (
        canonical_lineage(lineages.get(lineage).expect("validated lineage")),
        group_id.to_owned(),
    )
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FinalState {
    Active,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AliasState {
    Unresolved,
    Active,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MemberKey {
    pub lineage: String,
    pub group_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GroupRow {
    pub lineage: String,
    pub group_id: String,
    pub actor_id: String,
    #[expect(
        dead_code,
        reason = "retained groups intentionally span superseded epochs"
    )]
    pub epoch: u64,
    pub fingerprint: Fingerprint,
    pub outer_owner: String,
    pub identity_key: String,
    pub outcome: SettlementOutcome,
    pub code: Option<GroupCode>,
    pub contexts: Vec<DependencyContext>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActorRow {
    pub lineage: String,
    pub actor_id: String,
    pub identity_key: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settlement {
    pub outer_owner: String,
    pub fingerprint: Fingerprint,
    pub claims: Vec<SettlementClaim>,
    pub outcome: SettlementOutcome,
    pub code: Option<GroupCode>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fingerprint {
    pub length: usize,
    pub digest: String,
    pub bytes_hex: String,
}

impl PartialEq for Fingerprint {
    fn eq(&self, other: &Self) -> bool {
        self.length == other.length && self.digest == other.digest
    }
}

impl Eq for Fingerprint {}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettlementClaim {
    pub lineage: String,
    pub group_id: String,
    pub actor_id: String,
    pub fingerprint: Fingerprint,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SettlementOutcome {
    Applied,
    Rejected,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GroupCode {
    IdentityConflict,
    StaleEpoch,
    LimitExceeded,
    DependencyCycle,
    DependencyRejected,
    DependencyExcluded,
    InvalidGroup,
    BundleRejected,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Mapping {
    pub lineage: String,
    pub final_key: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Insert {
    pub lineage: String,
    #[serde(rename = "insertOrdinal")]
    pub ordinal: u32,
    pub table: String,
    pub field: String,
    pub final_key: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Member {
    pub lineage: String,
    pub group_id: String,
    pub actor_id: String,
    pub epoch: u64,
    pub fingerprint: Fingerprint,
    pub dependencies: Vec<DependencyRef>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DependencyRef {
    pub lineage: String,
    pub group_id: String,
    pub kind: DependencyKind,
    pub context: DependencyContext,
    pub provenance: DependencyProvenance,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum DependencyKind {
    Internal,
    External,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum DependencyContext {
    Current,
    RestoreOrigin,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum DependencyProvenance {
    Hosted,
    Missing,
}

impl Member {
    pub(crate) fn key(&self) -> MemberKey {
        MemberKey {
            lineage: self.lineage.clone(),
            group_id: self.group_id.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Bundle {
    pub id: String,
    pub mutation_id: String,
    pub replay_id: String,
    pub fingerprint: Fingerprint,
    pub ordinary_effects: u64,
    #[serde(default)]
    pub scheduled_effects: u64,
    pub inserts: Vec<Insert>,
    pub members: Vec<Member>,
    pub handler: Handler,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Handler {
    Success {
        reached: Vec<MemberKey>,
    },
    MissingDependencyCaught {
        reached: Vec<MemberKey>,
    },
    BareError {
        reached: Vec<MemberKey>,
    },
    ForgedPrivateSignal {
        reached: Vec<MemberKey>,
    },
    ApplicationFailure {
        reached: Vec<MemberKey>,
    },
    SemanticFailure {
        reached: Vec<MemberKey>,
        failing: MemberKey,
        #[serde(deserialize_with = "deserialize_semantic_code")]
        code: GroupCode,
    },
}

fn deserialize_semantic_code<'de, D>(deserializer: D) -> Result<GroupCode, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let code = GroupCode::deserialize(deserializer)?;
    match code {
        GroupCode::InvalidGroup | GroupCode::LimitExceeded => Ok(code),
        _ => Err(serde::de::Error::custom(
            "semanticFailure code must be invalidGroup or limitExceeded",
        )),
    }
}

impl Handler {
    pub(crate) fn reached(&self) -> &[MemberKey] {
        match self {
            Self::Success { reached }
            | Self::MissingDependencyCaught { reached }
            | Self::BareError { reached }
            | Self::ForgedPrivateSignal { reached }
            | Self::ApplicationFailure { reached }
            | Self::SemanticFailure { reached, .. } => reached,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Step {
    Attempt {
        #[serde(rename = "authenticatedAs")]
        authenticated_as: String,
        bundle: String,
        expected: AttemptOutcome,
    },
    Acknowledge {
        #[serde(rename = "authenticatedAs")]
        authenticated_as: String,
        #[serde(rename = "replayId")]
        replay_id: String,
        fingerprint: Fingerprint,
        expected: AcknowledgeOutcome,
    },
    StartRemoval {
        lineage: String,
        #[serde(rename = "expectedEpoch")]
        expected_epoch: u64,
        #[serde(rename = "originalFieldId")]
        original_field_id: String,
        expected: RemovalStart,
    },
    RemovePage {
        lineage: String,
        limit: usize,
        expected: RemovalPage,
    },
    State {
        expected: StateSummary,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcknowledgeOutcome {
    pub deleted: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
pub enum AttemptOutcome {
    Applied {
        order: Vec<MemberKey>,
    },
    Duplicate {
        settlement: SettlementOutcome,
        code: Option<GroupCode>,
    },
    OuterConflict,
    Nonterminal {
        cause: NonterminalCause,
    },
    Rejected {
        scope: RejectionScope,
        code: GroupCode,
        members: Vec<MemberOutcome>,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NonterminalCause {
    MissingDependency,
    Unauthenticated,
    BareError,
    ForgedPrivateSignal,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RejectionScope {
    Outer,
    Bundle,
    Nonpersisted,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MemberOutcome {
    pub lineage: String,
    pub group_id: String,
    pub outcome: SettlementOutcome,
    pub code: Option<GroupCode>,
    pub source: OutcomeSource,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OutcomeSource {
    CreatedGroup,
    ExistingGroup,
    OuterClaim,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
pub enum RemovalStart {
    Started,
    AlreadyRemoving,
    AlreadyRetired,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemovalPage {
    pub deleted: usize,
    pub done: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StateSummary {
    pub settlements: usize,
    pub groups: usize,
    pub actors: usize,
    pub mappings: usize,
    pub tombstones: usize,
    pub active_lineages: usize,
    pub removing_lineages: usize,
    pub ordinary_effects: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RuntimeLineageState {
    Removing,
    Retired,
}

pub fn decode_fixture(bytes: &[u8]) -> Result<Fixture, String> {
    let fixture: Fixture = serde_json::from_slice(bytes)
        .map_err(|error| format!("invalid hosted fixture: {error}"))?;
    fixture.validate()?;
    Ok(fixture)
}

impl Fixture {
    fn validate(&self) -> Result<(), String> {
        if self.format != FORMAT || self.status != STATUS || self.proof != PROOF {
            return Err("unsupported hosted fixture metadata".into());
        }
        require_unique(
            self.cases.iter().map(|case| case.name.as_str()),
            "case names",
        )?;
        for vector in &self.identity_vectors {
            validate_identity_key(&vector.identity_key)?;
            validate_outer_owner(&vector.outer_owner)?;
            bounded(&vector.token_identifier, 1_024, "tokenIdentifier")?;
            bounded(&vector.replay_id, 128, "replayId")?;
            if derive_identity_key(&vector.token_identifier)? != vector.identity_key
                || derive_outer_owner(&vector.token_identifier, &vector.replay_id)?
                    != vector.outer_owner
            {
                return Err("identity vector derivation mismatch".into());
            }
        }
        for case in &self.cases {
            case.validate()?;
        }
        Ok(())
    }
}

impl Case {
    #[expect(
        clippy::too_many_lines,
        reason = "strict fixture validation keeps cross-record uniqueness checks together"
    )]
    fn validate(&self) -> Result<(), String> {
        let lineage_ids: HashSet<_> = self.initial.lineages.iter().map(Lineage::id).collect();
        if lineage_ids.len() != self.initial.lineages.len() {
            return Err(format!("{} has duplicate lineage ids", self.name));
        }
        require_unique(
            self.initial
                .lineages
                .iter()
                .map(canonical_lineage)
                .collect::<Vec<_>>()
                .iter()
                .map(String::as_str),
            "canonical lineage keys",
        )?;
        require_unique(
            self.initial.bundles.iter().map(|bundle| bundle.id.as_str()),
            "bundle ids",
        )?;
        for lineage in &self.initial.lineages {
            match lineage {
                Lineage::Final {
                    table,
                    row_id,
                    field,
                    ..
                } => {
                    nonempty(table, "table")?;
                    nonempty(row_id, "rowId")?;
                    nonempty(field, "field")?;
                    let Lineage::Final {
                        original_field_id, ..
                    } = lineage
                    else {
                        unreachable!()
                    };
                    if original_field_id != &format!("{table}/{row_id}/{field}") {
                        return Err("final originalFieldId is not canonical".into());
                    }
                }
                Lineage::Alias {
                    key,
                    epoch,
                    original_field_id,
                    ..
                } => {
                    validate_prefixed_hex(key, "pf1_", 64, "alias key")?;
                    if *epoch != 0 {
                        return Err("alias epoch must be zero".into());
                    }
                    if original_field_id != &format!("provisional/{key}") {
                        return Err("alias originalFieldId is not canonical".into());
                    }
                }
            }
        }
        for group in &self.initial.groups {
            validate_group_row(group)?;
            let lineage = self
                .initial
                .lineages
                .iter()
                .find(|lineage| lineage.id() == group.lineage)
                .ok_or_else(|| "group names unknown lineage".to_owned())?;
            let actor = self.initial.actors.iter().find(|actor| {
                actor.actor_id == group.actor_id
                    && self
                        .initial
                        .lineages
                        .iter()
                        .find(|candidate| candidate.id() == actor.lineage)
                        .is_some_and(|candidate| {
                            canonical_lineage(candidate) == canonical_lineage(lineage)
                        })
            });
            if actor.is_none_or(|actor| actor.identity_key != group.identity_key) {
                return Err("group has no matching immutable actor binding".into());
            }
        }
        for actor in &self.initial.actors {
            validate_actor(&actor.actor_id)?;
            validate_identity_key(&actor.identity_key)?;
            if !lineage_ids.contains(actor.lineage.as_str()) {
                return Err("actor names unknown lineage".into());
            }
        }
        for settlement in &self.initial.settlements {
            validate_settlement(settlement, &lineage_ids, &self.initial.lineages)?;
        }
        for mapping in &self.initial.mappings {
            nonempty(&mapping.final_key, "mapping finalKey")?;
            if !matches!(
                self.initial
                    .lineages
                    .iter()
                    .find(|lineage| lineage.id() == mapping.lineage),
                Some(Lineage::Alias { .. })
            ) {
                return Err("mapping must name an alias lineage".into());
            }
        }
        require_unique(
            self.initial
                .groups
                .iter()
                .map(|group| {
                    let lineage = self
                        .initial
                        .lineages
                        .iter()
                        .find(|lineage| lineage.id() == group.lineage)
                        .expect("validated lineage");
                    format!("{}\0{}", canonical_lineage(lineage), group.group_id)
                })
                .collect::<Vec<_>>()
                .iter()
                .map(String::as_str),
            "canonical group rows",
        )?;
        require_unique(
            self.initial
                .actors
                .iter()
                .map(|actor| {
                    let lineage = self
                        .initial
                        .lineages
                        .iter()
                        .find(|lineage| lineage.id() == actor.lineage)
                        .expect("validated lineage");
                    format!("{}\0{}", canonical_lineage(lineage), actor.actor_id)
                })
                .collect::<Vec<_>>()
                .iter()
                .map(String::as_str),
            "canonical actor rows",
        )?;
        require_unique(
            self.initial
                .settlements
                .iter()
                .map(|settlement| settlement.outer_owner.as_str()),
            "settlement outer owners",
        )?;
        require_unique(
            self.initial
                .mappings
                .iter()
                .map(|mapping| {
                    let lineage = self
                        .initial
                        .lineages
                        .iter()
                        .find(|lineage| lineage.id() == mapping.lineage)
                        .expect("validated lineage");
                    canonical_lineage(lineage)
                })
                .collect::<Vec<_>>()
                .iter()
                .map(String::as_str),
            "canonical mappings",
        )?;
        for bundle in &self.initial.bundles {
            bundle.validate(&lineage_ids, &self.initial.lineages)?;
            let attempts: Vec<_> = self
                .steps
                .iter()
                .filter_map(|step| match step {
                    Step::Attempt {
                        authenticated_as,
                        bundle: attempted,
                        ..
                    } if attempted == &bundle.id => Some(authenticated_as.as_str()),
                    _ => None,
                })
                .collect();
            for insert in &bundle.inserts {
                let Lineage::Alias { key, .. } = self
                    .initial
                    .lineages
                    .iter()
                    .find(|lineage| lineage.id() == insert.lineage)
                    .expect("validated alias lineage")
                else {
                    return Err("insert must name an alias lineage".into());
                };
                if attempts.is_empty()
                    || attempts.iter().any(|authenticated_as| {
                        derive_provisional_lineage(authenticated_as, &bundle.mutation_id, insert)
                            .map_or(true, |derived| derived != *key)
                    })
                {
                    return Err("insert does not derive its alias".into());
                }
            }
        }
        for step in &self.steps {
            match step {
                Step::Attempt {
                    authenticated_as,
                    bundle,
                    ..
                } => {
                    bounded(authenticated_as, 1_024, "authenticatedAs")?;
                    if !self.initial.bundles.iter().any(|item| item.id == *bundle) {
                        return Err(format!("unknown bundle {bundle}"));
                    }
                }
                Step::Acknowledge {
                    authenticated_as,
                    replay_id,
                    fingerprint,
                    ..
                } => {
                    bounded(authenticated_as, 1_024, "authenticatedAs")?;
                    bounded(replay_id, 128, "replayId")?;
                    validate_fingerprint(fingerprint, "acknowledgement fingerprint")?;
                }
                Step::StartRemoval {
                    lineage,
                    expected_epoch,
                    original_field_id,
                    ..
                } => {
                    let stored = self
                        .initial
                        .lineages
                        .iter()
                        .find(|candidate| candidate.id() == lineage)
                        .ok_or_else(|| "removal names unknown lineage".to_owned())?;
                    let matches = match stored {
                        Lineage::Final {
                            epoch,
                            original_field_id: original,
                            detached,
                            ..
                        }
                        | Lineage::Alias {
                            epoch,
                            original_field_id: original,
                            detached,
                            ..
                        } => *detached && epoch == expected_epoch && original == original_field_id,
                    };
                    if !matches {
                        return Err("removal guard does not match retained lineage".into());
                    }
                }
                Step::RemovePage { lineage, limit, .. } => {
                    if !(1..=64).contains(limit) {
                        return Err("removal page limit must be in 1..=64".into());
                    }
                    if !lineage_ids.contains(lineage.as_str()) {
                        return Err("removal page names unknown lineage".into());
                    }
                }
                Step::State { .. } => {}
            }
        }
        Ok(())
    }
}

impl Bundle {
    fn validate(&self, lineage_ids: &HashSet<&str>, lineages: &[Lineage]) -> Result<(), String> {
        bounded(&self.mutation_id, 128, "mutationId")?;
        bounded(&self.replay_id, 128, "replayId")?;
        validate_fingerprint(&self.fingerprint, "bundle fingerprint")?;
        require_unique(
            self.members
                .iter()
                .map(|member| format!("{}\0{}", member.lineage, member.group_id))
                .collect::<Vec<_>>()
                .iter()
                .map(String::as_str),
            "bundle lineage/group ids",
        )?;
        if self.handler.reached().len() > self.members.len() {
            return Err("handler reaches too many members".into());
        }
        for (member, reached) in self.members.iter().zip(self.handler.reached()) {
            if member.key() != *reached {
                return Err("handler order differs from member order".into());
            }
        }
        for member in &self.members {
            if !lineage_ids.contains(member.lineage.as_str()) {
                return Err("member names unknown lineage".into());
            }
            validate_actor(&member.actor_id)?;
            validate_group(&member.group_id)?;
            validate_fingerprint(&member.fingerprint, "member fingerprint")?;
            if member.actor_id[3..] != member.group_id[3..35] {
                return Err("group actor differs from actorId".into());
            }
            for dependency in &member.dependencies {
                validate_group(&dependency.group_id)?;
                if !lineage_ids.contains(dependency.lineage.as_str()) {
                    return Err("dependency names unknown lineage".into());
                }
            }
        }
        for insert in &self.inserts {
            if !matches!(
                lineages
                    .iter()
                    .find(|lineage| lineage.id() == insert.lineage),
                Some(Lineage::Alias { .. })
            ) {
                return Err("insert must name an alias lineage".into());
            }
            nonempty(&insert.final_key, "insert finalKey")?;
        }
        Ok(())
    }
}

pub fn derive_identity_key(token_identifier: &str) -> Result<String, String> {
    let token = bounded(token_identifier, 1_024, "tokenIdentifier")?;
    let mut hasher = Sha256::new();
    hasher.update(b"convex-crdt/authenticated-identity/v1\0");
    hasher.update((token.len() as u32).to_be_bytes());
    hasher.update(token);
    Ok(format!("ik1_{}", hex(&hasher.finalize())))
}

pub fn derive_outer_owner(token_identifier: &str, replay_id: &str) -> Result<String, String> {
    let identity = derive_identity_key(token_identifier)?;
    let identity_raw = decode_hex(&identity[4..])?;
    let replay = bounded(replay_id, 128, "replayId")?;
    let mut hasher = Sha256::new();
    hasher.update(b"convex-crdt/outer-owner/v1\0");
    hasher.update(identity_raw);
    hasher.update((replay.len() as u32).to_be_bytes());
    hasher.update(replay);
    Ok(format!("oo1_{}", hex(&hasher.finalize())))
}

fn derive_provisional_lineage(
    token_identifier: &str,
    mutation_id: &str,
    insert: &Insert,
) -> Result<String, String> {
    let identity = derive_identity_key(token_identifier)?;
    let identity_raw = decode_hex(&identity[4..])?;
    let mutation = bounded(mutation_id, 128, "mutationId")?;
    let table = bounded(&insert.table, 128, "table")?;
    let field = bounded(&insert.field, 1_024, "field")?;
    let mut hasher = Sha256::new();
    hasher.update(b"convex-crdt/provisional-field-lineage/v1\0");
    hasher.update(identity_raw);
    hasher.update((mutation.len() as u32).to_be_bytes());
    hasher.update(mutation);
    hasher.update(insert.ordinal.to_be_bytes());
    hasher.update((table.len() as u32).to_be_bytes());
    hasher.update(table);
    hasher.update((field.len() as u32).to_be_bytes());
    hasher.update(field);
    Ok(format!("pf1_{}", hex(&hasher.finalize())))
}

pub struct Subject {
    lineages: HashMap<String, Lineage>,
    runtime_lineages: HashMap<String, RuntimeLineageState>,
    groups: BTreeMap<(String, String), GroupRow>,
    actors: BTreeMap<(String, String), ActorRow>,
    settlements: HashMap<String, Settlement>,
    mappings: HashMap<String, String>,
    tombstones: BTreeMap<String, String>,
    bundles: HashMap<String, Bundle>,
    ordinary_effects: u64,
    scheduled_effects: u64,
}

impl Subject {
    pub fn new(case: &Case) -> Self {
        let lineages: HashMap<_, _> = case
            .initial
            .lineages
            .iter()
            .cloned()
            .map(|lineage| (lineage.id().to_owned(), lineage))
            .collect();
        Self {
            lineages: lineages.clone(),
            runtime_lineages: HashMap::new(),
            groups: case
                .initial
                .groups
                .iter()
                .cloned()
                .map(|group| {
                    let lineage = lineages.get(&group.lineage).expect("validated lineage");
                    ((canonical_lineage(lineage), group.group_id.clone()), group)
                })
                .collect(),
            actors: case
                .initial
                .actors
                .iter()
                .cloned()
                .map(|actor| {
                    let lineage = lineages.get(&actor.lineage).expect("validated lineage");
                    ((canonical_lineage(lineage), actor.actor_id.clone()), actor)
                })
                .collect(),
            settlements: case
                .initial
                .settlements
                .iter()
                .cloned()
                .map(|settlement| (settlement.outer_owner.clone(), settlement))
                .collect(),
            mappings: case
                .initial
                .mappings
                .iter()
                .map(|mapping| {
                    let lineage = lineages.get(&mapping.lineage).expect("validated lineage");
                    (canonical_lineage(lineage), mapping.final_key.clone())
                })
                .collect(),
            tombstones: BTreeMap::new(),
            bundles: case
                .initial
                .bundles
                .iter()
                .cloned()
                .map(|bundle| (bundle.id.clone(), bundle))
                .collect(),
            ordinary_effects: case.initial.ordinary_effects,
            scheduled_effects: 0,
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one ordered reference admission path keeps precedence reviewable"
    )]
    pub fn attempt(&mut self, bundle_id: &str, authenticated_as: &str) -> AttemptOutcome {
        let bundle = self
            .bundles
            .get(bundle_id)
            .unwrap_or_else(|| panic!("unknown bundle {bundle_id}"))
            .clone();
        let identity_key = derive_identity_key(authenticated_as).expect("validated identity");
        let outer_owner =
            derive_outer_owner(authenticated_as, &bundle.replay_id).expect("validated owner");
        if let Some(settlement) = self.settlements.get(&outer_owner) {
            if settlement.fingerprint != bundle.fingerprint
                || !same_claims(&settlement.claims, &bundle.members)
            {
                return AttemptOutcome::OuterConflict;
            }
            return AttemptOutcome::Duplicate {
                settlement: settlement.outcome,
                code: settlement.code,
            };
        }
        let mut pending_groups = self.groups.clone();
        let mut pending_actors = self.actors.clone();
        let mut pending_mappings = self.mappings.clone();
        let mut admissions = Vec::new();
        for (index, reached) in bundle.handler.reached().iter().enumerate() {
            let Some(member) = bundle.members.get(index) else {
                return self.outer_reject(&bundle, &outer_owner, GroupCode::InvalidGroup);
            };
            if reached != &member.key() {
                return self.outer_reject(&bundle, &outer_owner, GroupCode::InvalidGroup);
            }
            let lineage = self
                .lineages
                .get(&member.lineage)
                .expect("validated lineage");
            let lineage_key = canonical_lineage(lineage);
            if self.tombstones.contains_key(&lineage_key) {
                return nonpersisted_stale(&bundle, index);
            }
            if matches!(lineage, Lineage::Alias { .. }) {
                let insert = bundle
                    .inserts
                    .iter()
                    .find(|insert| insert.lineage == member.lineage);
                if let Some(insert) = insert {
                    let Lineage::Alias { key, .. } = lineage else {
                        unreachable!("alias branch")
                    };
                    if derive_provisional_lineage(authenticated_as, &bundle.mutation_id, insert)
                        .is_err_and(|_| true)
                        || derive_provisional_lineage(authenticated_as, &bundle.mutation_id, insert)
                            .is_ok_and(|derived| derived != *key)
                    {
                        return self.outer_reject(&bundle, &outer_owner, GroupCode::InvalidGroup);
                    }
                    if pending_mappings
                        .get(&lineage_key)
                        .is_some_and(|mapped| mapped != &insert.final_key)
                    {
                        return self.outer_reject(
                            &bundle,
                            &outer_owner,
                            GroupCode::IdentityConflict,
                        );
                    }
                    pending_mappings.insert(lineage_key.clone(), insert.final_key.clone());
                } else if !pending_mappings.contains_key(&lineage_key) {
                    return self.outer_reject(&bundle, &outer_owner, GroupCode::InvalidGroup);
                }
            }
            let stored_key = canonical_member(&self.lineages, &member.lineage, &member.group_id);
            if let Some(existing) = pending_groups.get(&stored_key) {
                let binding = pending_actors.get(&(lineage_key.clone(), member.actor_id.clone()));
                if binding.is_none_or(|binding| {
                    binding.identity_key != existing.identity_key
                        || binding.identity_key != identity_key
                }) {
                    return self.outer_reject(&bundle, &outer_owner, GroupCode::IdentityConflict);
                }
                if existing.fingerprint != member.fingerprint
                    || existing.outer_owner != outer_owner
                    || existing.actor_id != member.actor_id
                {
                    return self.outer_reject(&bundle, &outer_owner, GroupCode::IdentityConflict);
                }
                admissions.push((index, true));
                if existing.outcome == SettlementOutcome::Rejected {
                    return self.terminal_at(
                        &bundle,
                        index,
                        existing.code.expect("validated rejection code"),
                        pending_actors,
                        &outer_owner,
                    );
                }
                continue;
            }
            let actor_key = (lineage_key.clone(), member.actor_id.clone());
            if pending_actors
                .get(&actor_key)
                .is_some_and(|binding| binding.identity_key != identity_key)
            {
                return self.outer_reject(&bundle, &outer_owner, GroupCode::IdentityConflict);
            }
            pending_actors.insert(
                actor_key,
                ActorRow {
                    lineage: member.lineage.clone(),
                    actor_id: member.actor_id.clone(),
                    identity_key: identity_key.clone(),
                },
            );
            admissions.push((index, false));
            if member.epoch != lineage.epoch() {
                return self.terminal_at(
                    &bundle,
                    index,
                    GroupCode::StaleEpoch,
                    pending_actors,
                    &outer_owner,
                );
            }
            for dependency in &member.dependencies {
                if canonical_lineage(
                    self.lineages
                        .get(&dependency.lineage)
                        .expect("validated dependency lineage"),
                ) != lineage_key
                {
                    return self.terminal_at(
                        &bundle,
                        index,
                        GroupCode::InvalidGroup,
                        pending_actors,
                        &outer_owner,
                    );
                }
                let dependency_key =
                    canonical_member(&self.lineages, &dependency.lineage, &dependency.group_id);
                if dependency.kind == DependencyKind::Internal {
                    let position = bundle.members.iter().position(|candidate| {
                        canonical_member(&self.lineages, &candidate.lineage, &candidate.group_id)
                            == dependency_key
                    });
                    if position.is_none_or(|position| position >= index) {
                        return self.terminal_at(
                            &bundle,
                            index,
                            GroupCode::DependencyCycle,
                            pending_actors,
                            &outer_owner,
                        );
                    }
                    continue;
                }
                let Some(receipt) = pending_groups.get(&dependency_key) else {
                    return AttemptOutcome::Nonterminal {
                        cause: NonterminalCause::MissingDependency,
                    };
                };
                if dependency.provenance != DependencyProvenance::Hosted {
                    return AttemptOutcome::Nonterminal {
                        cause: NonterminalCause::MissingDependency,
                    };
                }
                if receipt.outcome == SettlementOutcome::Rejected {
                    return self.terminal_at(
                        &bundle,
                        index,
                        GroupCode::DependencyRejected,
                        pending_actors,
                        &outer_owner,
                    );
                }
                if !receipt.contexts.contains(&dependency.context) {
                    return self.terminal_at(
                        &bundle,
                        index,
                        GroupCode::DependencyExcluded,
                        pending_actors,
                        &outer_owner,
                    );
                }
            }
        }
        match &bundle.handler {
            Handler::MissingDependencyCaught { .. } | Handler::ForgedPrivateSignal { .. } => {
                return AttemptOutcome::Nonterminal {
                    cause: NonterminalCause::ForgedPrivateSignal,
                };
            }
            Handler::BareError { .. } => {
                return AttemptOutcome::Nonterminal {
                    cause: NonterminalCause::BareError,
                };
            }
            Handler::ApplicationFailure { .. } => {
                return self.outer_reject(&bundle, &outer_owner, GroupCode::InvalidGroup);
            }
            Handler::SemanticFailure {
                reached,
                failing,
                code,
            } => {
                let failing_index = reached.len().saturating_sub(1);
                if reached.is_empty() || reached.get(failing_index) != Some(failing) {
                    return self.outer_reject(&bundle, &outer_owner, GroupCode::InvalidGroup);
                }
                return self.terminal_at(
                    &bundle,
                    failing_index,
                    *code,
                    pending_actors,
                    &outer_owner,
                );
            }
            Handler::Success { .. } => {}
        }
        if bundle.handler.reached().len() != bundle.members.len() {
            return self.outer_reject(&bundle, &outer_owner, GroupCode::InvalidGroup);
        }
        for (index, existing) in admissions {
            if existing {
                continue;
            }
            let member = &bundle.members[index];
            pending_groups.insert(
                canonical_member(&self.lineages, &member.lineage, &member.group_id),
                GroupRow {
                    lineage: member.lineage.clone(),
                    group_id: member.group_id.clone(),
                    actor_id: member.actor_id.clone(),
                    epoch: member.epoch,
                    fingerprint: member.fingerprint.clone(),
                    outer_owner: outer_owner.clone(),
                    identity_key: identity_key.clone(),
                    outcome: SettlementOutcome::Applied,
                    code: None,
                    contexts: vec![DependencyContext::Current, DependencyContext::RestoreOrigin],
                },
            );
        }
        for insert in &bundle.inserts {
            self.lineages
                .get_mut(&insert.lineage)
                .expect("validated lineage")
                .activate_alias();
        }
        self.groups = pending_groups;
        self.actors = pending_actors;
        self.mappings = pending_mappings;
        self.ordinary_effects += bundle.ordinary_effects;
        self.scheduled_effects += bundle.scheduled_effects;
        self.settlements.insert(
            outer_owner.clone(),
            Settlement {
                outer_owner,
                fingerprint: bundle.fingerprint.clone(),
                claims: claims_of(&bundle),
                outcome: SettlementOutcome::Applied,
                code: None,
            },
        );
        AttemptOutcome::Applied {
            order: bundle.members.iter().map(Member::key).collect(),
        }
    }

    pub fn acknowledge(
        &mut self,
        token_identifier: &str,
        replay_id: &str,
        fingerprint: &Fingerprint,
    ) -> AcknowledgeOutcome {
        let owner = derive_outer_owner(token_identifier, replay_id).expect("validated owner");
        let deleted = self
            .settlements
            .get(&owner)
            .is_some_and(|settlement| settlement.fingerprint == *fingerprint);
        if deleted {
            self.settlements.remove(&owner);
        }
        AcknowledgeOutcome { deleted }
    }

    pub fn unauthenticated_attempt() -> AttemptOutcome {
        AttemptOutcome::Nonterminal {
            cause: NonterminalCause::Unauthenticated,
        }
    }

    pub fn start_removal(
        &mut self,
        lineage: &str,
        expected_epoch: u64,
        original_field_id: &str,
    ) -> RemovalStart {
        let value = self.lineages.get(lineage).expect("unknown lineage");
        let valid = match value {
            Lineage::Final {
                epoch,
                original_field_id: stored,
                detached,
                ..
            }
            | Lineage::Alias {
                epoch,
                original_field_id: stored,
                detached,
                ..
            } => *detached && *epoch == expected_epoch && stored == original_field_id,
        };
        assert!(valid, "removal precondition failed");
        match self.runtime_lineages.get(lineage) {
            Some(RuntimeLineageState::Removing) => return RemovalStart::AlreadyRemoving,
            Some(RuntimeLineageState::Retired) => return RemovalStart::AlreadyRetired,
            None => {}
        }
        self.runtime_lineages
            .insert(lineage.to_owned(), RuntimeLineageState::Removing);
        self.tombstones
            .insert(canonical_lineage(value), original_field_id.to_owned());
        RemovalStart::Started
    }

    pub fn remove_page(&mut self, lineage: &str, limit: usize) -> RemovalPage {
        assert!(
            (1..=64).contains(&limit),
            "removal page limit must be in 1..=64"
        );
        if self.runtime_lineages.get(lineage) == Some(&RuntimeLineageState::Retired) {
            return RemovalPage {
                deleted: 0,
                done: true,
            };
        }
        assert_eq!(
            self.runtime_lineages.get(lineage),
            Some(&RuntimeLineageState::Removing),
            "lineage is not removing"
        );
        let mut deleted = 0;
        let canonical = canonical_lineage(self.lineages.get(lineage).expect("lineage"));
        while deleted < limit {
            if let Some(key) = self.groups.keys().find(|key| key.0 == canonical).cloned() {
                self.groups.remove(&key);
                deleted += 1;
                continue;
            }
            if let Some(key) = self
                .actors
                .keys()
                .find(|(candidate, _)| candidate == &canonical)
                .cloned()
            {
                self.actors.remove(&key);
                deleted += 1;
                continue;
            }
            if self.mappings.remove(&canonical).is_some() {
                deleted += 1;
                continue;
            }
            self.runtime_lineages
                .insert(lineage.to_owned(), RuntimeLineageState::Retired);
            deleted += 1;
            break;
        }
        RemovalPage {
            deleted,
            done: self.runtime_lineages.get(lineage) == Some(&RuntimeLineageState::Retired),
        }
    }

    pub fn state(&self) -> StateSummary {
        StateSummary {
            settlements: self.settlements.len(),
            groups: self.groups.len(),
            actors: self.actors.len(),
            mappings: self.mappings.len(),
            tombstones: self.tombstones.len(),
            active_lineages: self
                .lineages
                .iter()
                .filter(|(id, lineage)| {
                    lineage.is_active() && !self.runtime_lineages.contains_key(*id)
                })
                .count(),
            removing_lineages: self
                .runtime_lineages
                .values()
                .filter(|state| **state == RuntimeLineageState::Removing)
                .count(),
            ordinary_effects: self.ordinary_effects,
        }
    }

    pub fn scheduled_effects(&self) -> u64 {
        self.scheduled_effects
    }

    fn terminal_at(
        &mut self,
        bundle: &Bundle,
        failing_index: usize,
        code: GroupCode,
        pending_actors: BTreeMap<(String, String), ActorRow>,
        outer_owner: &str,
    ) -> AttemptOutcome {
        let mut outcomes = Vec::with_capacity(bundle.members.len());
        for (index, member) in bundle.members.iter().enumerate() {
            if index > failing_index {
                outcomes.push(member_outcome(
                    member,
                    GroupCode::BundleRejected,
                    OutcomeSource::OuterClaim,
                ));
                continue;
            }
            let key = canonical_member(&self.lineages, &member.lineage, &member.group_id);
            if let Some(existing) = self.groups.get(&key) {
                outcomes.push(MemberOutcome {
                    lineage: member.lineage.clone(),
                    group_id: member.group_id.clone(),
                    outcome: existing.outcome,
                    code: existing.code,
                    source: OutcomeSource::ExistingGroup,
                });
                continue;
            }
            let member_code = if index == failing_index {
                code
            } else {
                GroupCode::BundleRejected
            };
            let actor_key = (
                canonical_lineage(self.lineages.get(&member.lineage).expect("lineage")),
                member.actor_id.clone(),
            );
            let identity_key = pending_actors
                .get(&actor_key)
                .expect("identity admitted before terminal classification")
                .identity_key
                .clone();
            self.groups.insert(
                key,
                GroupRow {
                    lineage: member.lineage.clone(),
                    group_id: member.group_id.clone(),
                    actor_id: member.actor_id.clone(),
                    epoch: member.epoch,
                    fingerprint: member.fingerprint.clone(),
                    outer_owner: outer_owner.to_owned(),
                    identity_key,
                    outcome: SettlementOutcome::Rejected,
                    code: Some(member_code),
                    contexts: vec![DependencyContext::Current, DependencyContext::RestoreOrigin],
                },
            );
            outcomes.push(member_outcome(
                member,
                member_code,
                OutcomeSource::CreatedGroup,
            ));
        }
        self.actors = pending_actors;
        self.settlements.insert(
            outer_owner.to_owned(),
            Settlement {
                outer_owner: outer_owner.to_owned(),
                fingerprint: bundle.fingerprint.clone(),
                claims: claims_of(bundle),
                outcome: SettlementOutcome::Rejected,
                code: Some(code),
            },
        );
        AttemptOutcome::Rejected {
            scope: RejectionScope::Bundle,
            code,
            members: outcomes,
        }
    }

    fn outer_reject(
        &mut self,
        bundle: &Bundle,
        outer_owner: &str,
        code: GroupCode,
    ) -> AttemptOutcome {
        self.settlements.insert(
            outer_owner.to_owned(),
            Settlement {
                outer_owner: outer_owner.to_owned(),
                fingerprint: bundle.fingerprint.clone(),
                claims: claims_of(bundle),
                outcome: SettlementOutcome::Rejected,
                code: Some(code),
            },
        );
        AttemptOutcome::Rejected {
            scope: RejectionScope::Outer,
            code,
            members: bundle
                .members
                .iter()
                .enumerate()
                .map(|(index, member)| {
                    member_outcome(
                        member,
                        if index == 0 {
                            code
                        } else {
                            GroupCode::BundleRejected
                        },
                        OutcomeSource::OuterClaim,
                    )
                })
                .collect(),
        }
    }
}

fn member_outcome(member: &Member, code: GroupCode, source: OutcomeSource) -> MemberOutcome {
    MemberOutcome {
        lineage: member.lineage.clone(),
        group_id: member.group_id.clone(),
        outcome: SettlementOutcome::Rejected,
        code: Some(code),
        source,
    }
}

fn claims_of(bundle: &Bundle) -> Vec<SettlementClaim> {
    bundle
        .members
        .iter()
        .map(|member| SettlementClaim {
            lineage: member.lineage.clone(),
            group_id: member.group_id.clone(),
            actor_id: member.actor_id.clone(),
            fingerprint: member.fingerprint.clone(),
        })
        .collect()
}

fn same_claims(claims: &[SettlementClaim], members: &[Member]) -> bool {
    claims.len() == members.len()
        && claims.iter().zip(members).all(|(claim, member)| {
            claim.lineage == member.lineage
                && claim.group_id == member.group_id
                && claim.actor_id == member.actor_id
                && claim.fingerprint == member.fingerprint
        })
}

fn nonpersisted_stale(bundle: &Bundle, failing_index: usize) -> AttemptOutcome {
    AttemptOutcome::Rejected {
        scope: RejectionScope::Nonpersisted,
        code: GroupCode::StaleEpoch,
        members: bundle
            .members
            .iter()
            .enumerate()
            .map(|(index, member)| {
                member_outcome(
                    member,
                    if index == failing_index {
                        GroupCode::StaleEpoch
                    } else {
                        GroupCode::BundleRejected
                    },
                    OutcomeSource::OuterClaim,
                )
            })
            .collect(),
    }
}

fn validate_group_row(group: &GroupRow) -> Result<(), String> {
    validate_group(&group.group_id)?;
    validate_actor(&group.actor_id)?;
    validate_fingerprint(&group.fingerprint, "group fingerprint")?;
    if group.actor_id[3..] != group.group_id[3..35] {
        return Err("group actor differs from actorId".into());
    }
    validate_outer_owner(&group.outer_owner)?;
    validate_identity_key(&group.identity_key)?;
    if (group.outcome == SettlementOutcome::Rejected) != group.code.is_some() {
        return Err("group code must exist exactly for rejected row".into());
    }
    Ok(())
}

fn validate_settlement(
    settlement: &Settlement,
    lineage_ids: &HashSet<&str>,
    lineages: &[Lineage],
) -> Result<(), String> {
    validate_outer_owner(&settlement.outer_owner)?;
    validate_fingerprint(&settlement.fingerprint, "settlement fingerprint")?;
    if (settlement.outcome == SettlementOutcome::Rejected) != settlement.code.is_some() {
        return Err("settlement code must exist exactly for rejected row".into());
    }
    if settlement
        .claims
        .iter()
        .any(|claim| !lineage_ids.contains(claim.lineage.as_str()))
    {
        return Err("settlement claim names unknown lineage".into());
    }
    require_unique(
        settlement
            .claims
            .iter()
            .map(|claim| {
                let lineage = lineages
                    .iter()
                    .find(|lineage| lineage.id() == claim.lineage)
                    .expect("claim lineage presence validated below");
                format!("{}\0{}", canonical_lineage(lineage), claim.group_id)
            })
            .collect::<Vec<_>>()
            .iter()
            .map(String::as_str),
        "settlement claims",
    )?;
    for claim in &settlement.claims {
        validate_group(&claim.group_id)?;
        validate_actor(&claim.actor_id)?;
        if claim.actor_id[3..] != claim.group_id[3..35] {
            return Err("settlement claim group actor differs from actorId".into());
        }
        validate_fingerprint(&claim.fingerprint, "settlement claim fingerprint")?;
    }
    Ok(())
}

fn validate_actor(value: &str) -> Result<(), String> {
    validate_prefixed_hex(value, "a1_", 32, "actor")?;
    if value[3..].bytes().all(|byte| byte == b'0') {
        return Err("actor must be nonzero".into());
    }
    Ok(())
}

fn validate_group(value: &str) -> Result<(), String> {
    if value.len() != 52 || !value.starts_with("g1_") || value.as_bytes()[35] != b'_' {
        return Err("group is not canonical".into());
    }
    validate_actor(&format!("a1_{}", &value[3..35]))?;
    validate_digest_fragment(&value[36..], 16, "group counter")
}

fn validate_identity_key(value: &str) -> Result<(), String> {
    validate_prefixed_hex(value, "ik1_", 64, "identity key")
}

fn validate_outer_owner(value: &str) -> Result<(), String> {
    validate_prefixed_hex(value, "oo1_", 64, "outer owner")
}

fn validate_digest(value: &str, path: &str) -> Result<(), String> {
    validate_digest_fragment(value, 64, path)
}

fn validate_fingerprint(value: &Fingerprint, path: &str) -> Result<(), String> {
    validate_digest(&value.digest, path)?;
    if value.length > u32::MAX as usize {
        return Err(format!("{path} length exceeds u32"));
    }
    let hex_digits = value
        .length
        .checked_mul(2)
        .ok_or_else(|| format!("{path} length overflows"))?;
    validate_digest_fragment(&value.bytes_hex, hex_digits, &format!("{path} bytesHex"))?;
    let bytes = decode_hex(&value.bytes_hex)?;
    if bytes.len() != value.length {
        return Err(format!("{path} length does not match bytesHex"));
    }
    let actual = hex(&Sha256::digest(bytes));
    if actual != value.digest {
        return Err(format!("{path} digest does not match decoded bytes"));
    }
    Ok(())
}

fn validate_prefixed_hex(
    value: &str,
    prefix: &str,
    digits: usize,
    path: &str,
) -> Result<(), String> {
    let Some(suffix) = value.strip_prefix(prefix) else {
        return Err(format!("{path} is not canonical"));
    };
    validate_digest_fragment(suffix, digits, path)
}

fn validate_digest_fragment(value: &str, digits: usize, path: &str) -> Result<(), String> {
    if value.len() != digits
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(format!("{path} is not canonical"));
    }
    Ok(())
}

fn require_unique<'a>(values: impl Iterator<Item = &'a str>, path: &str) -> Result<(), String> {
    let mut seen = HashSet::new();
    if values.into_iter().all(|value| seen.insert(value)) {
        Ok(())
    } else {
        Err(format!("{path} must be unique"))
    }
}

fn nonempty<'a>(value: &'a str, path: &str) -> Result<&'a [u8], String> {
    if value.is_empty() {
        Err(format!("{path} must not be empty"))
    } else {
        Ok(value.as_bytes())
    }
}

fn bounded<'a>(value: &'a str, maximum: usize, path: &str) -> Result<&'a [u8], String> {
    let bytes = nonempty(value, path)?;
    if bytes.len() > maximum {
        Err(format!("{path} exceeds {maximum} UTF-8 bytes"))
    } else {
        Ok(bytes)
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        result.push(DIGITS[(byte >> 4) as usize] as char);
        result.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    result
}

fn decode_hex(value: &str) -> Result<Vec<u8>, String> {
    if !value.len().is_multiple_of(2) {
        return Err("hex input has odd length".into());
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).map_err(|error| error.to_string())?;
            u8::from_str_radix(text, 16).map_err(|error| error.to_string())
        })
        .collect()
}
