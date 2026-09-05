//! Strict fixture decoder and canonical byte derivations for the native component contract.
#![expect(
    unreachable_pub,
    reason = "integration-test support is public only within this test crate"
)]
#![expect(
    dead_code,
    reason = "the strict decoder retains the frozen operation envelope while its behavioral oracle is redesigned"
)]
#![allow(
    clippy::large_enum_variant,
    clippy::map_unwrap_or,
    clippy::semicolon_if_nothing_returned,
    clippy::struct_field_names,
    clippy::too_many_lines,
    reason = "the strict independent fixture decoder mirrors frozen wire shapes and keeps schema validation auditable as one closed pass"
)]

use std::{
    cmp::Ordering,
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt,
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

const FORMAT: &str = "convex-crdt-native-component/v1";
const STATUS: &str = "reference-contract";
const PROOF: &str = "test-only-not-real-convex";
const LAYOUT_ORACLE: &str = "convex@1.45.0/getDocumentSize";
const LAYOUT_STATUS: &str = "measurement-only-no-semantic-page-codec-credit";
const LAYOUT_TARGETS: [u64; 4] = [16_384, 32_768, 65_536, 131_072];
const LAYOUT_COPY_LEAVES: u64 = 256;
const CONVEX_DOCUMENT_LIMIT_BYTES: u64 = 1_048_576;
const CONVEX_WRITE_BUDGET_BYTES: u64 = 16_777_216;

pub const RUST_LAYOUT_SIZING_ORACLE_CREDIT: &str =
    "none-rust-consumes-typescript-explicit-measurements";
pub const RUST_LAYOUT_PAGE_CODEC_CREDIT: &str = "none-measurement-only";

#[derive(Debug, Eq, PartialEq)]
pub struct DecodeError(String);

impl DecodeError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for DecodeError {}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fixture {
    pub format: String,
    pub status: String,
    pub proof: String,
    pub limits: Limits,
    pub vectors: Vectors,
    pub feed_cases: Vec<FeedCase>,
    pub node_cases: Vec<NodeCase>,
    pub store_cases: Vec<StoreCase>,
    pub commit_ts_witness: serde_json::Value,
    pub receipt_proof: serde_json::Value,
    pub occ_cases: serde_json::Value,
    pub full_fold_base: serde_json::Value,
    pub page_codec: serde_json::Value,
    pub order_topology: serde_json::Value,
    pub text_mark_index: serde_json::Value,
    pub value_and_family_codec: serde_json::Value,
    pub schema: serde_json::Value,
    pub layout_measurements: LayoutMeasurements,
}

impl Fixture {
    pub fn decode_json(bytes: &[u8]) -> Result<Self, DecodeError> {
        let fixture: Self = serde_json::from_slice(bytes)
            .map_err(|error| DecodeError::new(format!("native component fixture: {error}")))?;
        if fixture.format != FORMAT {
            return Err(DecodeError::new(format!(
                "unsupported fixture format {}",
                fixture.format
            )));
        }
        if fixture.status != STATUS {
            return Err(DecodeError::new(format!(
                "unsupported fixture status {}",
                fixture.status
            )));
        }
        if fixture.proof != PROOF {
            return Err(DecodeError::new(format!(
                "unsupported fixture proof {}",
                fixture.proof
            )));
        }
        if fixture.limits.receipt_entries == 0 {
            return Err(DecodeError::new("fixture limits must be positive"));
        }
        fixture.validate()?;
        Ok(fixture)
    }

    fn validate(&self) -> Result<(), DecodeError> {
        let genesis = derive_genesis_prefix(
            &self.vectors.genesis.lineage,
            self.vectors.genesis.epoch.value(),
        )?;
        if genesis != self.vectors.genesis {
            return Err(DecodeError::new(
                "genesis does not reproduce its canonical prefix",
            ));
        }
        self.vectors.validate()?;
        for case in &self.feed_cases {
            validate_lineage(&case.lineage)?;
            // Executing the feed state machine here is what makes this a second subject rather
            // than a second decoder: the trace it derives must reproduce the fixture's hash, so
            // every entry digest, prefix fold, and context root is closed in both languages.
            let mut subject = NativeFeedSubject::new(case, self.limits.receipt_entries);
            subject.run()?;
            if subject.traces.len() != case.operations.len() {
                return Err(DecodeError::new(format!(
                    "feed case {} traced {} of {} operations",
                    case.name,
                    subject.traces.len(),
                    case.operations.len()
                )));
            }
            if subject
                .traces
                .iter()
                .any(|trace| trace.facts.contains_key("metrics"))
            {
                return Err(DecodeError::new(format!(
                    "feed case {} derived a metric rather than an outcome",
                    case.name
                )));
            }
            let (_, derived) = derive_feed_trace_encoding(&subject.traces)?;
            if derived != case.expected.trace_hash {
                return Err(DecodeError::new(format!(
                    "feed case {} derived trace hash {} but the fixture pins {}",
                    case.name,
                    derived.to_hex(),
                    case.expected.trace_hash.to_hex()
                )));
            }
        }
        for case in &self.node_cases {
            case.validate()?;
        }
        for case in &self.store_cases {
            case.validate()?;
        }
        self.layout_measurements.validate()?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    pub receipt_entries: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Vectors {
    pub genesis: FeedPrefix,
    pub feed_entries: Vec<FeedEntryVector>,
    pub node_content: Vec<NodeContentVector>,
    pub node_ref_encoding: Vec<NodeRefEncodingVector>,
    pub integer_bounds: IntegerBounds,
}

impl Vectors {
    fn validate(&self) -> Result<(), DecodeError> {
        const DISPOSITIONS: [DurableSettlementDisposition; 7] = [
            DurableSettlementDisposition::Applied,
            DurableSettlementDisposition::StaleEpoch,
            DurableSettlementDisposition::LimitExceeded,
            DurableSettlementDisposition::DependencyRejected,
            DurableSettlementDisposition::DependencyExcluded,
            DurableSettlementDisposition::InvalidGroup,
            DurableSettlementDisposition::BundleRejected,
        ];
        if self.feed_entries.len() != DISPOSITIONS.len() {
            return Err(DecodeError::new(
                "feed entry vectors must cover all terminal dispositions",
            ));
        }
        for (vector, disposition) in self.feed_entries.iter().zip(DISPOSITIONS) {
            vector.validate()?;
            if vector.members.first().map(|member| member.disposition) != Some(disposition) {
                return Err(DecodeError::new(
                    "feed entry vectors are not in terminal disposition order",
                ));
            }
        }
        if self.node_ref_encoding.len() < NodeFamily::ALL.len() {
            return Err(DecodeError::new(
                "node reference vectors must cover every family",
            ));
        }
        for (vector, family) in self.node_ref_encoding.iter().zip(NodeFamily::ALL) {
            if vector.node_ref.family != family {
                return Err(DecodeError::new(
                    "node reference vectors are not in family tag order",
                ));
            }
            vector.validate()?;
        }
        for vector in &self.node_ref_encoding[NodeFamily::ALL.len()..] {
            vector.validate()?;
        }
        for vector in &self.node_content {
            vector.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IntegerBounds {
    pub commit_ts: CanonicalI64,
    pub entry_count: CanonicalU64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeContentVector {
    pub name: String,
    pub family: NodeFamily,
    pub codec: u16,
    pub bytes_hex: CanonicalHex,
    pub expected: NodeContentExpected,
}

impl NodeContentVector {
    pub fn derived_ref(&self) -> Result<NodeRef, DecodeError> {
        derive_node_ref(self.family, self.codec, &self.bytes_hex.0)
    }

    fn validate(&self) -> Result<(), DecodeError> {
        let derived = self.derived_ref()?;
        if derived != self.expected.node_ref()
            || derived.canonical_bytes() != self.expected.ref_hex.0
        {
            return Err(DecodeError::new(
                "node content vector does not reproduce its NodeRef",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeContentExpected {
    pub family: NodeFamily,
    pub codec: u16,
    pub canonical_length: u32,
    pub root_hash: DigestHex,
    pub ref_hex: RefHex,
}

impl NodeContentExpected {
    pub fn node_ref(&self) -> NodeRef {
        NodeRef {
            family: self.family,
            codec: self.codec,
            canonical_length: self.canonical_length,
            root_hash: self.root_hash,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeRefEncodingVector {
    pub name: String,
    #[serde(rename = "ref")]
    pub node_ref: NodeRef,
    pub expected_hex: RefHex,
}

impl NodeRefEncodingVector {
    fn validate(&self) -> Result<(), DecodeError> {
        if self.node_ref.canonical_bytes() != self.expected_hex.0 {
            return Err(DecodeError::new(
                "node reference vector does not reproduce its canonical bytes",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedEntryVector {
    pub name: String,
    pub lineage: FieldLineage,
    pub epoch: CanonicalU64,
    pub committed_at: CanonicalI64,
    pub outer_owner_hex: DigestHex,
    pub members: Vec<CanonicalTerminalMember>,
    pub expected: FeedEntryExpected,
}

impl FeedEntryVector {
    pub fn derived_expected(&self) -> Result<FeedEntryExpected, DecodeError> {
        let scope = scope_bytes(&self.lineage, self.epoch.value())?;
        let members = self
            .members
            .iter()
            .map(CanonicalTerminalMember::borrowed)
            .collect::<Vec<_>>();
        let entry = derive_entry_bytes(
            &self.lineage,
            self.epoch.value(),
            self.committed_at.value(),
            &self.outer_owner_hex.0,
            &members,
        )?;
        let entry_digest = DigestHex(sha256(&[&entry]));
        let d0 = DigestHex(sha256(&[b"convex-crdt/feed-prefix/genesis/v1\0", &scope]));
        Ok(FeedEntryExpected {
            scope_hex: CanonicalHex(scope),
            entry_hex: CanonicalHex(entry),
            entry_digest,
            d0,
            d1: derive_prefix_step(d0, entry_digest),
        })
    }

    fn validate(&self) -> Result<(), DecodeError> {
        if self.members.is_empty() || self.members.len() > usize::from(u16::MAX) {
            return Err(DecodeError::new(
                "terminal member count must be between 1 and 65535",
            ));
        }
        for (index, member) in self.members.iter().enumerate() {
            if self.members[..index]
                .iter()
                .any(|prior| prior.group_id_hex == member.group_id_hex)
            {
                return Err(DecodeError::new("duplicate terminal group id"));
            }
        }
        if self.expected != self.derived_expected()? {
            return Err(DecodeError::new(
                "feed entry vector does not reproduce its canonical bytes and hashes",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CanonicalTerminalMember {
    pub group_id_hex: GroupHex,
    pub disposition: DurableSettlementDisposition,
    pub capsule_digest_hex: DigestHex,
}

impl CanonicalTerminalMember {
    fn borrowed(&self) -> TerminalMember<'_> {
        TerminalMember {
            group_id: &self.group_id_hex.0,
            disposition: self.disposition,
            capsule_digest: &self.capsule_digest_hex.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedEntryExpected {
    pub scope_hex: CanonicalHex,
    pub entry_hex: CanonicalHex,
    pub entry_digest: DigestHex,
    pub d0: DigestHex,
    pub d1: DigestHex,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedCase {
    pub name: String,
    pub lineage: String,
    pub field_lineage: FieldLineage,
    pub epoch: CanonicalU64,
    pub operations: Vec<FeedOperation>,
    pub expected: FeedExpected,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedExpected {
    pub trace_hash: DigestHex,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayoutMeasurements {
    pub oracle: String,
    pub status: String,
    pub copy_leaves: u64,
    pub document_limit_bytes: u64,
    pub write_budget_bytes: u64,
    pub targets: Vec<u64>,
    pub rows: Vec<LayoutRow>,
    pub expected: LayoutExpected,
    pub mutants: Vec<LayoutMutantExpectation>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayoutRow {
    pub kind: LayoutRowKind,
    pub family: NodeFamily,
    pub codec: u16,
    pub root_hash_hex: DigestHex,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum LayoutRowKind {
    #[serde(rename = "stateNode")]
    State,
    #[serde(rename = "directoryNode")]
    Directory,
    #[serde(rename = "textNode")]
    Text,
    #[serde(rename = "valueNode")]
    Value,
}

impl LayoutRowKind {
    const FAMILIES: [(Self, NodeFamily); 4] = [
        (Self::State, NodeFamily::State),
        (Self::Directory, NodeFamily::Directory),
        (Self::Text, NodeFamily::Text),
        (Self::Value, NodeFamily::Value),
    ];
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayoutExpected {
    pub measurements: Vec<LayoutMeasurement>,
    pub trace_hex: CanonicalHex,
    pub trace_hash: DigestHex,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayoutMeasurement {
    pub row_kind: LayoutRowKind,
    pub target_bytes: u64,
    pub effective_payload_bytes: u64,
    pub rows_per_leaf: u64,
    pub row_bytes: u64,
    pub leaf_bytes: u64,
    pub row_overhead_bytes: u64,
    pub copy_leaves: u64,
    pub copy_documents: u64,
    pub copy_bytes: u64,
    pub document_limit_bytes: u64,
    pub write_budget_bytes: u64,
    pub document_status: LayoutDocumentStatus,
    pub write_status: LayoutWriteStatus,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LayoutDocumentStatus {
    Fits,
    Exceeds,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LayoutWriteStatus {
    CandidateRange,
    ConsumesBudget,
    ExceedsBudget,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum LayoutMutant {
    IgnoreConvexRowOverhead,
    ScalarPerRowText,
    OneMiBHotTarget,
}

impl LayoutMutant {
    const ALL: [Self; 3] = [
        Self::IgnoreConvexRowOverhead,
        Self::ScalarPerRowText,
        Self::OneMiBHotTarget,
    ];
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayoutMutantExpectation {
    pub mode: LayoutMutant,
    pub trace_hash: DigestHex,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutTrace {
    pub measurements: Vec<LayoutMeasurement>,
}

impl LayoutMeasurements {
    fn validate(&self) -> Result<(), DecodeError> {
        if self.oracle != LAYOUT_ORACLE {
            return Err(DecodeError::new("unsupported layout sizing oracle"));
        }
        if self.status != LAYOUT_STATUS {
            return Err(DecodeError::new("unsupported layout evidence status"));
        }
        if self.copy_leaves != LAYOUT_COPY_LEAVES
            || self.document_limit_bytes != CONVEX_DOCUMENT_LIMIT_BYTES
            || self.write_budget_bytes != CONVEX_WRITE_BUDGET_BYTES
        {
            return Err(DecodeError::new(
                "layout must retain the registered Convex 1.45 measurement constants",
            ));
        }
        if self.targets != LAYOUT_TARGETS {
            return Err(DecodeError::new(
                "layout targets must be exactly 16, 32, 64, and 128 KiB",
            ));
        }
        let row_families = self
            .rows
            .iter()
            .map(|row| (row.kind, row.family))
            .collect::<Vec<_>>();
        if row_families != LayoutRowKind::FAMILIES {
            return Err(DecodeError::new(
                "layout rows must cover each registered unified-node family in order",
            ));
        }
        let expected_pairs = self
            .rows
            .iter()
            .flat_map(|row| self.targets.iter().map(move |target| (row.kind, *target)))
            .collect::<Vec<_>>();
        let actual_pairs = self
            .expected
            .measurements
            .iter()
            .map(|measurement| (measurement.row_kind, measurement.target_bytes))
            .collect::<Vec<_>>();
        if actual_pairs != expected_pairs {
            return Err(DecodeError::new(
                "layout measurements must cover the row/target matrix in order",
            ));
        }
        let actual = execute_layout_measurements(self, None)?;
        if actual.measurements != self.expected.measurements {
            return Err(DecodeError::new(
                "layout arithmetic does not reproduce the measured matrix",
            ));
        }
        let (trace_bytes, trace_hash) = derive_layout_trace_encoding(&actual)?;
        if trace_bytes != self.expected.trace_hex.0 || trace_hash != self.expected.trace_hash {
            return Err(DecodeError::new(
                "layout trace commitment does not encode the expected measurements",
            ));
        }
        let modes = self
            .mutants
            .iter()
            .map(|mutant| mutant.mode)
            .collect::<Vec<_>>();
        if modes != LayoutMutant::ALL {
            return Err(DecodeError::new(
                "layout mutants must cover every registered mutant in order",
            ));
        }
        Ok(())
    }
}

pub fn execute_layout_measurements(
    config: &LayoutMeasurements,
    mutant: Option<LayoutMutant>,
) -> Result<LayoutTrace, DecodeError> {
    let mut measurements = Vec::with_capacity(config.rows.len() * config.targets.len());
    for (row_index, row) in config.rows.iter().enumerate() {
        for (target_index, target_bytes) in config.targets.iter().copied().enumerate() {
            let sample = config
                .expected
                .measurements
                .get(row_index * config.targets.len() + target_index)
                .ok_or_else(|| DecodeError::new("layout measured row is absent"))?;
            measurements.push(derive_layout_measurement(
                config,
                row.kind,
                target_bytes,
                sample.row_bytes,
                mutant,
            )?);
        }
    }
    Ok(LayoutTrace { measurements })
}

fn derive_layout_measurement(
    config: &LayoutMeasurements,
    row_kind: LayoutRowKind,
    target_bytes: u64,
    measured_row_bytes: u64,
    mutant: Option<LayoutMutant>,
) -> Result<LayoutMeasurement, DecodeError> {
    // This is deliberately an explicit TS measurement input, not an
    // independent Rust implementation of Convex getDocumentSize.
    let measured_overhead = measured_row_bytes
        .checked_sub(target_bytes)
        .ok_or_else(|| DecodeError::new("measured layout row is smaller than its payload"))?;
    let effective_payload_bytes = if mutant == Some(LayoutMutant::OneMiBHotTarget) {
        config.document_limit_bytes
    } else {
        target_bytes
    };
    let scalar_per_row =
        mutant == Some(LayoutMutant::ScalarPerRowText) && row_kind == LayoutRowKind::Text;
    let rows_per_leaf = if scalar_per_row {
        effective_payload_bytes
    } else {
        1
    };
    let measured_payload_bytes = if scalar_per_row {
        1
    } else {
        effective_payload_bytes
    };
    let oracle_row_bytes = measured_payload_bytes
        .checked_add(measured_overhead)
        .ok_or_else(|| DecodeError::new("layout row bytes overflow u64"))?;
    let row_bytes = if mutant == Some(LayoutMutant::IgnoreConvexRowOverhead) {
        effective_payload_bytes
    } else {
        oracle_row_bytes
    };
    let leaf_bytes = row_bytes
        .checked_mul(rows_per_leaf)
        .ok_or_else(|| DecodeError::new("layout leaf bytes overflow u64"))?;
    let copy_documents = config
        .copy_leaves
        .checked_mul(rows_per_leaf)
        .ok_or_else(|| DecodeError::new("layout copy documents overflow u64"))?;
    let copy_bytes = leaf_bytes
        .checked_mul(config.copy_leaves)
        .ok_or_else(|| DecodeError::new("layout copy bytes overflow u64"))?;
    let row_overhead_bytes = leaf_bytes
        .checked_sub(effective_payload_bytes)
        .ok_or_else(|| DecodeError::new("layout leaf is smaller than its effective payload"))?;
    Ok(LayoutMeasurement {
        row_kind,
        target_bytes,
        effective_payload_bytes,
        rows_per_leaf,
        row_bytes,
        leaf_bytes,
        row_overhead_bytes,
        copy_leaves: config.copy_leaves,
        copy_documents,
        copy_bytes,
        document_limit_bytes: config.document_limit_bytes,
        write_budget_bytes: config.write_budget_bytes,
        document_status: if row_bytes <= config.document_limit_bytes {
            LayoutDocumentStatus::Fits
        } else {
            LayoutDocumentStatus::Exceeds
        },
        write_status: match copy_bytes.cmp(&config.write_budget_bytes) {
            Ordering::Less => LayoutWriteStatus::CandidateRange,
            Ordering::Equal => LayoutWriteStatus::ConsumesBudget,
            Ordering::Greater => LayoutWriteStatus::ExceedsBudget,
        },
    })
}

pub fn derive_layout_trace_encoding(
    trace: &LayoutTrace,
) -> Result<(Vec<u8>, DigestHex), DecodeError> {
    let measurements = canonical_json_digest(&trace.measurements)?;
    let mut bytes = Vec::with_capacity(52 + 32);
    bytes.extend_from_slice(b"convex-crdt/hosted-layout-measurement-trace/v1\0");
    bytes.extend_from_slice(&measurements);
    let hash = DigestHex(sha256(&[&bytes]));
    Ok((bytes, hash))
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreCase {
    pub name: String,
    pub initial_rows: StoreRows,
    pub request: StoreRequest,
    pub expected: StoreExpected,
    pub mutants: Vec<StoreMutantExpectation>,
}

impl StoreCase {
    fn validate(&self) -> Result<(), DecodeError> {
        validate_lineage(&self.request.lineage)?;
        if self.request.suffix_bound == usize::MAX {
            return Err(DecodeError::new(
                "suffixBound must leave room for the bound-plus-one read",
            ));
        }
        if self.request.genesis.through_commit_ts.is_some() {
            return Err(DecodeError::new("request genesis cut must be null"));
        }
        for row in &self.initial_rows.checkpoints {
            validate_lineage(&row.lineage)?;
            if row.prefix.through_commit_ts.is_none() {
                return Err(DecodeError::new("checkpoint cut must not be null"));
            }
        }
        for row in &self.initial_rows.confirmed_replicas {
            validate_lineage(&row.lineage)?;
            if row
                .confirmed
                .as_ref()
                .is_some_and(|prefix| prefix.through_commit_ts.is_none())
            {
                return Err(DecodeError::new("confirmed replica cut must not be null"));
            }
        }
        for row in &self.initial_rows.feed_entries {
            validate_lineage(&row.lineage)?;
        }
        if DigestHex(sha256(&[&self.expected.trace_hex.0])) != self.expected.trace_hash {
            return Err(DecodeError::new(
                "expected trace bytes do not match traceHash",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreRows {
    pub checkpoints: Vec<StoreCheckpoint>,
    pub confirmed_replicas: Vec<StoreConfirmedReplica>,
    pub feed_entries: Vec<StoreFeed>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreCheckpoint {
    pub id: String,
    pub lineage: String,
    pub epoch: CanonicalU64,
    pub prefix: StorePrefix,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreConfirmedReplica {
    pub id: String,
    pub replica: String,
    pub lineage: String,
    pub epoch: CanonicalU64,
    pub confirmed: Option<StorePrefix>,
    pub working: Option<StorePrefix>,
    pub published_context_root: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreFeed {
    pub id: String,
    pub lineage: String,
    pub epoch: CanonicalU64,
    pub committed_at: CanonicalI64,
    pub entry_digest: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StorePrefix {
    pub through_commit_ts: Option<CanonicalI64>,
    pub entry_count: CanonicalU64,
    pub prefix_digest: String,
    pub context_root: String,
    pub state_root: String,
    pub page_directory_root: String,
    pub order_directory_root: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreRequest {
    pub lineage: String,
    pub epoch: CanonicalU64,
    pub suffix_bound: usize,
    pub genesis: StorePrefix,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreExpected {
    pub result: StoreResult,
    pub accesses: Vec<StoreAccess>,
    pub meters: StoreMeters,
    pub trace_hex: CanonicalHex,
    pub trace_hash: DigestHex,
}

impl StoreExpected {
    pub fn trace(&self) -> StoreTrace {
        StoreTrace {
            result: self.result.clone(),
            accesses: self.accesses.clone(),
            meters: self.meters,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum StoreMutant {
    AllReplica,
    AllHistory,
    SharedHead,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreMutantExpectation {
    pub mode: StoreMutant,
    pub trace_hash: DigestHex,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct StoreTrace {
    pub result: StoreResult,
    pub accesses: Vec<StoreAccess>,
    pub meters: StoreMeters,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum StoreResult {
    Current {
        upper_commit_ts: Option<CanonicalI64>,
        base: StoreBase,
        materialized: StoreMaterialized,
    },
    CatchUp {
        upper_commit_ts: CanonicalI64,
        base: StoreBase,
    },
    InvariantError {
        message: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreBase {
    pub source: StoreBaseSource,
    pub row_id: Option<String>,
    pub prefix: StorePrefix,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StoreBaseSource {
    Genesis,
    Checkpoint,
    ConfirmedReplica,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreMaterialized {
    pub base: StorePrefix,
    pub suffix: Vec<StoreFeed>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum StoreAccess {
    Range {
        purpose: StorePurpose,
        table: StoreTable,
        index: StoreIndex,
        scope: StoreScope,
        lower_exclusive: Option<CanonicalI64>,
        upper_inclusive: Option<CanonicalI64>,
        order: StoreOrder,
        take: usize,
        returned_ids: Vec<String>,
        documents_read: u64,
        bytes_read: u64,
    },
    Point {
        table: StoreTable,
        key: String,
        result: StorePointResult,
        returned_ids: Vec<String>,
        documents_read: u64,
        bytes_read: u64,
    },
}

impl StoreAccess {
    fn documents_read(&self) -> u64 {
        match self {
            Self::Range { documents_read, .. } | Self::Point { documents_read, .. } => {
                *documents_read
            }
        }
    }

    fn bytes_read(&self) -> u64 {
        match self {
            Self::Range { bytes_read, .. } | Self::Point { bytes_read, .. } => *bytes_read,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StorePurpose {
    LatestFeed,
    CheckpointBase,
    ConfirmedReplicaBase,
    Suffix,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StoreTable {
    Checkpoints,
    ConfirmedReplicas,
    FeedEntries,
    FieldHeads,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum StoreIndex {
    #[serde(rename = "by_lineage_epoch_through")]
    Through,
    #[serde(rename = "by_lineage_epoch_confirmed_through")]
    ConfirmedThrough,
    #[serde(rename = "by_lineage_epoch_committed_at")]
    CommittedAt,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreScope {
    pub lineage: Option<String>,
    pub epoch: Option<CanonicalU64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StoreOrder {
    Asc,
    Desc,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StorePointResult {
    Hit,
    Miss,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreMeters {
    pub point_lookups: u64,
    pub indexed_range_lookups: u64,
    pub documents_read: u64,
    pub bytes_read: u64,
    pub canonical_bytes_decoded: u64,
    pub records_decoded: u64,
    pub immutable_nodes_read: u64,
    pub immutable_nodes_written: u64,
    pub hashes_computed: u64,
    pub documents_written: u64,
    pub documents_deleted: u64,
}

impl StoreMeters {
    fn from_accesses(accesses: &[StoreAccess]) -> Self {
        let documents_read = accesses.iter().map(StoreAccess::documents_read).sum();
        Self {
            point_lookups: accesses
                .iter()
                .filter(|access| matches!(access, StoreAccess::Point { .. }))
                .count() as u64,
            indexed_range_lookups: accesses
                .iter()
                .filter(|access| matches!(access, StoreAccess::Range { .. }))
                .count() as u64,
            documents_read,
            bytes_read: accesses.iter().map(StoreAccess::bytes_read).sum(),
            canonical_bytes_decoded: 0,
            records_decoded: documents_read,
            immutable_nodes_read: 0,
            immutable_nodes_written: 0,
            hashes_computed: 0,
            documents_written: 0,
            documents_deleted: 0,
        }
    }
}

#[derive(Clone)]
struct BaseCandidate {
    source: StoreBaseSource,
    row_id: String,
    prefix: StorePrefix,
}

// Keeping the complete selection sequence together makes this independent
// fixture subject straightforward to audit against the registered algorithm.
#[allow(clippy::too_many_lines)]
pub fn execute_store_case(
    case: &StoreCase,
    mutant: Option<StoreMutant>,
) -> Result<StoreTrace, DecodeError> {
    let request = &case.request;
    let mut accesses = Vec::new();

    let mut latest = case
        .initial_rows
        .feed_entries
        .iter()
        .filter(|row| row.lineage == request.lineage && row.epoch == request.epoch)
        .collect::<Vec<_>>();
    latest.sort_by_key(|row| Reverse(row.committed_at.value()));
    latest.truncate(1);
    accesses.push(range_access(
        StorePurpose::LatestFeed,
        StoreTable::FeedEntries,
        StoreIndex::CommittedAt,
        StoreScope {
            lineage: Some(request.lineage.clone()),
            epoch: Some(request.epoch.clone()),
        },
        None,
        None,
        StoreOrder::Desc,
        1,
        &latest,
        |row| &row.id,
    )?);

    let mut checkpoints = case
        .initial_rows
        .checkpoints
        .iter()
        .filter(|row| row.lineage == request.lineage && row.epoch == request.epoch)
        .collect::<Vec<_>>();
    checkpoints.sort_by(|left, right| {
        right
            .prefix
            .through_commit_ts
            .as_ref()
            .map(CanonicalI64::value)
            .cmp(
                &left
                    .prefix
                    .through_commit_ts
                    .as_ref()
                    .map(CanonicalI64::value),
            )
    });
    checkpoints.truncate(1);
    accesses.push(range_access(
        StorePurpose::CheckpointBase,
        StoreTable::Checkpoints,
        StoreIndex::Through,
        StoreScope {
            lineage: Some(request.lineage.clone()),
            epoch: Some(request.epoch.clone()),
        },
        None,
        None,
        StoreOrder::Desc,
        1,
        &checkpoints,
        |row| &row.id,
    )?);

    let mut replicas = case
        .initial_rows
        .confirmed_replicas
        .iter()
        .filter(|row| row.confirmed.is_some())
        .collect::<Vec<_>>();
    replicas.sort_by(|left, right| {
        right
            .confirmed
            .as_ref()
            .and_then(|prefix| prefix.through_commit_ts.as_ref())
            .map(CanonicalI64::value)
            .cmp(
                &left
                    .confirmed
                    .as_ref()
                    .and_then(|prefix| prefix.through_commit_ts.as_ref())
                    .map(CanonicalI64::value),
            )
    });
    let all_replica = mutant == Some(StoreMutant::AllReplica);
    if !all_replica {
        replicas.retain(|row| row.lineage == request.lineage && row.epoch == request.epoch);
        replicas.truncate(1);
    }
    accesses.push(range_access(
        StorePurpose::ConfirmedReplicaBase,
        StoreTable::ConfirmedReplicas,
        StoreIndex::ConfirmedThrough,
        StoreScope {
            lineage: (!all_replica).then(|| request.lineage.clone()),
            epoch: (!all_replica).then(|| request.epoch.clone()),
        },
        None,
        None,
        StoreOrder::Desc,
        if all_replica {
            case.initial_rows.confirmed_replicas.len() + 1
        } else {
            1
        },
        &replicas,
        |row| &row.id,
    )?);

    let checkpoint = checkpoints.first().map(|row| BaseCandidate {
        source: StoreBaseSource::Checkpoint,
        row_id: row.id.clone(),
        prefix: row.prefix.clone(),
    });
    let replica = replicas
        .iter()
        .find(|row| row.lineage == request.lineage && row.epoch == request.epoch)
        .and_then(|row| {
            row.confirmed.as_ref().map(|prefix| BaseCandidate {
                source: StoreBaseSource::ConfirmedReplica,
                row_id: row.id.clone(),
                prefix: prefix.clone(),
            })
        });
    let base = match select_base(&request.genesis, checkpoint, replica) {
        Ok(base) => base,
        Err(message) => {
            let meters = StoreMeters::from_accesses(&accesses);
            return Ok(StoreTrace {
                result: StoreResult::InvariantError { message },
                accesses,
                meters,
            });
        }
    };

    let base_through = base
        .prefix
        .through_commit_ts
        .as_ref()
        .map(CanonicalI64::value);
    let latest_through = latest.first().map(|row| row.committed_at.value());
    let upper = match (latest_through, base_through) {
        (None, None) => None,
        (Some(value), None) | (None, Some(value)) => Some(value),
        (Some(left), Some(right)) => Some(left.max(right)),
    };
    let Some(upper) = upper else {
        let meters = StoreMeters::from_accesses(&accesses);
        return Ok(StoreTrace {
            result: StoreResult::Current {
                upper_commit_ts: None,
                base: base.clone(),
                materialized: StoreMaterialized {
                    base: base.prefix.clone(),
                    suffix: Vec::new(),
                },
            },
            accesses,
            meters,
        });
    };

    if mutant == Some(StoreMutant::SharedHead) {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Head<'a> {
            id: String,
            lineage: &'a str,
            epoch: &'a CanonicalU64,
            upper_commit_ts: CanonicalI64,
        }
        let head = Head {
            id: format!("field-head:{}", request.lineage),
            lineage: &request.lineage,
            epoch: &request.epoch,
            upper_commit_ts: canonical_i64(upper),
        };
        accesses.push(StoreAccess::Point {
            table: StoreTable::FieldHeads,
            key: request.lineage.clone(),
            result: StorePointResult::Hit,
            returned_ids: vec![head.id.clone()],
            documents_read: 1,
            bytes_read: encoded_bytes(&head)?,
        });
    }

    let mut matching_feed = case
        .initial_rows
        .feed_entries
        .iter()
        .filter(|row| row.lineage == request.lineage && row.epoch == request.epoch)
        .collect::<Vec<_>>();
    matching_feed.sort_by_key(|row| row.committed_at.value());
    let all_history = mutant == Some(StoreMutant::AllHistory);
    let feed_rows = if all_history {
        matching_feed.clone()
    } else {
        matching_feed
            .iter()
            .copied()
            .filter(|row| {
                base_through.is_none_or(|base_cut| row.committed_at.value() > base_cut)
                    && row.committed_at.value() <= upper
            })
            .take(request.suffix_bound + 1)
            .collect::<Vec<_>>()
    };
    accesses.push(range_access(
        StorePurpose::Suffix,
        StoreTable::FeedEntries,
        StoreIndex::CommittedAt,
        StoreScope {
            lineage: Some(request.lineage.clone()),
            epoch: Some(request.epoch.clone()),
        },
        if all_history {
            None
        } else {
            base_through.map(canonical_i64)
        },
        if all_history {
            None
        } else {
            Some(canonical_i64(upper))
        },
        StoreOrder::Asc,
        if all_history {
            matching_feed.len() + 1
        } else {
            request.suffix_bound + 1
        },
        &feed_rows,
        |row| &row.id,
    )?);
    let suffix = feed_rows
        .into_iter()
        .filter(|row| {
            base_through.is_none_or(|base_cut| row.committed_at.value() > base_cut)
                && row.committed_at.value() <= upper
        })
        .cloned()
        .collect::<Vec<_>>();
    let meters = StoreMeters::from_accesses(&accesses);
    let result = if suffix.len() > request.suffix_bound {
        StoreResult::CatchUp {
            upper_commit_ts: canonical_i64(upper),
            base,
        }
    } else {
        StoreResult::Current {
            upper_commit_ts: Some(canonical_i64(upper)),
            materialized: StoreMaterialized {
                base: base.prefix.clone(),
                suffix,
            },
            base,
        }
    };
    Ok(StoreTrace {
        result,
        accesses,
        meters,
    })
}

fn select_base(
    genesis: &StorePrefix,
    checkpoint: Option<BaseCandidate>,
    replica: Option<BaseCandidate>,
) -> Result<StoreBase, String> {
    match (checkpoint, replica) {
        (None, None) => Ok(StoreBase {
            source: StoreBaseSource::Genesis,
            row_id: None,
            prefix: genesis.clone(),
        }),
        (Some(candidate), None) | (None, Some(candidate)) => Ok(StoreBase {
            source: candidate.source,
            row_id: Some(candidate.row_id),
            prefix: candidate.prefix,
        }),
        (Some(checkpoint), Some(replica)) => {
            let checkpoint_cut = checkpoint
                .prefix
                .through_commit_ts
                .as_ref()
                .map_or(-1, CanonicalI64::value);
            let replica_cut = replica
                .prefix
                .through_commit_ts
                .as_ref()
                .map_or(-1, CanonicalI64::value);
            match checkpoint_cut.cmp(&replica_cut) {
                Ordering::Greater => select_base(genesis, Some(checkpoint), None),
                Ordering::Less => select_base(genesis, None, Some(replica)),
                Ordering::Equal if checkpoint.prefix == replica.prefix => {
                    select_base(genesis, Some(checkpoint), None)
                }
                Ordering::Equal => Err(format!(
                    "equal cut {checkpoint_cut} has mismatched checkpoint and confirmed-replica prefixes"
                )),
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn range_access<T, F>(
    purpose: StorePurpose,
    table: StoreTable,
    index: StoreIndex,
    scope: StoreScope,
    lower_exclusive: Option<CanonicalI64>,
    upper_inclusive: Option<CanonicalI64>,
    order: StoreOrder,
    take: usize,
    rows: &[&T],
    id: F,
) -> Result<StoreAccess, DecodeError>
where
    T: Serialize,
    F: Fn(&T) -> &String,
{
    let documents_read =
        u64::try_from(rows.len()).map_err(|_| DecodeError::new("documents read exceeds u64"))?;
    let bytes_read = rows.iter().try_fold(0_u64, |total, row| {
        encoded_bytes(*row).and_then(|bytes| {
            total
                .checked_add(bytes)
                .ok_or_else(|| DecodeError::new("bytes read exceeds u64"))
        })
    })?;
    Ok(StoreAccess::Range {
        purpose,
        table,
        index,
        scope,
        lower_exclusive,
        upper_inclusive,
        order,
        take,
        returned_ids: rows.iter().map(|row| id(*row).clone()).collect(),
        documents_read,
        bytes_read,
    })
}

fn encoded_bytes(value: &impl Serialize) -> Result<u64, DecodeError> {
    let bytes = serde_json::to_vec(value)
        .map_err(|error| DecodeError::new(format!("store row encode: {error}")))?;
    u64::try_from(bytes.len()).map_err(|_| DecodeError::new("encoded row exceeds u64 bytes"))
}

pub fn derive_store_trace_encoding(
    trace: &StoreTrace,
) -> Result<(Vec<u8>, DigestHex), DecodeError> {
    let result = canonical_json_digest(&trace.result)?;
    let accesses = canonical_json_digest(&trace.accesses)?;
    let meters = canonical_json_digest(&trace.meters)?;
    let mut bytes = Vec::with_capacity(26 + 96);
    bytes.extend_from_slice(b"convex-crdt/hosted-store-trace/v1\0");
    bytes.extend_from_slice(&result);
    bytes.extend_from_slice(&accesses);
    bytes.extend_from_slice(&meters);
    let hash = DigestHex(sha256(&[&bytes]));
    Ok((bytes, hash))
}

fn canonical_json_digest(value: &impl Serialize) -> Result<[u8; 32], DecodeError> {
    let value = serde_json::to_value(value)
        .map_err(|error| DecodeError::new(format!("canonical trace value: {error}")))?;
    let mut bytes = Vec::new();
    write_canonical_json(&value, &mut bytes)?;
    Ok(sha256(&[&bytes]))
}

fn write_canonical_json(
    value: &serde_json::Value,
    output: &mut Vec<u8>,
) -> Result<(), DecodeError> {
    match value {
        serde_json::Value::Null => output.extend_from_slice(b"null"),
        serde_json::Value::Bool(true) => output.extend_from_slice(b"true"),
        serde_json::Value::Bool(false) => output.extend_from_slice(b"false"),
        serde_json::Value::Number(number) => {
            output.extend_from_slice(number.to_string().as_bytes());
        }
        serde_json::Value::String(text) => output.extend_from_slice(
            serde_json::to_string(text)
                .map_err(|error| DecodeError::new(format!("canonical trace string: {error}")))?
                .as_bytes(),
        ),
        serde_json::Value::Array(values) => {
            output.push(b'[');
            for (index, item) in values.iter().enumerate() {
                if index != 0 {
                    output.push(b',');
                }
                write_canonical_json(item, output)?;
            }
            output.push(b']');
        }
        serde_json::Value::Object(values) => {
            output.push(b'{');
            let mut entries = values.iter().collect::<Vec<_>>();
            entries.sort_unstable_by_key(|(key, _)| *key);
            for (index, (key, item)) in entries.into_iter().enumerate() {
                if index != 0 {
                    output.push(b',');
                }
                output.extend_from_slice(
                    serde_json::to_string(key)
                        .map_err(|error| DecodeError::new(format!("canonical trace key: {error}")))?
                        .as_bytes(),
                );
                output.push(b':');
                write_canonical_json(item, output)?;
            }
            output.push(b'}');
        }
    }
    Ok(())
}

fn canonical_i64(value: i64) -> CanonicalI64 {
    CanonicalI64 {
        text: value.to_string(),
        value,
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeCase {
    pub name: String,
    pub operations: Vec<NodeOperation>,
    pub expected: NodeExpected,
    pub mutants: Vec<NodeMutantExpectation>,
}

impl NodeCase {
    fn validate(&self) -> Result<(), DecodeError> {
        for access in &self.expected.accesses {
            access.validate()?;
        }
        let trace = self.expected.trace();
        let (trace_bytes, trace_hash) = derive_node_trace_encoding(&trace)?;
        if trace_bytes != self.expected.trace_hex.0 || trace_hash != self.expected.trace_hash {
            return Err(DecodeError::new(
                "node expected trace commitment does not encode the expected trace",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeExpected {
    pub operations: Vec<LogicalTrace>,
    pub accesses: Vec<NodeAccess>,
    pub meters: NodeMeters,
    pub final_nodes: Vec<String>,
    pub trace_hex: CanonicalHex,
    pub trace_hash: DigestHex,
}

impl NodeExpected {
    pub fn trace(&self) -> NodeTrace {
        NodeTrace {
            operations: self.operations.clone(),
            accesses: self.accesses.clone(),
            meters: self.meters,
            final_nodes: self.final_nodes.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum NodeMutant {
    UniqueIndex,
    ScanPastCorrupt,
    DeleteLast,
    DoubleDelete,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeMutantExpectation {
    pub mode: NodeMutant,
    pub trace_hash: DigestHex,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogicalTrace {
    pub operation: String,
    pub outcome: String,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub facts: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeAccess {
    pub kind: NodeAccessKind,
    pub purpose: NodeAccessPurpose,
    pub index: NodeAccessIndex,
    pub unique: bool,
    pub take: usize,
    pub returned_ids: Vec<String>,
    pub documents_read: u64,
}

impl NodeAccess {
    fn validate(&self) -> Result<(), DecodeError> {
        let point = self.kind == NodeAccessKind::Point;
        if point != (self.purpose == NodeAccessPurpose::PhysicalHint)
            || point != (self.index == NodeAccessIndex::ById)
        {
            return Err(DecodeError::new("inconsistent node access kind"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeAccessKind {
    Point,
    Range,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeAccessPurpose {
    PhysicalHint,
    CompleteNodeRef,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum NodeAccessIndex {
    #[serde(rename = "by_id")]
    ById,
    #[serde(rename = "by_family_codec_length_hash")]
    ByFamilyCodecLengthHash,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeMeters {
    pub point_lookups: u64,
    pub indexed_range_lookups: u64,
    pub documents_read: u64,
    pub nodes_written: u64,
    pub nodes_deleted: u64,
    pub checkpoints_deleted: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeTrace {
    pub operations: Vec<LogicalTrace>,
    pub accesses: Vec<NodeAccess>,
    pub meters: NodeMeters,
    pub final_nodes: Vec<String>,
}

#[derive(Clone)]
struct PhysicalNode {
    id: String,
    node_ref: NodeRef,
    bytes: Vec<u8>,
    created: u64,
    version: u64,
}

#[derive(Clone)]
struct RootRecord {
    name: String,
    node_ref: NodeRef,
    hint: Option<String>,
}

struct StagedNode {
    id: String,
    node_ref: NodeRef,
    bytes: Vec<u8>,
}

struct Push {
    tx: String,
    exact_retry: bool,
    checkpoint_superseded: bool,
    reads: Vec<(String, u64)>,
    staged: Vec<StagedNode>,
}

struct NativeNodeSubject<'a> {
    case: &'a NodeCase,
    mutant: Option<NodeMutant>,
    traces: Vec<LogicalTrace>,
    accesses: Vec<NodeAccess>,
    nodes: Vec<PhysicalNode>,
    roots: Vec<RootRecord>,
    pushes: Vec<Push>,
    clock: u64,
}

impl<'a> NativeNodeSubject<'a> {
    fn new(case: &'a NodeCase, mutant: Option<NodeMutant>) -> Self {
        Self {
            case,
            mutant,
            traces: Vec::new(),
            accesses: Vec::new(),
            nodes: Vec::new(),
            roots: Vec::new(),
            pushes: Vec::new(),
            clock: 0,
        }
    }

    fn run(mut self) -> Result<NodeTrace, DecodeError> {
        for operation in &self.case.operations {
            self.execute(operation)?;
        }
        Ok(self.acceptance_trace())
    }

    #[allow(clippy::too_many_lines)]
    fn execute(&mut self, operation: &NodeOperation) -> Result<(), DecodeError> {
        match operation {
            NodeOperation::BeginPush {
                tx,
                exact_retry,
                checkpoint_superseded,
            } => {
                self.pushes.push(Push {
                    tx: tx.clone(),
                    exact_retry: *exact_retry,
                    checkpoint_superseded: *checkpoint_superseded,
                    reads: Vec::new(),
                    staged: Vec::new(),
                });
                self.trace(
                    "beginPush",
                    "started",
                    Vec::new(),
                    Vec::new(),
                    object([("tx", tx)]),
                );
            }
            NodeOperation::CreateNode {
                tx,
                id,
                family,
                codec,
                bytes_hex,
            } => {
                let node_ref = derive_node_ref(*family, *codec, &bytes_hex.0)?;
                let push = self.push_mut(tx)?;
                if push.exact_retry {
                    return Err(DecodeError::new("exact retry cannot create native nodes"));
                }
                push.staged.push(StagedNode {
                    id: id.clone(),
                    node_ref,
                    bytes: bytes_hex.0.clone(),
                });
                self.trace(
                    "createNode",
                    "staged",
                    Vec::new(),
                    Vec::new(),
                    object([("id", id)]),
                );
            }
            NodeOperation::ReadNode { tx, id } => {
                let version = self
                    .node(id)
                    .ok_or_else(|| DecodeError::new(format!("missing physical node {id}")))?
                    .version;
                let push = self.push_mut(tx)?;
                if let Some(read) = push.reads.iter_mut().find(|(read_id, _)| read_id == id) {
                    read.1 = version;
                } else {
                    push.reads.push((id.clone(), version));
                }
                self.trace(
                    "readNode",
                    "read",
                    vec![format!("node:{id}")],
                    Vec::new(),
                    serde_json::Map::new(),
                );
            }
            NodeOperation::CommitPush { tx } => self.commit_push(tx)?,
            NodeOperation::PublishRoot { root, node, hint } => {
                let node_ref = self
                    .node(node)
                    .ok_or_else(|| DecodeError::new(format!("missing physical node {node}")))?
                    .node_ref
                    .clone();
                if let Some(record) = self.roots.iter_mut().find(|record| record.name == *root) {
                    record.node_ref.clone_from(&node_ref);
                    record.hint.clone_from(hint);
                } else {
                    self.roots.push(RootRecord {
                        name: root.clone(),
                        node_ref: node_ref.clone(),
                        hint: hint.clone(),
                    });
                }
                self.trace(
                    "publishRoot",
                    "published",
                    vec![format!("node:{node}")],
                    vec![format!("root:{root}")],
                    json_object(&serde_json::json!({ "ref": node_ref, "hint": hint }))?,
                );
            }
            NodeOperation::ReadRoot { root } => self.read_root(root)?,
            NodeOperation::CorruptPhysical { id, bytes_hex } => {
                let node = self
                    .node_mut(id)
                    .ok_or_else(|| DecodeError::new(format!("missing physical node {id}")))?;
                node.bytes.clone_from(&bytes_hex.0);
                node.version = node
                    .version
                    .checked_add(1)
                    .ok_or_else(|| DecodeError::new("physical node version overflow"))?;
                self.trace(
                    "corruptPhysical",
                    "corrupted",
                    vec![format!("node:{id}")],
                    vec![format!("node:{id}")],
                    serde_json::Map::new(),
                );
            }
        }
        Ok(())
    }

    fn push_mut(&mut self, tx: &str) -> Result<&mut Push, DecodeError> {
        self.pushes
            .iter_mut()
            .find(|push| push.tx == tx)
            .ok_or_else(|| DecodeError::new(format!("unknown push {tx}")))
    }

    fn node(&self, id: &str) -> Option<&PhysicalNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    fn node_mut(&mut self, id: &str) -> Option<&mut PhysicalNode> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    #[allow(clippy::too_many_lines)]
    fn commit_push(&mut self, tx: &str) -> Result<(), DecodeError> {
        let position = self
            .pushes
            .iter()
            .position(|push| push.tx == tx)
            .ok_or_else(|| DecodeError::new(format!("unknown push {tx}")))?;
        let push = self.pushes.remove(position);
        if push.exact_retry {
            self.trace(
                "commitPush",
                "exactRetry",
                Vec::new(),
                Vec::new(),
                object([("tx", tx)]),
            );
            return Ok(());
        }
        let stale = push
            .reads
            .iter()
            .any(|(id, version)| self.node(id).map(|node| node.version) != Some(*version));
        let reads = push
            .reads
            .iter()
            .map(|(id, _)| format!("node:{id}"))
            .collect::<Vec<_>>();
        if stale {
            self.trace(
                "commitPush",
                "occRetry",
                reads,
                Vec::new(),
                object([("tx", tx)]),
            );
            return Ok(());
        }

        let mut writes = Vec::new();
        for staged in push.staged {
            if self.node(&staged.id).is_some() {
                return Err(DecodeError::new(format!(
                    "duplicate physical id {}",
                    staged.id
                )));
            }
            self.clock = self
                .clock
                .checked_add(1)
                .ok_or_else(|| DecodeError::new("physical creation clock overflow"))?;
            writes.push(format!("node:{}", staged.id));
            self.nodes.push(PhysicalNode {
                id: staged.id,
                node_ref: staged.node_ref,
                bytes: staged.bytes,
                created: self.clock,
                version: 1,
            });
        }
        if push.checkpoint_superseded {
            writes.push("checkpoint:superseded".to_owned());
            self.trace(
                "commitPush",
                "checkpointFold",
                reads,
                writes,
                object([("tx", tx)]),
            );
            return Ok(());
        }

        let observed = push
            .reads
            .iter()
            .filter_map(|(id, _)| self.node(id).cloned())
            .collect::<Vec<_>>();
        let mut groups: Vec<Vec<PhysicalNode>> = Vec::new();
        for node in &observed {
            let verified = derive_node_ref(node.node_ref.family, node.node_ref.codec, &node.bytes)?;
            if node.node_ref != verified {
                return Err(DecodeError::new("node bytes violate their NodeRef"));
            }
            if let Some(group) = groups
                .iter_mut()
                .find(|group| group[0].node_ref == node.node_ref)
            {
                group.push(node.clone());
            } else {
                groups.push(vec![node.clone()]);
            }
        }
        let duplicates = groups.into_iter().find(|group| group.len() >= 2);
        let mut deleted = Vec::new();
        if let Some(mut duplicates) = duplicates {
            if duplicates
                .iter()
                .skip(1)
                .any(|node| node.bytes != duplicates[0].bytes)
            {
                return Err(DecodeError::new(
                    "equal NodeRef rows carry unequal canonical bytes",
                ));
            }
            duplicates.sort_by_key(|node| node.created);
            let candidates = if self.mutant == Some(NodeMutant::DoubleDelete) {
                &duplicates[1..]
            } else {
                &duplicates[duplicates.len() - 1..]
            };
            for candidate in candidates {
                if duplicates.len() - deleted.len() <= 1 {
                    break;
                }
                self.nodes.retain(|node| node.id != candidate.id);
                deleted.push(candidate.id.clone());
                writes.push(format!("deleteNode:{}", candidate.id));
            }
            for survivor in duplicates.iter().filter(|node| !deleted.contains(&node.id)) {
                let node = self
                    .node_mut(&survivor.id)
                    .ok_or_else(|| DecodeError::new("duplicate survivor disappeared"))?;
                node.version = node
                    .version
                    .checked_add(1)
                    .ok_or_else(|| DecodeError::new("physical node version overflow"))?;
            }
        } else if self.mutant == Some(NodeMutant::DeleteLast) && observed.len() == 1 {
            let candidate = &observed[0];
            self.nodes.retain(|node| node.id != candidate.id);
            deleted.push(candidate.id.clone());
            writes.push(format!("deleteNode:{}", candidate.id));
        }
        let outcome = if deleted.is_empty() {
            "committed"
        } else {
            "nodeFold"
        };
        let deleted_fact = if deleted.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::to_value(&deleted)
                .map_err(|error| DecodeError::new(format!("deleted node facts: {error}")))?
        };
        self.trace(
            "commitPush",
            outcome,
            reads,
            writes,
            json_object(&serde_json::json!({ "tx": tx, "deleted": deleted_fact }))?,
        );
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn read_root(&mut self, name: &str) -> Result<(), DecodeError> {
        let root = self
            .roots
            .iter()
            .find(|root| root.name == name)
            .cloned()
            .ok_or_else(|| DecodeError::new(format!("unknown root {name}")))?;
        if let Some(hint) = &root.hint {
            let hinted = self.node(hint).cloned();
            self.accesses.push(NodeAccess {
                kind: NodeAccessKind::Point,
                purpose: NodeAccessPurpose::PhysicalHint,
                index: NodeAccessIndex::ById,
                unique: true,
                take: 1,
                returned_ids: hinted.iter().map(|node| node.id.clone()).collect(),
                documents_read: u64::from(hinted.is_some()),
            });
            if let Some(hinted) = hinted {
                let verified =
                    derive_node_ref(hinted.node_ref.family, hinted.node_ref.codec, &hinted.bytes)?;
                if hinted.node_ref != verified {
                    self.trace(
                        "readRoot",
                        "invariantFailure",
                        vec![format!("node:{hint}")],
                        Vec::new(),
                        object([("root", name)]),
                    );
                    return Ok(());
                }
                if hinted.node_ref == root.node_ref {
                    self.trace(
                        "readRoot",
                        "hint",
                        vec![format!("node:{hint}")],
                        Vec::new(),
                        json_object(&serde_json::json!({
                            "root": name,
                            "physical": hinted.id,
                            "ref": root.node_ref,
                        }))?,
                    );
                    return Ok(());
                }
            }
        }

        let candidates = self
            .nodes
            .iter()
            .filter(|node| node.node_ref == root.node_ref)
            .cloned()
            .collect::<Vec<_>>();
        let index_read = format!(
            "nodeRef:{}:{}:{}:{}",
            root.node_ref.family.wire_name(),
            root.node_ref.codec,
            root.node_ref.canonical_length,
            root.node_ref.root_hash.to_hex()
        );
        let mut inspected = Vec::new();
        let mut candidate = None;
        for current in candidates {
            inspected.push(current.clone());
            candidate = Some(current.clone());
            let verified = derive_node_ref(
                current.node_ref.family,
                current.node_ref.codec,
                &current.bytes,
            )?;
            if self.mutant != Some(NodeMutant::ScanPastCorrupt) || current.node_ref == verified {
                break;
            }
        }
        self.accesses.push(NodeAccess {
            kind: NodeAccessKind::Range,
            purpose: NodeAccessPurpose::CompleteNodeRef,
            index: NodeAccessIndex::ByFamilyCodecLengthHash,
            unique: self.mutant == Some(NodeMutant::UniqueIndex),
            take: if self.mutant == Some(NodeMutant::ScanPastCorrupt) {
                candidates_len_at_least_one(&inspected, &self.nodes, &root.node_ref)
            } else {
                1
            },
            returned_ids: inspected.iter().map(|node| node.id.clone()).collect(),
            documents_read: u64::try_from(inspected.len())
                .map_err(|_| DecodeError::new("node documents read exceeds u64"))?,
        });
        if let Some(candidate) = candidate {
            let verified = derive_node_ref(
                candidate.node_ref.family,
                candidate.node_ref.codec,
                &candidate.bytes,
            )?;
            if candidate.node_ref != verified {
                self.trace(
                    "readRoot",
                    "invariantFailure",
                    vec![index_read],
                    Vec::new(),
                    object([("root", name)]),
                );
                return Ok(());
            }
            self.trace(
                "readRoot",
                "fallback",
                vec![index_read],
                Vec::new(),
                json_object(&serde_json::json!({
                    "root": name,
                    "physical": candidate.id,
                    "ref": root.node_ref,
                }))?,
            );
        } else {
            self.trace(
                "readRoot",
                "missing",
                vec![index_read],
                Vec::new(),
                object([("root", name)]),
            );
        }
        Ok(())
    }

    fn acceptance_trace(self) -> NodeTrace {
        let writes = self
            .traces
            .iter()
            .flat_map(|trace| &trace.writes)
            .collect::<Vec<_>>();
        let nodes_written = writes
            .iter()
            .filter(|write| write.starts_with("node:"))
            .count() as u64;
        let nodes_deleted = writes
            .iter()
            .filter(|write| write.starts_with("deleteNode:"))
            .count() as u64;
        let checkpoints_deleted = writes
            .iter()
            .filter(|write| write.as_str() == "checkpoint:superseded")
            .count() as u64;
        let mut final_nodes = self
            .nodes
            .iter()
            .map(|node| node.id.clone())
            .collect::<Vec<_>>();
        final_nodes.sort();
        NodeTrace {
            operations: self.traces,
            meters: NodeMeters {
                point_lookups: self
                    .accesses
                    .iter()
                    .filter(|access| access.kind == NodeAccessKind::Point)
                    .count() as u64,
                indexed_range_lookups: self
                    .accesses
                    .iter()
                    .filter(|access| access.kind == NodeAccessKind::Range)
                    .count() as u64,
                documents_read: self
                    .accesses
                    .iter()
                    .map(|access| access.documents_read)
                    .sum(),
                nodes_written,
                nodes_deleted,
                checkpoints_deleted,
            },
            accesses: self.accesses,
            final_nodes,
        }
    }

    fn trace(
        &mut self,
        operation: &str,
        outcome: &str,
        reads: Vec<String>,
        writes: Vec<String>,
        facts: serde_json::Map<String, serde_json::Value>,
    ) {
        self.traces.push(LogicalTrace {
            operation: operation.to_owned(),
            outcome: outcome.to_owned(),
            reads,
            writes,
            facts,
        });
    }
}

pub fn execute_node_case(
    case: &NodeCase,
    mutant: Option<NodeMutant>,
) -> Result<NodeTrace, DecodeError> {
    NativeNodeSubject::new(case, mutant).run()
}

pub fn derive_node_trace_encoding(trace: &NodeTrace) -> Result<(Vec<u8>, DigestHex), DecodeError> {
    let operations = canonical_json_digest(&trace.operations)?;
    let accesses = canonical_json_digest(&trace.accesses)?;
    let meters = canonical_json_digest(&trace.meters)?;
    let final_nodes = canonical_json_digest(&trace.final_nodes)?;
    let mut bytes = Vec::with_capacity(37 + 128);
    bytes.extend_from_slice(b"convex-crdt/hosted-node-trace/v1\0");
    bytes.extend_from_slice(&operations);
    bytes.extend_from_slice(&accesses);
    bytes.extend_from_slice(&meters);
    bytes.extend_from_slice(&final_nodes);
    let hash = DigestHex(sha256(&[&bytes]));
    Ok((bytes, hash))
}

fn object<const N: usize>(
    entries: [(&str, &str); N],
) -> serde_json::Map<String, serde_json::Value> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_owned(), serde_json::Value::String(value.to_owned())))
        .collect()
}

fn json_object(
    value: &serde_json::Value,
) -> Result<serde_json::Map<String, serde_json::Value>, DecodeError> {
    value
        .as_object()
        .cloned()
        .ok_or_else(|| DecodeError::new("logical trace facts must be an object"))
}

fn candidates_len_at_least_one(
    inspected: &[PhysicalNode],
    nodes: &[PhysicalNode],
    node_ref: &NodeRef,
) -> usize {
    nodes
        .iter()
        .filter(|node| node.node_ref == *node_ref)
        .count()
        .max(inspected.len())
        .max(1)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum FeedOperation {
    BeginAdmission {
        tx: String,
        replica: String,
        actor: String,
        bundle: String,
        members: Vec<FeedMember>,
    },
    CommitAdmission {
        tx: String,
    },
    AbortAdmission {
        tx: String,
    },
    Pull {
        replica: String,
        limit: usize,
        page: String,
    },
    Receipt {
        replica: String,
        page: String,
        tamper: ReceiptTamper,
    },
    DropPage {
        page: String,
    },
    Reopen {
        replica: String,
    },
    Checkpoint {
        replica: String,
        checkpoint: String,
    },
    ResumeFromContext {
        replica: String,
        group: String,
    },
    HostedRead {
        bound: usize,
        read: String,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedMember {
    pub id: String,
    pub disposition: InputDisposition,
    pub effect: Effect,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum InputDisposition {
    Applied,
    IdentityConflict,
    StaleEpoch,
    LimitExceeded,
    DependencyCycle,
    DependencyRejected,
    DependencyExcluded,
    InvalidGroup,
    BundleRejected,
    Duplicate,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Effect {
    Value,
    None,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ReceiptTamper {
    None,
    SkipFirst,
    Reorder,
    Count,
    Digest,
    Capsule,
    DropCapsule,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum NodeOperation {
    BeginPush {
        tx: String,
        exact_retry: bool,
        checkpoint_superseded: bool,
    },
    CreateNode {
        tx: String,
        id: String,
        family: NodeFamily,
        codec: u16,
        bytes_hex: CanonicalHex,
    },
    ReadNode {
        tx: String,
        id: String,
    },
    CommitPush {
        tx: String,
    },
    PublishRoot {
        root: String,
        node: String,
        hint: Option<String>,
    },
    ReadRoot {
        root: String,
    },
    CorruptPhysical {
        id: String,
        bytes_hex: CanonicalHex,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeFamily {
    Clock,
    State,
    Directory,
    Settlement,
    Visibility,
    Capsule,
    Container,
    Register,
    Count,
    Set,
    Map,
    Sequence,
    Text,
    Tree,
    Value,
}

impl NodeFamily {
    pub const ALL: [Self; 15] = [
        Self::Clock,
        Self::State,
        Self::Directory,
        Self::Settlement,
        Self::Visibility,
        Self::Capsule,
        Self::Container,
        Self::Register,
        Self::Count,
        Self::Set,
        Self::Map,
        Self::Sequence,
        Self::Text,
        Self::Tree,
        Self::Value,
    ];

    pub const fn tag(self) -> u8 {
        match self {
            Self::Clock => 0,
            Self::State => 1,
            Self::Directory => 2,
            Self::Settlement => 3,
            Self::Visibility => 4,
            Self::Capsule => 5,
            Self::Container => 6,
            Self::Register => 7,
            Self::Count => 8,
            Self::Set => 9,
            Self::Map => 10,
            Self::Sequence => 11,
            Self::Text => 12,
            Self::Tree => 13,
            Self::Value => 14,
        }
    }

    const fn wire_name(self) -> &'static str {
        match self {
            Self::Clock => "clock",
            Self::State => "state",
            Self::Directory => "directory",
            Self::Settlement => "settlement",
            Self::Visibility => "visibility",
            Self::Capsule => "capsule",
            Self::Container => "container",
            Self::Register => "register",
            Self::Count => "count",
            Self::Set => "set",
            Self::Map => "map",
            Self::Sequence => "sequence",
            Self::Text => "text",
            Self::Tree => "tree",
            Self::Value => "value",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum TerminalDisposition {
    Applied,
    IdentityConflict,
    StaleEpoch,
    LimitExceeded,
    DependencyCycle,
    DependencyRejected,
    DependencyExcluded,
    InvalidGroup,
    BundleRejected,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum DurableSettlementDisposition {
    Applied,
    StaleEpoch,
    LimitExceeded,
    DependencyRejected,
    DependencyExcluded,
    InvalidGroup,
    BundleRejected,
}

impl DurableSettlementDisposition {
    pub const fn code(self) -> u8 {
        match self {
            Self::Applied => 0,
            Self::StaleEpoch => 1,
            Self::LimitExceeded => 2,
            Self::DependencyRejected => 3,
            Self::DependencyExcluded => 4,
            Self::InvalidGroup => 5,
            Self::BundleRejected => 6,
        }
    }
}

impl TerminalDisposition {
    pub const fn code(self) -> u8 {
        match self {
            Self::Applied => 0,
            Self::IdentityConflict => 1,
            Self::StaleEpoch => 2,
            Self::LimitExceeded => 3,
            Self::DependencyCycle => 4,
            Self::DependencyRejected => 5,
            Self::DependencyExcluded => 6,
            Self::InvalidGroup => 7,
            Self::BundleRejected => 8,
        }
    }
}

impl TryFrom<InputDisposition> for DurableSettlementDisposition {
    type Error = DecodeError;

    fn try_from(value: InputDisposition) -> Result<Self, Self::Error> {
        match value {
            InputDisposition::Applied => Ok(Self::Applied),
            InputDisposition::StaleEpoch => Ok(Self::StaleEpoch),
            InputDisposition::LimitExceeded => Ok(Self::LimitExceeded),
            InputDisposition::DependencyRejected => Ok(Self::DependencyRejected),
            InputDisposition::DependencyExcluded => Ok(Self::DependencyExcluded),
            InputDisposition::InvalidGroup => Ok(Self::InvalidGroup),
            InputDisposition::BundleRejected => Ok(Self::BundleRejected),
            // identityConflict is classified before identity admission and dependencyCycle belongs
            // only to the dependency-array oracle, so neither becomes a durable feed member.
            InputDisposition::IdentityConflict
            | InputDisposition::DependencyCycle
            | InputDisposition::Duplicate => Err(DecodeError::new(
                "disposition has no durable feed settlement byte",
            )),
        }
    }
}

impl TryFrom<InputDisposition> for TerminalDisposition {
    type Error = DecodeError;

    fn try_from(value: InputDisposition) -> Result<Self, Self::Error> {
        match value {
            InputDisposition::Applied => Ok(Self::Applied),
            InputDisposition::IdentityConflict => Ok(Self::IdentityConflict),
            InputDisposition::StaleEpoch => Ok(Self::StaleEpoch),
            InputDisposition::LimitExceeded => Ok(Self::LimitExceeded),
            InputDisposition::DependencyCycle => Ok(Self::DependencyCycle),
            InputDisposition::DependencyRejected => Ok(Self::DependencyRejected),
            InputDisposition::DependencyExcluded => Ok(Self::DependencyExcluded),
            InputDisposition::InvalidGroup => Ok(Self::InvalidGroup),
            InputDisposition::BundleRejected => Ok(Self::BundleRejected),
            InputDisposition::Duplicate => Err(DecodeError::new(
                "duplicate is an input classification and has no terminal byte",
            )),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeRef {
    pub family: NodeFamily,
    pub codec: u16,
    pub canonical_length: u32,
    pub root_hash: DigestHex,
}

impl NodeRef {
    pub fn canonical_bytes(&self) -> [u8; 39] {
        let mut output = [0_u8; 39];
        output[0] = self.family.tag();
        output[1..3].copy_from_slice(&self.codec.to_be_bytes());
        output[3..7].copy_from_slice(&self.canonical_length.to_be_bytes());
        output[7..].copy_from_slice(&self.root_hash.0);
        output
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedPrefix {
    pub lineage: FieldLineage,
    pub epoch: CanonicalU64,
    pub through_commit_ts: Option<CanonicalI64>,
    pub entry_count: CanonicalU64,
    pub prefix_digest: DigestHex,
    pub context_root: ContextRoot,
    pub state_root: NodeRef,
    pub page_directory_root: NodeRef,
    pub order_directory_root: NodeRef,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum FieldLineage {
    Final {
        table: String,
        hosted_row_id: String,
        field: String,
    },
    Provisional {
        digest_hex: DigestHex,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CanonicalU64 {
    text: String,
    value: u64,
}

impl CanonicalU64 {
    pub fn value(&self) -> u64 {
        self.value
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

impl<'de> Deserialize<'de> for CanonicalU64 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        parse_canonical_decimal(&text, "u64").map_err(serde::de::Error::custom)?;
        let value = text.parse::<u64>().map_err(serde::de::Error::custom)?;
        Ok(Self { text, value })
    }
}

impl Serialize for CanonicalU64 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.text)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CanonicalI64 {
    text: String,
    value: i64,
}

impl CanonicalI64 {
    pub fn value(&self) -> i64 {
        self.value
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

impl<'de> Deserialize<'de> for CanonicalI64 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        parse_canonical_decimal(&text, "i64").map_err(serde::de::Error::custom)?;
        let value = text.parse::<i64>().map_err(serde::de::Error::custom)?;
        if value < 0 {
            return Err(serde::de::Error::custom(
                "commit timestamp must be nonnegative",
            ));
        }
        Ok(Self { text, value })
    }
}

impl Serialize for CanonicalI64 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.text)
    }
}

fn parse_canonical_decimal<'a>(text: &'a str, kind: &str) -> Result<&'a str, String> {
    if text.is_empty() {
        return Err(format!("{kind} decimal is empty"));
    }
    if text == "-0"
        || text.starts_with('+')
        || (text.len() > 1 && text.starts_with('0'))
        || text.starts_with("-0")
        || !text
            .bytes()
            .enumerate()
            .all(|(index, byte)| byte.is_ascii_digit() || (index == 0 && byte == b'-'))
    {
        return Err(format!("{kind} decimal {text:?} is not canonical"));
    }
    Ok(text)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CanonicalHex(pub Vec<u8>);

impl<'de> Deserialize<'de> for CanonicalHex {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        decode_hex(&text)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GroupHex(pub [u8; 24]);

impl<'de> Deserialize<'de> for GroupHex {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        let bytes = decode_hex(&text).map_err(serde::de::Error::custom)?;
        let group: [u8; 24] = bytes
            .try_into()
            .map_err(|_| serde::de::Error::custom("group id must contain 24 bytes"))?;
        if group[..16].iter().all(|byte| *byte == 0) {
            return Err(serde::de::Error::custom(
                "group id must contain a nonzero actor",
            ));
        }
        Ok(Self(group))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RefHex(pub [u8; 39]);

impl<'de> Deserialize<'de> for RefHex {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        let bytes = decode_hex(&text).map_err(serde::de::Error::custom)?;
        bytes
            .try_into()
            .map(Self)
            .map_err(|_| serde::de::Error::custom("node reference must contain 39 bytes"))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DigestHex(pub [u8; 32]);

impl<'de> Deserialize<'de> for DigestHex {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        let bytes = decode_hex(&text).map_err(serde::de::Error::custom)?;
        bytes
            .try_into()
            .map(Self)
            .map_err(|_| serde::de::Error::custom("digest must contain 32 bytes"))
    }
}

impl Serialize for DigestHex {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&encode_hex(&self.0))
    }
}

impl DigestHex {
    pub fn to_hex(self) -> String {
        encode_hex(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContextRoot(pub [u8; 32]);

impl<'de> Deserialize<'de> for ContextRoot {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        let digest = text
            .strip_prefix("cc1_")
            .ok_or_else(|| serde::de::Error::custom("context root must start with cc1_"))?;
        let bytes = decode_hex(digest).map_err(serde::de::Error::custom)?;
        bytes
            .try_into()
            .map(Self)
            .map_err(|_| serde::de::Error::custom("context root must contain 32 bytes"))
    }
}

impl ContextRoot {
    pub fn to_text(self) -> String {
        format!("cc1_{}", encode_hex(&self.0))
    }
}

pub struct TerminalMember<'a> {
    pub group_id: &'a [u8; 24],
    pub disposition: DurableSettlementDisposition,
    pub capsule_digest: &'a [u8; 32],
}

pub fn derive_entry_digest(
    lineage: &FieldLineage,
    epoch: u64,
    committed_at: i64,
    outer_owner: &[u8; 32],
    members: &[TerminalMember<'_>],
) -> Result<DigestHex, DecodeError> {
    let canonical = derive_entry_bytes(lineage, epoch, committed_at, outer_owner, members)?;
    Ok(DigestHex(sha256(&[&canonical])))
}

fn derive_entry_bytes(
    lineage: &FieldLineage,
    epoch: u64,
    committed_at: i64,
    outer_owner: &[u8; 32],
    members: &[TerminalMember<'_>],
) -> Result<Vec<u8>, DecodeError> {
    if committed_at < 0 {
        return Err(DecodeError::new("commit timestamp must be nonnegative"));
    }
    let member_count = u16::try_from(members.len())
        .map_err(|_| DecodeError::new("terminal member count exceeds u16"))?;
    let scope = scope_bytes(lineage, epoch)?;
    let mut canonical = Vec::with_capacity(96 + members.len() * 57);
    canonical.extend_from_slice(b"convex-crdt/feed-entry/v1\0");
    canonical.extend_from_slice(&scope);
    canonical.extend_from_slice(&committed_at.to_be_bytes());
    canonical.extend_from_slice(outer_owner);
    canonical.extend_from_slice(&member_count.to_be_bytes());
    for member in members {
        canonical.extend_from_slice(member.group_id);
        canonical.push(member.disposition.code());
        canonical.extend_from_slice(member.capsule_digest);
    }
    Ok(canonical)
}

pub fn derive_prefix_step(previous: DigestHex, entry: DigestHex) -> DigestHex {
    DigestHex(sha256(&[
        b"convex-crdt/feed-prefix/step/v1\0",
        &previous.0,
        &entry.0,
    ]))
}

pub fn derive_genesis_prefix(
    lineage: &FieldLineage,
    epoch: u64,
) -> Result<FeedPrefix, DecodeError> {
    let scope = scope_bytes(lineage, epoch)?;
    let state_scope = lineage_key_bytes(lineage)?;
    let empty_clock = sha256(&[&[0x02, 0x00]]);
    let empty_context = sha256(&[
        &[0x03],
        b"convex-crdt-context/v1",
        &scope,
        &empty_clock,
        &0_u64.to_be_bytes(),
    ]);
    let state = empty_node_ref(
        NodeFamily::State,
        b"convex-crdt/normalized-state-empty/v1\0",
        &state_scope,
    )?;
    let directory = empty_node_ref(
        NodeFamily::Directory,
        b"convex-crdt/page-directory-empty/v1\0",
        &state_scope,
    )?;
    let order_directory = empty_node_ref(
        NodeFamily::Directory,
        b"convex-crdt/order-directory-empty/v1\0",
        &state_scope,
    )?;
    Ok(FeedPrefix {
        lineage: lineage.clone(),
        epoch: CanonicalU64 {
            text: epoch.to_string(),
            value: epoch,
        },
        through_commit_ts: None,
        entry_count: CanonicalU64 {
            text: "0".to_owned(),
            value: 0,
        },
        prefix_digest: DigestHex(sha256(&[b"convex-crdt/feed-prefix/genesis/v1\0", &scope])),
        context_root: ContextRoot(empty_context),
        state_root: state,
        page_directory_root: directory,
        order_directory_root: order_directory,
    })
}

pub fn derive_node_ref(
    family: NodeFamily,
    codec: u16,
    canonical: &[u8],
) -> Result<NodeRef, DecodeError> {
    let canonical_length = u32::try_from(canonical.len())
        .map_err(|_| DecodeError::new("canonical node length exceeds u32"))?;
    let family_tag = [family.tag()];
    Ok(NodeRef {
        family,
        codec,
        canonical_length,
        root_hash: DigestHex(sha256(&[
            b"convex-crdt/node-content/v1\0",
            &family_tag,
            &codec.to_be_bytes(),
            &canonical_length.to_be_bytes(),
            canonical,
        ])),
    })
}

fn empty_node_ref(family: NodeFamily, domain: &[u8], scope: &[u8]) -> Result<NodeRef, DecodeError> {
    let mut canonical = Vec::with_capacity(domain.len() + scope.len());
    canonical.extend_from_slice(domain);
    canonical.extend_from_slice(scope);
    derive_node_ref(family, 1, &canonical)
}

fn scope_bytes(lineage: &FieldLineage, epoch: u64) -> Result<Vec<u8>, DecodeError> {
    let lineage_key = lineage_key_bytes(lineage)?;
    let mut scope = Vec::with_capacity(40);
    scope.extend_from_slice(&lineage_key);
    scope.extend_from_slice(&epoch.to_be_bytes());
    Ok(scope)
}

fn lineage_key_bytes(lineage: &FieldLineage) -> Result<[u8; 32], DecodeError> {
    let mut body = Vec::new();
    let kind = match lineage {
        FieldLineage::Final {
            table,
            hosted_row_id,
            field,
        } => {
            for part in [table, hosted_row_id, field] {
                body.extend_from_slice(
                    &u32::try_from(part.len())
                        .map_err(|_| DecodeError::new("lineage component exceeds u32 bytes"))?
                        .to_be_bytes(),
                );
                body.extend_from_slice(part.as_bytes());
            }
            0
        }
        FieldLineage::Provisional { digest_hex } => {
            body.extend_from_slice(&digest_hex.0);
            1
        }
    };
    Ok(sha256(&[
        b"convex-crdt/field-lineage-key/v1\0",
        &[kind],
        &u32::try_from(body.len())
            .map_err(|_| DecodeError::new("lineage body exceeds u32 bytes"))?
            .to_be_bytes(),
        &body,
    ]))
}

fn validate_lineage(lineage: &str) -> Result<(), DecodeError> {
    if lineage.is_empty() {
        return Err(DecodeError::new("lineage must not be empty"));
    }
    if lineage.len() > usize::try_from(u32::MAX).unwrap() {
        return Err(DecodeError::new("lineage exceeds u32 bytes"));
    }
    Ok(())
}

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update(part);
    }
    digest.finalize().into()
}

fn decode_hex(text: &str) -> Result<Vec<u8>, String> {
    if !text.len().is_multiple_of(2) {
        return Err("hex value has odd length".to_owned());
    }
    text.as_bytes()
        .chunks_exact(2)
        .enumerate()
        .map(|(index, pair)| {
            let high = hex_nibble(pair[0])
                .ok_or_else(|| format!("invalid lowercase hex at byte {index}"))?;
            let low = hex_nibble(pair[1])
                .ok_or_else(|| format!("invalid lowercase hex at byte {index}"))?;
            Ok((high << 4) | low)
        })
        .collect()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(char::from(DIGITS[usize::from(byte >> 4)]));
        encoded.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    encoded
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NativeSchema {
    pub format: String,
    pub status: String,
    pub validators: BTreeMap<String, String>,
    pub storage_validator_projection: BTreeMap<String, String>,
    pub tables: Vec<NativeSchemaTable>,
    pub restore_survival_case: RestoreSurvivalCase,
    pub expected: NativeSchemaExpected,
    pub mutants: Vec<NativeSchemaMutantCase>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeSchemaTable {
    pub name: String,
    pub fields: Vec<(String, String)>,
    pub indexes: Vec<NativeSchemaIndex>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeSchemaIndex {
    pub name: String,
    pub fields: Vec<String>,
    pub unique: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NativeSchemaExpected {
    pub table_count: usize,
    pub index_count: usize,
    pub storage_schema_hash: String,
    pub schema_hash: String,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum NativeSchemaMutant {
    Int64Narrowing,
    UniqueNodeHash,
    CreationTimeWatermark,
    CursorWatermark,
    SourceBodyTable,
    SharedHead,
    MissingTombstone,
    MissingOuterOwner,
    CallerAuthority,
    PhysicalCanonicalRef,
    CrossEpochActorGuard,
    SkippedAdmissionRefinement,
    UncheckedLineageCollision,
    ConflatedGroupLengthCap,
    PhysicalCorrelationHints,
    ContextPublicationStatePins,
    OwnerlessNodeVersions,
    MissingRootPinCut,
    IntermediateMemberVersions,
    MissingRootPinLifecycle,
    CrossLineageRefOwnership,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum NativeRestoreMutant {
    MissingRestoredCheckpoint,
    RevisionDependentSelection,
    SemanticDigestPin,
    MissingReusedRootPin,
    MissingSettlementRootPin,
    DuplicateRootRolePin,
    MissingRetentionCut,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeSchemaMutantCase {
    pub name: NativeSchemaMutant,
    pub expected: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RestoreSurvivalCase {
    pub lineage_key: String,
    pub restored_epoch: String,
    pub field_id: String,
    pub removed_revision_owner_id: String,
    pub revision_fields: Vec<RestoreRevisionField>,
    pub source_roots: RestoreRoots,
    pub checkpoints: Vec<RestoreCheckpoint>,
    pub pins: Vec<RestorePin>,
    pub mutants: Vec<NativeRestoreMutantCase>,
    pub expected: RestoreSurvivalExpected,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RestoreRevisionField {
    pub rev_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeRestoreMutantCase {
    pub name: NativeRestoreMutant,
    pub expected: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RestoreCheckpoint {
    pub lineage_key: String,
    pub epoch: String,
    pub base_kind: String,
    pub through_commit_ts: Option<String>,
    pub entry_count: String,
    pub semantic_root_hash: String,
    pub roots: RestoreRoots,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RestoreRoots {
    pub clock_root: SchemaNodeRef,
    pub state_root: SchemaNodeRef,
    pub page_directory_root: SchemaNodeRef,
    pub order_directory_root: SchemaNodeRef,
    pub settlement_root: SchemaNodeRef,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SchemaNodeRef {
    pub family: u8,
    pub codec: u16,
    pub canonical_length: u32,
    pub root_hash: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RestorePin {
    pub kind: String,
    pub owner_id: String,
    pub owner_epoch: String,
    pub through_commit_ts: Option<String>,
    pub lifecycle: serde_json::Value,
    pub root_logical_node_key: String,
    pub root: SchemaNodeRef,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RestoreSurvivalExpected {
    pub fresh_replica_base_found: bool,
    pub root_pinned_after_revision_removal: bool,
    pub source_revision_required: bool,
}

const SCHEMA_TABLES: [&str; 15] = [
    "mutations",
    "replays",
    "crdtFields",
    "crdtLineageAliases",
    "crdtActorBindings",
    "crdtActorClocks",
    "crdtGroups",
    "crdtFeedEntries",
    "crdtContextPublications",
    "crdtNodes",
    "crdtReplicaFields",
    "crdtReplicaAhead",
    "crdtCheckpoints",
    "crdtRootPins",
    "revisionFields",
];

fn schema_table<'a>(schema: &'a NativeSchema, name: &str) -> Result<&'a NativeSchemaTable, String> {
    schema
        .tables
        .iter()
        .find(|table| table.name == name)
        .ok_or_else(|| format!("missing-table:{name}"))
}

fn schema_table_mut<'a>(
    schema: &'a mut NativeSchema,
    name: &str,
) -> Result<&'a mut NativeSchemaTable, String> {
    schema
        .tables
        .iter_mut()
        .find(|table| table.name == name)
        .ok_or_else(|| format!("missing-table:{name}"))
}

fn schema_field<'a>(table: &'a NativeSchemaTable, name: &str) -> Result<&'a str, String> {
    table
        .fields
        .iter()
        .find(|(field, _)| field == name)
        .map(|(_, validator)| validator.as_str())
        .ok_or_else(|| format!("missing-field:{}.{}", table.name, name))
}

fn schema_field_mut<'a>(
    table: &'a mut NativeSchemaTable,
    name: &str,
) -> Result<&'a mut String, String> {
    table
        .fields
        .iter_mut()
        .find(|(field, _)| field == name)
        .map(|(_, validator)| validator)
        .ok_or_else(|| format!("missing-field:{}.{}", table.name, name))
}

fn expected_validators() -> BTreeMap<String, String> {
    [
        ("nodeRefV1", "object(family:int64(0,255),codec:int64(0,65535),canonicalLength:int64(0,4294967295),rootHash:hex64)"),
        ("durableGroupRejection", "enum(staleEpoch|limitExceeded|dependencyRejected|dependencyExcluded|invalidGroup|bundleRejected)"),
        ("feedMemberV1", "object(groupId:hex48,disposition:union(applied(groupKind:enum(ordinary|visibility))|rejected(code:durableGroupRejection)),capsuleRef:nodeRefV1)"),
        ("feedPrefixV1", "object(throughCommitTs:optional(commitTs),entryCount:u64Hex16,prefixDigest:hex64,contextRootHash:hex64,stateRoot:nodeRefV1,pageDirectoryRoot:nodeRefV1,orderDirectoryRoot:nodeRefV1)"),
        ("settledGroupOwnershipV1", "object(lineageKey:hex64,epoch:u64Hex16,groupId:hex48,groupFingerprint:hex64)"),
        ("outerSettlementV1", "union(applied(result:any,crdt:array(settledGroupOwnershipV1))|conflict(error:any,crdt:array(settledGroupOwnershipV1))|rejected(error:any,crdt:array(settledGroupOwnershipV1))|rebase(error:any,crdt:array(settledGroupOwnershipV1)))"),
        ("rootPinOwnerV1", "union(revision(ownerId:string)|activeOrigin(ownerId:id(crdtFields)))"),
        ("physicalNodePresenceV1", "union(present(family:int64(0,255),codec:int64(0,65535),canonicalLength:int64(0,4294967295),rootHash:hex64,bytes:bytes)|tombstone)"),
        ("rootPinLifecycleV1", "union(retained|removing(stack:boundedArray(1,528,object(logicalNodeKey:hex64,node:nodeRefV1,nextChild:int64(0,65535)))))"),
        ("fieldLineagePreimageV1", "union(final(table:boundedString(1,128),hostedRowId:string,field:boundedString(1,1024))|provisional(digestHex:hex64))"),
        ("canonicalGroupLengthV1", "u32(storage:v.int64,admissionMax:262144,overLimit:outerOnlyNoIdentity)"),
    ]
    .into_iter()
    .map(|(name, validator)| (name.to_owned(), validator.to_owned()))
    .collect()
}

fn expected_storage_projection() -> BTreeMap<String, String> {
    [
        ("stringRefinement", "v.string()"),
        ("int64Refinement", "v.int64()"),
        ("u32Refinement", "v.int64()"),
        ("arrayRefinement", "v.array(itemValidator)"),
        ("optional", "v.optional(innerStorageValidator)"),
        ("componentId", "v.id(componentTable)"),
        ("commitTs", "v.commitTs()"),
        ("bytes", "v.bytes()"),
        ("number", "v.number()"),
        ("union", "v.union(v.object(...))"),
        ("enum", "v.union(v.literal(...))"),
        ("named", "package-controlled-v.object-or-v.union"),
    ]
    .into_iter()
    .map(|(name, validator)| (name.to_owned(), validator.to_owned()))
    .collect()
}

fn storage_validator(admission: &str) -> String {
    if admission == "string"
        || admission == "u64Hex16"
        || matches!(admission, "hex16" | "hex32" | "hex48" | "hex64")
        || admission.starts_with("boundedString(")
    {
        return "v.string()".into();
    }
    if admission == "number" {
        return "v.number()".into();
    }
    if admission == "bytes" {
        return "v.bytes()".into();
    }
    if admission == "commitTs" {
        return "v.commitTs()".into();
    }
    if admission.starts_with("int64(") {
        return "v.int64()".into();
    }
    if admission == "canonicalGroupLengthV1" {
        return "v.int64()".into();
    }
    if let Some(inner) = admission
        .strip_prefix("id(")
        .and_then(|value| value.strip_suffix(')'))
    {
        return format!("v.id({inner})");
    }
    if let Some(inner) = admission
        .strip_prefix("optional(")
        .and_then(|value| value.strip_suffix(')'))
    {
        return format!("v.optional({})", storage_validator(inner));
    }
    if admission.starts_with("boundedArray(") {
        let item = admission
            .rsplit_once(',')
            .map(|(_, item)| item.trim_end_matches(')'))
            .unwrap_or(admission);
        return format!("v.array({item})");
    }
    if admission.starts_with("enum(") {
        return "v.union(v.literal(...))".into();
    }
    if admission.starts_with("union(") {
        return "v.union(v.object(...))".into();
    }
    admission.to_owned()
}

fn mutate_schema(schema: &mut NativeSchema, mutant: NativeSchemaMutant) -> Result<(), String> {
    match mutant {
        NativeSchemaMutant::Int64Narrowing => {
            *schema_field_mut(schema_table_mut(schema, "crdtFields")?, "activeEpoch")? =
                "int64".into();
        }
        NativeSchemaMutant::UniqueNodeHash => {
            schema_table_mut(schema, "crdtNodes")?.indexes[0].unique = true;
        }
        NativeSchemaMutant::CreationTimeWatermark => {
            schema_table_mut(schema, "crdtFeedEntries")?.indexes[0].fields[2] =
                "_creationTime".into();
        }
        NativeSchemaMutant::CursorWatermark => schema_table_mut(schema, "crdtFeedEntries")?
            .fields
            .push(("cursor".into(), "string".into())),
        NativeSchemaMutant::SourceBodyTable => schema.tables.push(NativeSchemaTable {
            name: "crdtGroupBodies".into(),
            fields: vec![("bytes".into(), "bytes".into())],
            indexes: vec![],
        }),
        NativeSchemaMutant::SharedHead => schema_table_mut(schema, "crdtFields")?
            .fields
            .push(("headRoot".into(), "nodeRefV1".into())),
        NativeSchemaMutant::MissingTombstone => {
            *schema_field_mut(schema_table_mut(schema, "crdtLineageAliases")?, "state")? =
                "mapped(targetLineageKey:hex64)".into();
        }
        NativeSchemaMutant::MissingOuterOwner => schema_table_mut(schema, "crdtGroups")?
            .fields
            .retain(|(name, _)| name != "outerOwner"),
        NativeSchemaMutant::CallerAuthority => schema_table_mut(schema, "crdtReplicaFields")?
            .fields
            .push(("suppliedContextRoot".into(), "hex64".into())),
        NativeSchemaMutant::PhysicalCanonicalRef => {
            *schema_field_mut(
                schema_table_mut(schema, "crdtContextPublications")?,
                "clockRoot",
            )? = "id(crdtNodes)".into();
        }
        NativeSchemaMutant::CrossEpochActorGuard => {
            let clocks = schema_table_mut(schema, "crdtActorClocks")?;
            clocks.fields.retain(|(name, _)| name != "epoch");
            clocks.indexes[0] = NativeSchemaIndex {
                name: "by_lineage_actor".into(),
                fields: vec!["lineageKey".into(), "actor".into()],
                unique: false,
            };
        }
        NativeSchemaMutant::SkippedAdmissionRefinement => {
            *schema_field_mut(schema_table_mut(schema, "mutations")?, "fingerprint")? =
                "string".into();
        }
        NativeSchemaMutant::UncheckedLineageCollision => {
            schema_table_mut(schema, "crdtLineageAliases")?
                .fields
                .retain(|(name, _)| name != "preimage")
        }
        NativeSchemaMutant::ConflatedGroupLengthCap => {
            *schema_field_mut(
                schema_table_mut(schema, "crdtGroups")?,
                "canonicalGroupLength",
            )? = "int64(0,262144)".into();
        }
        NativeSchemaMutant::PhysicalCorrelationHints => schema_table_mut(schema, "crdtGroups")?
            .fields
            .push(("feedEntryId".into(), "id(crdtFeedEntries)".into())),
        NativeSchemaMutant::ContextPublicationStatePins => {
            schema_table_mut(schema, "crdtContextPublications")?
                .fields
                .push(("stateRoot".into(), "nodeRefV1".into()))
        }
        NativeSchemaMutant::OwnerlessNodeVersions => {
            let nodes = schema_table_mut(schema, "crdtNodes")?;
            nodes.fields = vec![
                ("family".into(), "int64(0,255)".into()),
                ("codec".into(), "int64(0,65535)".into()),
                ("canonicalLength".into(), "int64(0,4294967295)".into()),
                ("rootHash".into(), "hex64".into()),
                ("bytes".into(), "bytes".into()),
            ];
            nodes.indexes = vec![NativeSchemaIndex {
                name: "by_ref".into(),
                fields: vec![
                    "family".into(),
                    "codec".into(),
                    "canonicalLength".into(),
                    "rootHash".into(),
                ],
                unique: false,
            }];
        }
        NativeSchemaMutant::MissingRootPinCut => {
            let pins = schema_table_mut(schema, "crdtRootPins")?;
            pins.fields.retain(|(name, _)| name != "throughCommitTs");
            pins.indexes.retain(|index| index.name != "by_cut");
        }
        NativeSchemaMutant::IntermediateMemberVersions => {
            let nodes = schema_table_mut(schema, "crdtNodes")?;
            nodes
                .fields
                .push(("fromMemberOrdinal".into(), "int64(0,65535)".into()));
            nodes
                .indexes
                .iter_mut()
                .find(|index| index.name == "by_logical_version")
                .ok_or_else(|| "missing-index:crdtNodes.by_logical_version".to_owned())?
                .fields
                .push("fromMemberOrdinal".into());
        }
        NativeSchemaMutant::MissingRootPinLifecycle => {
            schema_table_mut(schema, "crdtRootPins")?
                .fields
                .retain(|(name, _)| name != "lifecycle");
        }
        NativeSchemaMutant::CrossLineageRefOwnership => {
            let nodes = schema_table_mut(schema, "crdtNodes")?;
            let by_ref = nodes
                .indexes
                .iter_mut()
                .find(|index| index.name == "by_ref")
                .ok_or("missing by_ref")?;
            by_ref.fields.retain(|field| field != "lineageKey");
        }
    }
    Ok(())
}

fn validate_schema(schema: &NativeSchema) -> Result<(), String> {
    if schema.format != "convex-crdt-native-schema/v1"
        || schema.status != "normative-reference-contract"
    {
        return Err("native-schema-contract".into());
    }
    if schema.validators != expected_validators() {
        return Err("validator-domain-drift".into());
    }
    if schema.storage_validator_projection != expected_storage_projection() {
        return Err("storage-validator-projection-drift".into());
    }
    if schema
        .tables
        .iter()
        .any(|table| table.name == "crdtGroupBodies")
    {
        return Err("hosted-source-body-forbidden".into());
    }
    let mut names = schema
        .tables
        .iter()
        .map(|table| table.name.as_str())
        .collect::<Vec<_>>();
    let mut expected_names = SCHEMA_TABLES.to_vec();
    names.sort_unstable();
    expected_names.sort_unstable();
    if names != expected_names {
        return Err("table-set-drift".into());
    }
    if schema_field(schema_table(schema, "mutations")?, "fingerprint")? != "hex64" {
        return Err("admission-refinement-required".into());
    }
    if schema_table(schema, "crdtFields")?
        .fields
        .iter()
        .find(|(name, _)| name == "lineagePreimage")
        .map(|(_, validator)| validator.as_str())
        != Some("fieldLineagePreimageV1")
        || schema_table(schema, "crdtLineageAliases")?
            .fields
            .iter()
            .find(|(name, _)| name == "preimage")
            .map(|(_, validator)| validator.as_str())
            != Some("fieldLineagePreimageV1")
    {
        return Err("lineage-preimage-required".into());
    }
    if schema_field(schema_table(schema, "crdtGroups")?, "canonicalGroupLength")?
        != "canonicalGroupLengthV1"
    {
        return Err("group-length-domain-conflated".into());
    }
    for table in &schema.tables {
        let mut fields = table
            .fields
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        fields.sort_unstable();
        if fields.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(format!("duplicate-field:{}", table.name));
        }
        let mut indexes = table
            .indexes
            .iter()
            .map(|index| &index.name)
            .collect::<Vec<_>>();
        indexes.sort_unstable();
        if indexes.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(format!("duplicate-index:{}", table.name));
        }
        for index in &table.indexes {
            for field in &index.fields {
                let root = field.split('.').next().expect("field path has root");
                if !table.fields.iter().any(|(name, _)| name == root) && !field.starts_with('_') {
                    return Err(format!("unknown-index-field:{field}"));
                }
            }
        }
    }
    for (table, field) in [
        ("crdtFields", "activeEpoch"),
        ("crdtActorClocks", "admittedCounter"),
        ("crdtActorClocks", "maximumHeight"),
        ("crdtGroups", "epoch"),
        ("crdtGroups", "counter"),
        ("crdtGroups", "causalHeight"),
        ("crdtFeedEntries", "epoch"),
        ("crdtReplicaFields", "epoch"),
        ("crdtCheckpoints", "epoch"),
        ("crdtCheckpoints", "entryCount"),
        ("revisionFields", "sourceEpoch"),
        ("revisionFields", "entryCount"),
    ] {
        if schema_field(schema_table(schema, table)?, field)? != "u64Hex16" {
            return Err("u64-domain-narrowed".into());
        }
    }
    let actor_clocks = schema_table(schema, "crdtActorClocks")?;
    if actor_clocks
        .fields
        .iter()
        .find(|(name, _)| name == "epoch")
        .map(|(_, validator)| validator.as_str())
        != Some("u64Hex16")
        || actor_clocks.indexes[0].fields != ["lineageKey", "epoch", "actor"]
    {
        return Err("actor-clock-must-be-causal-scope".into());
    }
    let checkpoints = schema_table(schema, "crdtCheckpoints")?;
    if schema_field(checkpoints, "throughCommitTs")? != "optional(commitTs)"
        || schema_field(checkpoints, "baseKind")? != "enum(genesis|confirmed|restored)"
    {
        return Err("null-through-restored-base-required".into());
    }
    let pins = schema_table(schema, "crdtRootPins")?;
    if pins
        .fields
        .iter()
        .find(|(name, _)| name == "lifecycle")
        .map(|(_, validator)| validator.as_str())
        != Some("rootPinLifecycleV1")
    {
        return Err("removal-lifecycle-required".into());
    }
    if schema_field(pins, "owner")? != "rootPinOwnerV1"
        || pins
            .fields
            .iter()
            .find(|(name, _)| name == "ownerEpoch")
            .map(|(_, validator)| validator.as_str())
            != Some("u64Hex16")
        || pins
            .fields
            .iter()
            .find(|(name, _)| name == "throughCommitTs")
            .map(|(_, validator)| validator.as_str())
            != Some("optional(commitTs)")
        || pins
            .fields
            .iter()
            .find(|(name, _)| name == "rootLogicalNodeKey")
            .map(|(_, validator)| validator.as_str())
            != Some("hex64")
        || pins
            .indexes
            .iter()
            .find(|index| index.name == "by_owner")
            .is_none_or(|index| {
                index.fields.iter().map(String::as_str).ne([
                    "lineageKey",
                    "ownerEpoch",
                    "owner.kind",
                    "owner.ownerId",
                ])
            })
        || pins
            .indexes
            .iter()
            .find(|index| index.name == "by_cut")
            .is_none_or(|index| {
                index.fields.iter().map(String::as_str).ne([
                    "lineageKey",
                    "ownerEpoch",
                    "throughCommitTs",
                ])
            })
    {
        return Err("retention-cut-required".into());
    }
    let nodes = schema_table(schema, "crdtNodes")?;
    let by_ref = nodes.indexes.iter().find(|index| index.name == "by_ref");
    if by_ref.is_none_or(|index| index.unique) {
        return Err("node-index-must-be-nonunique".into());
    }
    if nodes
        .fields
        .iter()
        .any(|(name, _)| name.ends_with("MemberOrdinal"))
    {
        return Err("intermediate-member-version-forbidden".into());
    }
    if nodes
        .fields
        .iter()
        .find(|(name, _)| name == "ownerEpoch")
        .map(|(_, validator)| validator.as_str())
        != Some("u64Hex16")
        || nodes
            .fields
            .iter()
            .find(|(name, _)| name == "presence")
            .map(|(_, validator)| validator.as_str())
            != Some("physicalNodePresenceV1")
        || by_ref.is_none_or(|index| {
            index.fields.iter().map(String::as_str).ne([
                "lineageKey",
                "presence.kind",
                "presence.family",
                "presence.codec",
                "presence.canonicalLength",
                "presence.rootHash",
            ])
        })
        || nodes
            .indexes
            .iter()
            .find(|index| index.name == "by_logical_version")
            .is_none_or(|index| {
                index.fields.iter().map(String::as_str).ne([
                    "lineageKey",
                    "ownerEpoch",
                    "logicalNodeKey",
                    "fromCommitTs",
                ])
            })
        || nodes
            .indexes
            .iter()
            .any(|index| index.name == "by_closed_version")
    {
        let has_owner_epoch = nodes
            .fields
            .iter()
            .any(|(name, validator)| name == "ownerEpoch" && validator == "u64Hex16");
        return Err(
            if has_owner_epoch
                && by_ref.is_some_and(|index| {
                    index
                        .fields
                        .first()
                        .is_none_or(|field| field != "lineageKey")
                })
            {
                "node-ref-lineage-owner-required".into()
            } else {
                "node-lifetime-owner-required".into()
            },
        );
    }
    let feed = schema_table(schema, "crdtFeedEntries")?;
    if feed.fields.iter().any(|(name, _)| name == "cursor") {
        return Err("durable-cursor-forbidden".into());
    }
    if schema_field(feed, "committedAt")? != "commitTs"
        || feed.indexes[0].fields != ["lineageKey", "epoch", "committedAt"]
    {
        return Err("feed-watermark-not-commitTs".into());
    }
    if schema_table(schema, "crdtFields")?
        .fields
        .iter()
        .any(|(name, _)| {
            name.to_ascii_lowercase().contains("head") || name.to_ascii_lowercase().contains("root")
        })
    {
        return Err("shared-mutable-head-forbidden".into());
    }
    if !schema_field(schema_table(schema, "crdtLineageAliases")?, "state")?.contains("tombstone(") {
        return Err("lineage-tombstone-required".into());
    }
    if !schema_table(schema, "crdtGroups")?
        .fields
        .iter()
        .any(|(name, _)| name == "outerOwner")
    {
        return Err("outer-owner-required".into());
    }
    let groups = schema_table(schema, "crdtGroups")?;
    if groups
        .fields
        .iter()
        .any(|(name, _)| name == "feedEntryId" || name == "outerSettlementId")
        || groups
            .indexes
            .iter()
            .any(|index| index.name == "by_feedEntry")
        || schema_table(schema, "crdtFeedEntries")?
            .fields
            .iter()
            .any(|(name, _)| name == "outerSettlementId")
    {
        return Err("physical-correlation-hint-forbidden".into());
    }
    if schema_table(schema, "crdtContextPublications")?
        .fields
        .iter()
        .any(|(name, _)| {
            name == "stateRoot" || name == "pageDirectoryRoot" || name == "orderDirectoryRoot"
        })
    {
        return Err("context-publication-state-pin-forbidden".into());
    }
    if schema
        .tables
        .iter()
        .flat_map(|table| &table.fields)
        .any(|(name, _)| {
            let name = name.to_ascii_lowercase();
            name.starts_with("supplied")
                || name.starts_with("authority")
                || name.starts_with("metrics")
        })
    {
        return Err("caller-authority-forbidden".into());
    }
    for (table, field) in [
        ("crdtContextPublications", "clockRoot"),
        ("crdtRootPins", "root"),
    ] {
        if schema_field(schema_table(schema, table)?, field)? != "nodeRefV1" {
            return Err("canonical-node-ref-must-be-content-addressed".into());
        }
    }
    for (table, field) in [
        ("crdtCheckpoints", "retentionRoot"),
        ("crdtCheckpoints", "semanticRoot"),
        ("revisionFields", "retentionRoot"),
        ("revisionFields", "semanticRoot"),
    ] {
        if schema_field(schema_table(schema, table)?, field)? != "hex64" {
            return Err("full-fold-root-must-be-digest".into());
        }
    }
    Ok(())
}

fn native_schema_hash(schema: &NativeSchema) -> String {
    let mut lines = schema
        .validators
        .iter()
        .map(|(name, validator)| format!("validator:{name}:{validator}"))
        .collect::<Vec<_>>();
    lines.extend(
        schema
            .storage_validator_projection
            .iter()
            .map(|(name, validator)| format!("storageProjection:{name}:{validator}")),
    );
    let mut tables = schema.tables.iter().collect::<Vec<_>>();
    tables.sort_by(|left, right| left.name.cmp(&right.name));
    for table in tables {
        lines.push(format!("table:{}", table.name));
        let mut fields = table.fields.iter().collect::<Vec<_>>();
        fields.sort_by(|left, right| left.0.cmp(&right.0));
        for (name, validator) in fields {
            lines.push(format!("storage:{name}:{}", storage_validator(validator)));
            lines.push(format!("admission:{name}:{validator}"));
        }
        let mut indexes = table.indexes.iter().collect::<Vec<_>>();
        indexes.sort_by(|left, right| left.name.cmp(&right.name));
        lines.extend(indexes.into_iter().map(|index| {
            format!(
                "index:{}:{}:{}",
                index.name,
                index.fields.join(","),
                u8::from(index.unique)
            )
        }));
    }
    encode_hex(&sha256(&[
        b"convex-crdt/native-schema/v1\0",
        lines.join("\0").as_bytes(),
    ]))
}

fn native_storage_schema_hash(schema: &NativeSchema) -> String {
    let mut lines = Vec::new();
    let mut tables = schema.tables.iter().collect::<Vec<_>>();
    tables.sort_by(|left, right| left.name.cmp(&right.name));
    for table in tables {
        lines.push(format!("table:{}", table.name));
        let mut fields = table.fields.iter().collect::<Vec<_>>();
        fields.sort_by(|left, right| left.0.cmp(&right.0));
        lines.extend(
            fields
                .into_iter()
                .map(|(name, validator)| format!("field:{name}:{}", storage_validator(validator))),
        );
        let mut indexes = table.indexes.iter().collect::<Vec<_>>();
        indexes.sort_by(|left, right| left.name.cmp(&right.name));
        lines.extend(indexes.into_iter().map(|index| {
            format!(
                "index:{}:{}:{}",
                index.name,
                index.fields.join(","),
                u8::from(index.unique)
            )
        }));
    }
    encode_hex(&sha256(&[
        b"convex-crdt/native-storage-schema/v1\0",
        lines.join("\0").as_bytes(),
    ]))
}

pub(crate) fn derive_native_schema(
    fixture: &NativeSchema,
    mutant: Option<NativeSchemaMutant>,
) -> Result<NativeSchemaExpected, String> {
    let mut schema = fixture.clone();
    if let Some(mutant) = mutant {
        mutate_schema(&mut schema, mutant)?;
    }
    validate_schema(&schema)?;
    Ok(NativeSchemaExpected {
        table_count: schema.tables.len(),
        index_count: schema.tables.iter().map(|table| table.indexes.len()).sum(),
        storage_schema_hash: native_storage_schema_hash(&schema),
        schema_hash: native_schema_hash(&schema),
    })
}

pub(crate) fn execute_schema_restore_survival(
    fixture: &NativeSchema,
    mutant: Option<NativeRestoreMutant>,
) -> Result<RestoreSurvivalExpected, String> {
    let case = &fixture.restore_survival_case;
    if case.lineage_key.len() != 64
        || !case
            .lineage_key
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err("restore lineage key".into());
    }
    if case.restored_epoch.len() != 16
        || !case
            .restored_epoch
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err("restore epoch".into());
    }
    let mut checkpoints = case.checkpoints.clone();
    if matches!(mutant, Some(NativeRestoreMutant::MissingRestoredCheckpoint)) {
        checkpoints.clear();
    }
    let revision_fields = case
        .revision_fields
        .iter()
        .filter(|field| field.rev_id != case.removed_revision_owner_id)
        .collect::<Vec<_>>();
    let mut pins = case
        .pins
        .clone()
        .into_iter()
        .filter(|pin| !(pin.kind == "revision" && pin.owner_id == case.removed_revision_owner_id))
        .collect::<Vec<_>>();
    if matches!(mutant, Some(NativeRestoreMutant::SemanticDigestPin)) {
        pins = checkpoints.first().map_or_else(Vec::new, |checkpoint| {
            vec![RestorePin {
                kind: "activeOrigin".into(),
                owner_id: case.field_id.clone(),
                owner_epoch: "0000000000000007".into(),
                through_commit_ts: Some("41".into()),
                lifecycle: serde_json::json!({ "kind": "retained" }),
                root_logical_node_key:
                    "9fa4c3058dbb2946d6b849fa88e7ad4a7c6f18a64a9fa519253f9fd4f1d028c1".into(),
                root: SchemaNodeRef {
                    family: 2,
                    codec: 1,
                    canonical_length: 32,
                    root_hash: checkpoint.semantic_root_hash.clone(),
                },
            }]
        });
    }
    if matches!(mutant, Some(NativeRestoreMutant::MissingReusedRootPin)) {
        pins.retain(|pin| pin.root.root_hash != "44".repeat(32));
    }
    if matches!(mutant, Some(NativeRestoreMutant::MissingSettlementRootPin)) {
        pins.retain(|pin| pin.root.root_hash != case.source_roots.settlement_root.root_hash);
    }
    if matches!(mutant, Some(NativeRestoreMutant::DuplicateRootRolePin)) {
        let clock_pin = pins
            .iter()
            .find(|pin| pin.root.root_hash == case.source_roots.clock_root.root_hash)
            .cloned()
            .ok_or_else(|| "active-origin-root-incomplete".to_owned())?;
        let settlement_index = pins
            .iter()
            .position(|pin| pin.root.root_hash == case.source_roots.settlement_root.root_hash)
            .ok_or_else(|| "active-origin-root-incomplete".to_owned())?;
        pins[settlement_index] = clock_pin;
    }
    if matches!(mutant, Some(NativeRestoreMutant::MissingRetentionCut)) {
        pins[0].through_commit_ts = None;
    }
    if pins.iter().any(|pin| {
        pin.owner_epoch.len() != 16
            || !pin
                .owner_epoch
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            || pin.through_commit_ts.is_none()
            || pin.lifecycle != serde_json::json!({ "kind": "retained" })
    }) {
        return Err("exact-retention-cut-required".into());
    }
    if pins.len() != 5 {
        return Err("active-origin-root-incomplete".into());
    }
    let lineage = decode_hex(&case.lineage_key)?;
    if lineage.len() != 32 {
        return Err("restore lineage key".into());
    }
    let source_owner_epochs = pins
        .iter()
        .map(|pin| pin.owner_epoch.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    if source_owner_epochs.len() != 1 {
        return Err("active-origin-root-incomplete".into());
    }
    let source_owner_epoch = source_owner_epochs
        .first()
        .ok_or_else(|| "active-origin-root-incomplete".to_owned())?;
    let source_roots = [
        &case.source_roots.clock_root,
        &case.source_roots.state_root,
        &case.source_roots.page_directory_root,
        &case.source_roots.order_directory_root,
        &case.source_roots.settlement_root,
    ];
    let active_pins = pins
        .iter()
        .filter(|pin| pin.kind == "activeOrigin" && pin.owner_id == case.field_id)
        .collect::<Vec<_>>();
    if active_pins.len() != source_roots.len() {
        return Err("active-origin-root-incomplete".into());
    }
    for (role, root) in source_roots.iter().enumerate() {
        let role = u8::try_from(role).expect("five root roles");
        let mut scope = lineage.clone();
        let scope_kind = if role == 0 || role == 4 {
            scope.extend_from_slice(
                &u64::from_str_radix(source_owner_epoch, 16)
                    .map_err(|_| "restore owner epoch".to_owned())?
                    .to_be_bytes(),
            );
            1_u8
        } else {
            0
        };
        let expected_key = encode_hex(&sha256(&[
            b"convex-crdt/logical-node-root/v1\0",
            &[scope_kind],
            &scope,
            &[role],
        ]));
        if !active_pins
            .iter()
            .any(|pin| pin.root_logical_node_key == expected_key && pin.root == **root)
        {
            return Err("active-origin-root-incomplete".into());
        }
    }
    let mut candidates = checkpoints
        .iter()
        .filter(|checkpoint| {
            checkpoint.lineage_key == case.lineage_key
                && checkpoint.epoch == case.restored_epoch
                && checkpoint.base_kind == "restored"
                && checkpoint.through_commit_ts.is_none()
                && checkpoint.entry_count == "0000000000000000"
        })
        .collect::<Vec<_>>();
    if matches!(
        mutant,
        Some(NativeRestoreMutant::RevisionDependentSelection)
    ) {
        candidates.retain(|_| {
            revision_fields
                .iter()
                .any(|field| field.rev_id == case.removed_revision_owner_id)
        });
        if candidates.is_empty() {
            return Err("source-revision-dependency-forbidden".into());
        }
    }
    if candidates.len() != 1 {
        return Err("fresh-restored-base-not-found".into());
    }
    let root_pinned_after_revision_removal = source_roots.iter().enumerate().all(|(role, root)| {
        let role = u8::try_from(role).expect("five root roles");
        let mut scope = lineage.clone();
        let scope_kind = if role == 0 || role == 4 {
            scope.extend_from_slice(
                &u64::from_str_radix(source_owner_epoch, 16)
                    .expect("validated restore owner epoch")
                    .to_be_bytes(),
            );
            1_u8
        } else {
            0
        };
        let expected_key = encode_hex(&sha256(&[
            b"convex-crdt/logical-node-root/v1\0",
            &[scope_kind],
            &scope,
            &[role],
        ]));
        active_pins
            .iter()
            .any(|pin| pin.root_logical_node_key == expected_key && pin.root == **root)
    });
    if !root_pinned_after_revision_removal {
        return Err("active-origin-root-incomplete".into());
    }
    Ok(RestoreSurvivalExpected {
        fresh_replica_base_found: candidates.len() == 1,
        root_pinned_after_revision_removal,
        source_revision_required: revision_fields
            .iter()
            .any(|field| field.rev_id == case.removed_revision_owner_id),
    })
}

/// The feed state machine, executed independently of the TypeScript subject. Both derive the same
/// canonical trace and must reproduce the fixture's `expected.traceHash`; before this existed the
/// Rust side decoded the eight feed cases and checked only their lineage strings, so every entry
/// digest, prefix fold, and context root in this corpus was closed by one language.
#[derive(Clone, Debug)]
struct FeedEntryRecord {
    storage_id: String,
    bundle: String,
    creation_time: u64,
    committed_at: i64,
    members: Vec<FeedMember>,
    capsule_digests: Vec<String>,
    digest: String,
}

#[derive(Clone, Debug)]
struct ReplicaState {
    prefix: FeedPrefix,
    confirmed_context: BTreeSet<String>,
    confirmed_state: BTreeSet<String>,
    working_context: BTreeSet<String>,
    working_state: BTreeSet<String>,
    ahead: BTreeSet<String>,
}

#[derive(Clone, Debug)]
struct AdmissionState {
    replica: String,
    actor: String,
    bundle: String,
    members: Vec<FeedMember>,
    creation_time: u64,
    base_context: BTreeSet<String>,
    base_state: BTreeSet<String>,
}

#[derive(Clone, Debug)]
struct PullPageState {
    replica: String,
    from: FeedPrefix,
    entries: Vec<FeedEntryRecord>,
    upper_commit_ts: Option<i64>,
    claimed_digest: String,
}

pub struct NativeFeedSubject<'a> {
    case: &'a FeedCase,
    receipt_limit: usize,
    pub traces: Vec<LogicalTrace>,
    feed: Vec<FeedEntryRecord>,
    checkpoints: BTreeMap<String, FeedPrefix>,
    context_publications: BTreeMap<String, (ContextRoot, NodeRef)>,
    admissions: BTreeMap<String, AdmissionState>,
    replicas: BTreeMap<String, ReplicaState>,
    pages: BTreeMap<String, PullPageState>,
    creation_clock: u64,
    commit_clock: i64,
}

impl<'a> NativeFeedSubject<'a> {
    pub fn new(case: &'a FeedCase, receipt_limit: usize) -> Self {
        Self {
            case,
            receipt_limit,
            traces: Vec::new(),
            feed: Vec::new(),
            checkpoints: BTreeMap::new(),
            context_publications: BTreeMap::new(),
            admissions: BTreeMap::new(),
            replicas: BTreeMap::new(),
            pages: BTreeMap::new(),
            creation_clock: 0,
            commit_clock: 0,
        }
    }

    pub fn run(&mut self) -> Result<(), DecodeError> {
        for operation in &self.case.operations {
            self.execute(operation)?;
        }
        Ok(())
    }

    fn epoch(&self) -> u64 {
        self.case.epoch.value()
    }

    fn replica_mut(&mut self, name: &str) -> Result<&mut ReplicaState, DecodeError> {
        if !self.replicas.contains_key(name) {
            let prefix = derive_genesis_prefix(&self.case.field_lineage, self.epoch())?;
            self.replicas.insert(
                name.to_owned(),
                ReplicaState {
                    prefix,
                    confirmed_context: BTreeSet::new(),
                    confirmed_state: BTreeSet::new(),
                    working_context: BTreeSet::new(),
                    working_state: BTreeSet::new(),
                    ahead: BTreeSet::new(),
                },
            );
        }
        self.replicas
            .get_mut(name)
            .ok_or_else(|| DecodeError::new("replica vanished"))
    }

    fn trace(
        &mut self,
        operation: &str,
        outcome: &str,
        reads: Vec<String>,
        writes: Vec<String>,
        facts: serde_json::Map<String, serde_json::Value>,
    ) {
        self.traces.push(LogicalTrace {
            operation: operation.to_owned(),
            outcome: outcome.to_owned(),
            reads,
            writes,
            facts,
        });
    }
}

fn label_raw(domain: &[u8], label: &str, length: usize) -> Vec<u8> {
    sha256(&[domain, label.as_bytes()])[..length].to_vec()
}

fn canonical_ids(ids: &BTreeSet<String>) -> Vec<u8> {
    ids.iter()
        .cloned()
        .collect::<Vec<_>>()
        .join("\0")
        .into_bytes()
}

fn feed_capsule_digest(member: &FeedMember) -> String {
    let effect = u8::from(member.effect == Effect::Value);
    encode_hex(&sha256(&[
        b"convex-crdt-test/capsule/v1\0",
        &label_raw(b"convex-crdt-test/group-label/v1\0", &member.id, 24),
        &[effect],
    ]))
}

fn feed_entry_digest(
    lineage: &FieldLineage,
    epoch: u64,
    entry: &FeedEntryRecord,
) -> Result<String, DecodeError> {
    let scope = scope_bytes(lineage, epoch)?;
    let members = u16::try_from(entry.members.len())
        .map_err(|_| DecodeError::new("feed entry member count exceeds u16"))?;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"convex-crdt/feed-entry/v1\0");
    bytes.extend_from_slice(&scope);
    bytes.extend_from_slice(&entry.committed_at.to_be_bytes());
    bytes.extend_from_slice(&label_raw(
        b"convex-crdt-test/outer-owner-label/v1\0",
        &entry.bundle,
        32,
    ));
    bytes.extend_from_slice(&members.to_be_bytes());
    for (index, member) in entry.members.iter().enumerate() {
        let disposition = DurableSettlementDisposition::try_from(member.disposition)?;
        let capsule = entry
            .capsule_digests
            .get(index)
            .ok_or_else(|| DecodeError::new("feed entry is missing a capsule digest"))?;
        bytes.extend_from_slice(&label_raw(
            b"convex-crdt-test/group-label/v1\0",
            &member.id,
            24,
        ));
        bytes.push(disposition.code());
        bytes.extend_from_slice(&decode_hex(capsule).map_err(DecodeError::new)?);
    }
    Ok(encode_hex(&sha256(&[&bytes])))
}

fn feed_context_root(
    lineage: &FieldLineage,
    epoch: u64,
    ids: &BTreeSet<String>,
) -> Result<ContextRoot, DecodeError> {
    let scope = scope_bytes(lineage, epoch)?;
    if ids.is_empty() {
        let empty_clock = sha256(&[&[0x02, 0x00]]);
        return Ok(ContextRoot(sha256(&[
            &[0x03],
            b"convex-crdt-context/v1",
            &scope,
            &empty_clock,
            &0_u64.to_be_bytes(),
        ])));
    }
    Ok(ContextRoot(sha256(&[
        b"convex-crdt-test/context-set/v1\0",
        &scope,
        &canonical_ids(ids),
    ])))
}

fn feed_state_ref(
    lineage: &FieldLineage,
    ids: &BTreeSet<String>,
    family: NodeFamily,
) -> Result<NodeRef, DecodeError> {
    let key = lineage_key_bytes(lineage)?;
    let mut canonical = Vec::new();
    if ids.is_empty() {
        canonical.extend_from_slice(match family {
            NodeFamily::State => b"convex-crdt/normalized-state-empty/v1\0".as_slice(),
            _ => b"convex-crdt/page-directory-empty/v1\0".as_slice(),
        });
        canonical.extend_from_slice(&key);
    } else {
        canonical.extend_from_slice(match family {
            NodeFamily::State => b"convex-crdt-test/normalized-state/v1\0".as_slice(),
            _ => b"convex-crdt-test/page-directory/v1\0".as_slice(),
        });
        canonical.extend_from_slice(&key);
        canonical.extend_from_slice(&canonical_ids(ids));
    }
    derive_node_ref(family, 1, &canonical)
}

fn feed_order_directory_ref(
    lineage: &FieldLineage,
    ids: &BTreeSet<String>,
) -> Result<NodeRef, DecodeError> {
    let key = lineage_key_bytes(lineage)?;
    let mut canonical = Vec::new();
    if ids.is_empty() {
        canonical.extend_from_slice(b"convex-crdt/order-directory-empty/v1\0");
        canonical.extend_from_slice(&key);
    } else {
        canonical.extend_from_slice(b"convex-crdt-test/order-directory/v1\0");
        canonical.extend_from_slice(&key);
        canonical.extend_from_slice(&canonical_ids(ids));
    }
    derive_node_ref(NodeFamily::Directory, 1, &canonical)
}

fn commit_value(value: Option<i64>) -> i64 {
    value.unwrap_or(-1)
}

fn prefix_commit_value(prefix: &FeedPrefix) -> i64 {
    prefix
        .through_commit_ts
        .as_ref()
        .map_or(-1, CanonicalI64::value)
}

fn fold_feed_prefix(
    base: &FeedPrefix,
    context: &mut BTreeSet<String>,
    state: &mut BTreeSet<String>,
    entries: &[FeedEntryRecord],
) -> Result<FeedPrefix, DecodeError> {
    let mut digest = base.prefix_digest;
    let mut through = prefix_commit_value(base);
    let mut has_through = base.through_commit_ts.is_some();
    for entry in entries {
        if has_through && entry.committed_at <= through {
            return Err(DecodeError::new(
                "feed range is not strictly commit ordered",
            ));
        }
        digest = DigestHex(sha256(&[
            b"convex-crdt/feed-prefix/step/v1\0",
            &digest.0,
            &decode_hex(&entry.digest).map_err(DecodeError::new)?,
        ]));
        through = entry.committed_at;
        has_through = true;
        for member in &entry.members {
            if member.disposition != InputDisposition::Applied {
                continue;
            }
            context.insert(member.id.clone());
            if member.effect == Effect::Value {
                state.insert(member.id.clone());
            }
        }
    }
    let epoch = base.epoch.value();
    let count = base.entry_count.value() + entries.len() as u64;
    Ok(FeedPrefix {
        lineage: base.lineage.clone(),
        epoch: CanonicalU64 {
            text: epoch.to_string(),
            value: epoch,
        },
        through_commit_ts: has_through.then(|| canonical_i64(through)),
        entry_count: CanonicalU64 {
            text: count.to_string(),
            value: count,
        },
        prefix_digest: digest,
        context_root: feed_context_root(&base.lineage, epoch, context)?,
        state_root: feed_state_ref(&base.lineage, state, NodeFamily::State)?,
        page_directory_root: feed_state_ref(&base.lineage, state, NodeFamily::Directory)?,
        order_directory_root: feed_order_directory_ref(&base.lineage, state)?,
    })
}

pub fn derive_feed_trace_encoding(
    traces: &[LogicalTrace],
) -> Result<(Vec<u8>, DigestHex), DecodeError> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"convex-crdt/hosted-feed-trace/v1\0");
    bytes.extend_from_slice(&canonical_json_digest(&traces)?);
    let hash = DigestHex(sha256(&[&bytes]));
    Ok((bytes, hash))
}

impl NativeFeedSubject<'_> {
    fn execute(&mut self, operation: &FeedOperation) -> Result<(), DecodeError> {
        match operation {
            FeedOperation::BeginAdmission {
                tx,
                replica,
                actor,
                bundle,
                members,
            } => self.begin(tx, replica, actor, bundle, members),
            FeedOperation::CommitAdmission { tx } => self.commit(tx),
            FeedOperation::AbortAdmission { tx } => {
                if self.admissions.remove(tx).is_none() {
                    return Err(DecodeError::new(format!("unknown admission {tx}")));
                }
                let mut facts = serde_json::Map::new();
                facts.insert("tx".to_owned(), tx.clone().into());
                self.trace(
                    "abortAdmission",
                    "privateAbort",
                    Vec::new(),
                    Vec::new(),
                    facts,
                );
                Ok(())
            }
            FeedOperation::Pull {
                replica,
                limit,
                page,
            } => self.pull(replica, *limit, page),
            FeedOperation::Receipt {
                replica,
                page,
                tamper,
            } => self.receipt(replica, page, *tamper),
            FeedOperation::DropPage { page } => {
                self.pages.remove(page);
                let mut facts = serde_json::Map::new();
                facts.insert("page".to_owned(), page.clone().into());
                self.trace("dropPage", "dropped", Vec::new(), Vec::new(), facts);
                Ok(())
            }
            FeedOperation::Reopen { replica } => {
                self.trace(
                    "reopen",
                    "reopened",
                    vec![format!("replica:{replica}")],
                    Vec::new(),
                    serde_json::Map::new(),
                );
                Ok(())
            }
            FeedOperation::Checkpoint {
                replica,
                checkpoint,
            } => self.checkpoint(replica, checkpoint),
            FeedOperation::ResumeFromContext { group, .. } => {
                // A publication proves an author base and is never a resume base
                // (law:crdt-feed-order), so the refusal names what it actually published.
                let publication = self.context_publications.get(group).cloned();
                let mut facts = serde_json::Map::new();
                if let Some((context_root, state_root)) = &publication {
                    facts.insert("contextRoot".to_owned(), context_root.to_text().into());
                    facts.insert(
                        "stateRoot".to_owned(),
                        serde_json::to_value(state_root)
                            .map_err(|error| DecodeError::new(format!("state root: {error}")))?,
                    );
                }
                let outcome = if publication.is_some() {
                    "invalidResumeBase"
                } else {
                    "unknownContext"
                };
                self.trace(
                    "resumeFromContext",
                    outcome,
                    vec![format!("contextPublication:{group}")],
                    Vec::new(),
                    facts,
                );
                Ok(())
            }
            FeedOperation::HostedRead { bound, read } => self.hosted_read(*bound, read),
        }
    }

    fn begin(
        &mut self,
        tx: &str,
        replica: &str,
        actor: &str,
        bundle: &str,
        members: &[FeedMember],
    ) -> Result<(), DecodeError> {
        if self.admissions.contains_key(tx) {
            return Err(DecodeError::new(format!("duplicate transaction {tx}")));
        }
        let state = self.replica_mut(replica)?;
        let base_context = state.working_context.clone();
        let base_state = state.working_state.clone();
        self.creation_clock += 1;
        let creation_time = self.creation_clock;
        self.admissions.insert(
            tx.to_owned(),
            AdmissionState {
                replica: replica.to_owned(),
                actor: actor.to_owned(),
                bundle: bundle.to_owned(),
                members: members.to_vec(),
                creation_time,
                base_context,
                base_state,
            },
        );
        let mut facts = serde_json::Map::new();
        facts.insert("creationTime".to_owned(), creation_time.into());
        let lineage = self.case.lineage.clone();
        self.trace(
            "beginAdmission",
            "started",
            vec![format!("field:{lineage}"), format!("actor:{actor}")],
            Vec::new(),
            facts,
        );
        Ok(())
    }

    fn commit(&mut self, tx: &str) -> Result<(), DecodeError> {
        let admission = self
            .admissions
            .remove(tx)
            .ok_or_else(|| DecodeError::new(format!("unknown admission {tx}")))?;
        let terminal = admission
            .members
            .iter()
            .filter(|member| member.disposition != InputDisposition::Duplicate)
            .cloned()
            .collect::<Vec<_>>();
        if terminal.is_empty() {
            let group = admission
                .members
                .first()
                .map_or_else(|| "none".to_owned(), |member| member.id.clone());
            let mut facts = serde_json::Map::new();
            facts.insert("tx".to_owned(), tx.to_owned().into());
            self.trace(
                "commitAdmission",
                "allExisting",
                vec![format!("group:{group}")],
                Vec::new(),
                facts,
            );
            return Ok(());
        }
        self.commit_clock += 1;
        let capsule_digests = terminal.iter().map(feed_capsule_digest).collect::<Vec<_>>();
        let mut entry = FeedEntryRecord {
            storage_id: format!("physical-feed:{}:{}", self.commit_clock, admission.bundle),
            bundle: admission.bundle.clone(),
            creation_time: admission.creation_time,
            committed_at: self.commit_clock,
            members: terminal.clone(),
            capsule_digests,
            digest: String::new(),
        };
        entry.digest = feed_entry_digest(&self.case.field_lineage, self.epoch(), &entry)?;
        self.feed.push(entry.clone());

        let epoch = self.epoch();
        let lineage = self.case.field_lineage.clone();
        let mut published_context = admission.base_context.clone();
        let mut published_state = admission.base_state.clone();
        {
            let state = self.replica_mut(&admission.replica)?;
            for member in &terminal {
                if member.disposition != InputDisposition::Applied {
                    continue;
                }
                state.working_context.insert(member.id.clone());
                state.ahead.insert(member.id.clone());
                if member.effect == Effect::Value {
                    state.working_state.insert(member.id.clone());
                }
            }
        }
        for member in &terminal {
            if member.disposition != InputDisposition::Applied {
                continue;
            }
            published_context.insert(member.id.clone());
            if member.effect == Effect::Value {
                published_state.insert(member.id.clone());
            }
            // Retained rather than derived and dropped: resumeFromContext reports them, which is
            // what puts them under the trace hash and makes a wrong derivation observable.
            let context_root = feed_context_root(&lineage, epoch, &published_context)?;
            let state_root = feed_state_ref(&lineage, &published_state, NodeFamily::State)?;
            self.context_publications
                .insert(member.id.clone(), (context_root, state_root));
        }

        let mut facts = serde_json::Map::new();
        facts.insert("creationTime".to_owned(), entry.creation_time.into());
        facts.insert(
            "committedAt".to_owned(),
            entry.committed_at.to_string().into(),
        );
        facts.insert("logicalEntryDigest".to_owned(), entry.digest.clone().into());
        facts.insert(
            "physicalStorageId".to_owned(),
            entry.storage_id.clone().into(),
        );
        let mut writes = vec![
            format!("actorGuard:{}", admission.actor),
            format!("replica:{}", admission.replica),
            format!("feed:{}", entry.committed_at),
        ];
        writes.extend(terminal.iter().map(|member| format!("group:{}", member.id)));
        let case_lineage = self.case.lineage.clone();
        self.trace(
            "commitAdmission",
            "committed",
            vec![
                format!("field:{case_lineage}"),
                format!("actor:{}", admission.actor),
            ],
            writes,
            facts,
        );
        Ok(())
    }
}

impl NativeFeedSubject<'_> {
    fn pull(&mut self, replica: &str, limit: usize, page: &str) -> Result<(), DecodeError> {
        if limit > self.receipt_limit {
            return Err(DecodeError::new("pull exceeds fixture receipt limit"));
        }
        let (from, floor) = {
            let state = self.replica_mut(replica)?;
            (state.prefix.clone(), prefix_commit_value(&state.prefix))
        };
        let entries = self
            .feed
            .iter()
            .filter(|entry| entry.committed_at > floor)
            .take(limit)
            .cloned()
            .collect::<Vec<_>>();
        let upper = entries.last().map_or_else(
            || from.through_commit_ts.as_ref().map(CanonicalI64::value),
            |entry| Some(entry.committed_at),
        );
        let joined = entries
            .iter()
            .map(|entry| entry.digest.clone())
            .collect::<Vec<_>>()
            .join("\0");
        let claimed_digest = encode_hex(&sha256(&[
            b"convex-crdt-test/pull-page/v1\0",
            joined.as_bytes(),
        ]));
        let outcome = if entries.is_empty() { "empty" } else { "page" };
        let mut facts = serde_json::Map::new();
        facts.insert("page".to_owned(), page.to_owned().into());
        facts.insert(
            "entries".to_owned(),
            entries
                .iter()
                .map(|entry| serde_json::Value::from(entry.digest.clone()))
                .collect::<Vec<_>>()
                .into(),
        );
        facts.insert(
            "upperCommitTs".to_owned(),
            upper.map_or(serde_json::Value::Null, |value| value.to_string().into()),
        );
        let range = from
            .through_commit_ts
            .as_ref()
            .map_or_else(|| "null".to_owned(), |value| value.text().to_owned());
        self.pages.insert(
            page.to_owned(),
            PullPageState {
                replica: replica.to_owned(),
                from,
                entries,
                upper_commit_ts: upper,
                claimed_digest,
            },
        );
        self.trace(
            "pull",
            outcome,
            vec![format!("replica:{replica}"), format!("feedRange:>{range}")],
            Vec::new(),
            facts,
        );
        Ok(())
    }

    fn checkpoint(&mut self, replica: &str, checkpoint: &str) -> Result<(), DecodeError> {
        let epoch = self.epoch();
        let lineage = self.case.field_lineage.clone();
        let state = self.replica_mut(replica)?;
        let expected_context = feed_context_root(&lineage, epoch, &state.working_context)?;
        let expected_state = feed_state_ref(&lineage, &state.working_state, NodeFamily::State)?;
        let roots_match = state.prefix.context_root == expected_context
            && state.prefix.state_root == expected_state;
        // roots_match is an invariant assertion rather than a second gate: an empty ahead set means
        // every member this replica published has come back through a receipt, and the receipt fold
        // is what advances both the confirmed sets and the prefix, so the roots agree by
        // construction. It fires only if those two ever disagree, which no fixture can arrange and
        // a defect could.
        if !state.ahead.is_empty() || !roots_match {
            let ahead = state
                .ahead
                .iter()
                .map(|id| serde_json::Value::from(id.clone()))
                .collect::<Vec<_>>();
            let mut facts = serde_json::Map::new();
            facts.insert("ahead".to_owned(), ahead.into());
            self.trace(
                "checkpoint",
                "blockedAhead",
                vec![format!("replica:{replica}")],
                Vec::new(),
                facts,
            );
            return Ok(());
        }
        let prefix = state.prefix.clone();
        let count = prefix.entry_count.text().to_owned();
        self.checkpoints.insert(checkpoint.to_owned(), prefix);
        let mut facts = serde_json::Map::new();
        facts.insert("entryCount".to_owned(), count.into());
        self.trace(
            "checkpoint",
            "published",
            vec![format!("replica:{replica}")],
            vec![format!("checkpoint:{checkpoint}")],
            facts,
        );
        Ok(())
    }

    fn hosted_read(&mut self, bound: usize, read: &str) -> Result<(), DecodeError> {
        let mut bases = self
            .replicas
            .values()
            .map(|state| state.prefix.clone())
            .collect::<Vec<_>>();
        bases.extend(self.checkpoints.values().cloned());
        // The TypeScript subject sorts descending by entry count with a comparator that never
        // reports equality, so a tie keeps the earlier candidate; `max_by_key` on a reversed
        // iterator reproduces that, and the genesis prefix stands in when there is no candidate.
        // The tie-break is unobservable rather than untested: candidates at equal entry counts
        // describe the same feed cut, and law:crdt-native-schema-v1 requires equal base timestamps
        // to carry byte-identical bases, so either choice folds the same tail. It is kept so the
        // two subjects cannot drift apart if that ever stops holding.
        let base = bases
            .iter()
            .rev()
            .max_by_key(|prefix| prefix.entry_count.value())
            .cloned()
            .map_or_else(
                || derive_genesis_prefix(&self.case.field_lineage, self.epoch()),
                Ok,
            )?;
        let upper = self.feed.last().map(|entry| entry.committed_at);
        let floor = prefix_commit_value(&base);
        let ceiling = commit_value(upper);
        let tail = self
            .feed
            .iter()
            .filter(|entry| entry.committed_at > floor && entry.committed_at <= ceiling)
            .count();
        let current = tail <= bound;
        let mut facts = serde_json::Map::new();
        facts.insert("read".to_owned(), read.to_owned().into());
        facts.insert(
            "baseCount".to_owned(),
            base.entry_count.text().to_owned().into(),
        );
        facts.insert(
            "upperCommitTs".to_owned(),
            upper.map_or(serde_json::Value::Null, |value| value.to_string().into()),
        );
        facts.insert("folded".to_owned(), if current { tail } else { 0 }.into());
        let base_text = base
            .through_commit_ts
            .as_ref()
            .map_or_else(|| "null".to_owned(), |value| value.text().to_owned());
        let upper_text = upper.map_or_else(|| "null".to_owned(), |value| value.to_string());
        self.trace(
            "hostedRead",
            if current { "current" } else { "catchUp" },
            vec![format!("feedRange:>{base_text}<={upper_text}")],
            Vec::new(),
            facts,
        );
        Ok(())
    }
}

impl NativeFeedSubject<'_> {
    fn receipt(
        &mut self,
        replica: &str,
        page: &str,
        tamper: ReceiptTamper,
    ) -> Result<(), DecodeError> {
        let page_state = self
            .pages
            .get(page)
            .cloned()
            .ok_or_else(|| DecodeError::new(format!("unknown pull page {page}")))?;
        if page_state.replica != replica {
            return Err(DecodeError::new("pull page belongs to another replica"));
        }
        let current = self.replica_mut(replica)?.prefix.clone();

        // The expected fold runs against the feed as the page's own base saw it, so a receipt that
        // has already been applied is recognised as a duplicate rather than replayed.
        let mut expected_context = BTreeSet::new();
        let mut expected_state = BTreeSet::new();
        let base_floor = prefix_commit_value(&page_state.from);
        for entry in &self.feed {
            if entry.committed_at > base_floor {
                break;
            }
            for member in &entry.members {
                if member.disposition != InputDisposition::Applied {
                    continue;
                }
                expected_context.insert(member.id.clone());
                if member.effect == Effect::Value {
                    expected_state.insert(member.id.clone());
                }
            }
        }
        let expected = fold_feed_prefix(
            &page_state.from,
            &mut expected_context,
            &mut expected_state,
            &page_state.entries,
        )?;
        let mut facts = serde_json::Map::new();
        if current.entry_count.value() == expected.entry_count.value()
            && current.prefix_digest == expected.prefix_digest
        {
            facts.insert("page".to_owned(), page.to_owned().into());
            self.trace(
                "receipt",
                "duplicate",
                vec![format!("replica:{replica}")],
                Vec::new(),
                facts,
            );
            return Ok(());
        }
        if current.entry_count.value() != page_state.from.entry_count.value()
            || current.prefix_digest != page_state.from.prefix_digest
        {
            facts.insert("page".to_owned(), page.to_owned().into());
            self.trace(
                "receipt",
                "stale",
                vec![format!("replica:{replica}")],
                Vec::new(),
                facts,
            );
            return Ok(());
        }

        let mut claimed = page_state.entries.clone();
        let mut claimed_count = claimed.len();
        let mut claimed_digest = page_state.claimed_digest.clone();
        match tamper {
            ReceiptTamper::None => {}
            ReceiptTamper::SkipFirst => {
                if !claimed.is_empty() {
                    claimed.remove(0);
                }
            }
            ReceiptTamper::Reorder => claimed.reverse(),
            ReceiptTamper::Count => claimed_count += 1,
            ReceiptTamper::Digest => claimed_digest = flip_last_hex(&claimed_digest),
            ReceiptTamper::Capsule => {
                if let Some(entry) = claimed.first_mut() {
                    if let Some(digest) = entry.capsule_digests.first_mut() {
                        *digest = flip_last_hex(digest);
                    }
                }
            }
            // A claim that omits a member's capsule digest rather than altering one. The digests it
            // keeps still match, so a zipped comparison would settle it valid.
            ReceiptTamper::DropCapsule => {
                if let Some(entry) = claimed.first_mut() {
                    entry.capsule_digests.pop();
                }
            }
        }

        let floor = prefix_commit_value(&current);
        let ceiling = commit_value(page_state.upper_commit_ts);
        let server = self
            .feed
            .iter()
            .filter(|entry| entry.committed_at > floor && entry.committed_at <= ceiling)
            .take(claimed.len())
            .cloned()
            .collect::<Vec<_>>();
        let derived = encode_hex(&sha256(&[
            b"convex-crdt-test/pull-page/v1\0",
            claimed
                .iter()
                .map(|entry| entry.digest.clone())
                .collect::<Vec<_>>()
                .join("\0")
                .as_bytes(),
        ]));
        // The receipt-limit conjunct is a floor and cannot decide a case here: pull refuses a
        // limit above the bound and takes at most that many, so a claim is already within it, and
        // the count tamper that could push the claimed number past it fails the equality conjunct
        // beside it for the same reason. It states the bound the host would enforce against a
        // caller that did not go through this pull.
        let valid = claimed_count == claimed.len()
            && claimed_count <= self.receipt_limit
            && claimed_digest == derived
            && server.len() == claimed.len()
            && server.iter().zip(claimed.iter()).all(|(entry, claim)| {
                entry.digest == claim.digest
                    // Indexed against the server's list rather than zipped: zip truncates to the
                    // shorter side, so a claim that simply omits a member's capsule digest would
                    // compare only the digests it kept and settle valid.
                    && entry.capsule_digests.iter().enumerate().all(|(index, digest)| {
                        claim.capsule_digests.get(index) == Some(digest)
                    })
            });
        if !valid {
            let range = current
                .through_commit_ts
                .as_ref()
                .map_or_else(|| "null".to_owned(), |value| value.text().to_owned());
            facts.insert(
                "tamper".to_owned(),
                serde_json::to_value(tamper)
                    .map_err(|error| DecodeError::new(format!("tamper: {error}")))?,
            );
            self.trace(
                "receipt",
                "tampered",
                vec![format!("replica:{replica}"), format!("feedRange:>{range}")],
                Vec::new(),
                facts,
            );
            return Ok(());
        }

        let state = self.replica_mut(replica)?;
        let mut confirmed_context = std::mem::take(&mut state.confirmed_context);
        let mut confirmed_state = std::mem::take(&mut state.confirmed_state);
        let folded = fold_feed_prefix(
            &state.prefix,
            &mut confirmed_context,
            &mut confirmed_state,
            &server,
        )?;
        state.confirmed_context = confirmed_context;
        state.confirmed_state = confirmed_state;
        state.prefix = folded;
        for entry in &server {
            for member in &entry.members {
                if member.disposition != InputDisposition::Applied {
                    continue;
                }
                state.working_context.insert(member.id.clone());
                if member.effect == Effect::Value {
                    state.working_state.insert(member.id.clone());
                }
                state.ahead.remove(&member.id);
            }
        }
        let ahead = state
            .ahead
            .iter()
            .map(|id| serde_json::Value::from(id.clone()))
            .collect::<Vec<_>>();
        let prefix = state.prefix.clone();
        facts.insert(
            "throughCommitTs".to_owned(),
            prefix
                .through_commit_ts
                .as_ref()
                .map_or(serde_json::Value::Null, |value| {
                    value.text().to_owned().into()
                }),
        );
        facts.insert(
            "entryCount".to_owned(),
            prefix.entry_count.text().to_owned().into(),
        );
        facts.insert(
            "prefixDigest".to_owned(),
            prefix.prefix_digest.to_hex().into(),
        );
        facts.insert(
            "contextRoot".to_owned(),
            prefix.context_root.to_text().into(),
        );
        facts.insert(
            "stateRoot".to_owned(),
            serde_json::to_value(&prefix.state_root)
                .map_err(|error| DecodeError::new(format!("state root: {error}")))?,
        );
        facts.insert("ahead".to_owned(), ahead.into());
        let upper = page_state
            .upper_commit_ts
            .map_or_else(|| "null".to_owned(), |value| value.to_string());
        self.trace(
            "receipt",
            "advanced",
            vec![format!("replica:{replica}"), format!("feedRange:<={upper}")],
            vec![format!("replica:{replica}")],
            facts,
        );
        Ok(())
    }
}

fn flip_last_hex(value: &str) -> String {
    let mut text = value.to_owned();
    text.pop();
    text.push('0');
    text
}
