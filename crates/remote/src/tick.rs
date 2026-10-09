#[cfg(feature = "testkit")]
use serde::{ser::SerializeMap, Serialize, Serializer};
use storage::RetainedRevision;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "testkit", derive(Serialize))]
pub struct RemotePending {
    pub inflight: usize,
    pub mutations: usize,
    /// Subscriptions whose latest result the store refused; they are held, not owed, until the
    /// deployment publishes a different result.
    pub refused: usize,
    pub scope: usize,
    pub settlements: usize,
    pub uploads: usize,
}

impl RemotePending {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inflight == 0
            && self.mutations == 0
            && self.scope == 0
            && self.settlements == 0
            && self.uploads == 0
    }
}

/// A terminal replay meaning that is safe to surface outside the remote driver.
///
/// `Rebase` is intentionally absent: it leaves the durable envelope pending and is not a
/// settlement. A rejected verdict carries only the server's closed rejection code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteMutationOutcome {
    Applied,
    Rejected(crate::push::RejectionCode),
}

impl RemoteMutationOutcome {
    /// The terminal meaning of a hosted verdict, or `None` for a rebase, which settles nothing.
    pub(crate) fn settled(verdict: crate::push::PushVerdict) -> Option<Self> {
        match verdict {
            crate::push::PushVerdict::Applied => Some(Self::Applied),
            crate::push::PushVerdict::Rejected(code) => Some(Self::Rejected(code)),
            crate::push::PushVerdict::Rebase => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Rejected(_) => "rejected",
        }
    }

    /// The law an inadmissible append broke, apart from the code that says it was one.
    #[must_use]
    pub const fn refusal(self) -> Option<storage::Refusal> {
        match self {
            Self::Rejected(crate::push::RejectionCode::Inadmissible(refusal)) => Some(refusal),
            Self::Applied | Self::Rejected(_) => None,
        }
    }

    #[must_use]
    pub fn code(self) -> Option<&'static str> {
        match self {
            Self::Applied => None,
            Self::Rejected(code) => Some(code.as_str()),
        }
    }
}

/// Longest cause message that may leave the driver. A hosted application error is untrusted text
/// of unbounded length; a device diagnostic must stay small enough to carry on every tick.
const CAUSE_MESSAGE_MAX: usize = 512;

/// Why one replay was rejected before an `embedded:push` settlement.
///
/// This is a bounded, live-only diagnostic. It is deliberately not persisted and never enters the
/// settlement wire shape, which stays closed to `code` alone (see `push::decode_push_failure`) —
/// the durable disposition remains `EMBEDDED_REJECTED`. Without it a thrown hosted error is
/// indistinguishable from every other rejection once it reaches the device.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "testkit", derive(Serialize))]
pub struct RemoteMutationCause {
    #[cfg_attr(feature = "testkit", serde(skip_serializing_if = "Option::is_none"))]
    pub code: Option<String>,
    /// Bounded by [`CAUSE_MESSAGE_MAX`] at construction.
    pub message: String,
}

impl RemoteMutationCause {
    pub(crate) fn new(code: Option<&str>, message: &str) -> Self {
        Self {
            code: code.map(str::to_owned),
            message: bounded_cause(message),
        }
    }

    /// The single-line form carried on [`RemoteTick::push_error`].
    #[must_use]
    pub fn describe(&self) -> String {
        match &self.code {
            Some(code) => format!("{code}: {}", self.message),
            None => self.message.clone(),
        }
    }
}

/// Bound one untrusted single-line failure message before it rides on a tick.
pub(crate) fn bounded_cause(message: &str) -> String {
    if message.len() <= CAUSE_MESSAGE_MAX {
        return message.to_owned();
    }
    let mut end = CAUSE_MESSAGE_MAX;
    while end > 0 && !message.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &message[..end])
}

/// One terminal mutation settlement produced after its local durable transaction commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMutationSettlement {
    pub mutation_id: String,
    pub function: String,
    pub outcome: RemoteMutationOutcome,
    /// Bounded diagnostic for a rejection the server never described in a settlement.
    pub cause: Option<RemoteMutationCause>,
    pub retained_revisions: Vec<RetainedRevision>,
    /// Milliseconds between dispatching the push and observing its verdict.
    pub hosted_ms: u64,
}

/// A retained revision as every host reads it: the local row and the revision that displaced it.
#[cfg(feature = "testkit")]
struct Reroot<'a>(&'a RetainedRevision);

#[cfg(feature = "testkit")]
impl Serialize for Reroot<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry("table", &self.0.table)?;
        map.serialize_entry("id", &self.0.local_document_id)?;
        map.serialize_entry("revId", &self.0.archived_rev_id)?;
        map.end()
    }
}

#[cfg(feature = "testkit")]
fn reroots<S: Serializer>(
    revisions: &[RetainedRevision],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(revisions.iter().map(Reroot))
}

#[cfg(feature = "testkit")]
impl Serialize for RemoteMutationSettlement {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("hostedMs", &self.hosted_ms)?;
        map.serialize_entry("mutationId", &self.mutation_id)?;
        map.serialize_entry("functionName", &self.function)?;
        map.serialize_entry("outcome", self.outcome.as_str())?;
        map.serialize_entry(
            "retainedRevisions",
            &self
                .retained_revisions
                .iter()
                .map(Reroot)
                .collect::<Vec<_>>(),
        )?;
        if let Some(code) = self.outcome.code() {
            map.serialize_entry("code", code)?;
        }
        if let Some(refusal) = self.outcome.refusal() {
            map.serialize_entry("refusal", refusal.code())?;
        }
        if let Some(cause) = &self.cause {
            map.serialize_entry("cause", cause)?;
        }
        map.end()
    }
}

/// A replicated query refused on its own, or cleared of its refusal: reported on that query's
/// watch, never as the connection's state.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "testkit", derive(Serialize))]
#[cfg_attr(feature = "testkit", serde(rename_all = "camelCase"))]
pub struct QueryRefusal {
    pub result_cache_key: String,
    /// Why it is refused, or `None` once it answers again.
    #[cfg_attr(feature = "testkit", serde(skip_serializing_if = "Option::is_none"))]
    pub message: Option<String>,
}

/// A row one turn changed: the whole row when `fields` is empty, else only those collaborative
/// fields of it, which moves none of its index keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "testkit", derive(Serialize))]
pub struct ChangedRow {
    pub table: String,
    pub id: String,
    pub fields: Vec<String>,
}

impl ChangedRow {
    /// Every row `commit` wrote or deleted, whole.
    pub(crate) fn committed(commit: &storage::CommitResult) -> impl Iterator<Item = Self> + '_ {
        commit.rows.iter().map(|row| Self {
            table: row.table.clone(),
            id: row.document_id.clone(),
            fields: Vec::new(),
        })
    }
}

/// What one driver turn did, reported to the host once the turn's durable work has committed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "testkit", derive(Serialize))]
#[cfg_attr(feature = "testkit", serde(rename_all = "camelCase"))]
pub struct RemoteTick {
    /// Transport connectivity transition observed by the native actor.
    #[cfg_attr(feature = "testkit", serde(skip_serializing_if = "Option::is_none"))]
    pub connected: Option<bool>,
    /// The rows the turn changed, each named so a reader of others is not run again.
    pub changed_rows: Vec<ChangedRow>,
    pub rows_applied: usize,
    pub pull_attempted: usize,
    pub push_accepted: usize,
    pub push_attempted: usize,
    /// Server messages the transport delivered this tick. It counts transport frames only: rows a
    /// page write applied are reported by `rows_applied`, `pull_changes_applied` and
    /// `pull_snapshots`, never here.
    pub received: usize,
    pub reconnected: bool,
    /// Durable replays the server applied and the local store settled this tick. It counts the
    /// push lane's completed work only: a pull that sweeps projections out of a narrowed
    /// membership set is reported by `rows_applied` and `pull_snapshots`, never here.
    pub pushed: usize,
    /// Replays the server rejected this tick; skipped so one poison record cannot wedge the pump.
    pub push_failed: usize,
    /// Push calls whose merge witness must be refreshed before replay can continue.
    pub push_rebases: usize,
    /// Local after-images retained because an authoritative row displaced them.
    #[cfg_attr(feature = "testkit", serde(serialize_with = "reroots"))]
    pub retained_revisions: Vec<RetainedRevision>,
    /// Ordered terminal mutation settlements produced by durable local transactions this tick.
    pub settlements: Vec<RemoteMutationSettlement>,
    pub sent: usize,
    pub store_jobs: usize,
    pub store_writes: usize,
    /// Milliseconds the actor spent blocked on store jobs this tick.
    pub store_wait_ms: u64,
    /// Wall milliseconds from the start of the actor turn to its release.
    pub turn_ms: u64,
    /// Longest hosted round trip among the settlements this tick.
    pub push_hosted_ms_max: u64,
    /// Actor milliseconds spent receiving and decoding transport frames this tick.
    pub receive_ms: u64,
    /// Actor milliseconds spent writing settlements this tick.
    pub settle_ms: u64,
    /// Actor milliseconds spent arbitrating, preparing, and sending pushes this tick.
    pub dispatch_ms: u64,
    /// Actor milliseconds spent planning changed subscription results this tick.
    pub plan_ms: u64,
    /// Milliseconds the actor waited on page writes (the async store lane) this tick.
    pub page_write_ms: u64,
    /// Milliseconds the turn parked on the deployment this tick: a new subscription's first
    /// result, or the upload lane's round trip. Pushes and progress reports never park a turn.
    pub hosted_wait_ms: u64,
    /// `RowChange` events applied from the remote pull stream this tick.
    pub pull_changes_applied: usize,
    /// Complete membership snapshots committed this tick.
    pub pull_snapshots: usize,
    /// Subscriptions this tick that failed permanently (non-transiently) — a retained result whose
    /// checkpoint manifest is incompatible, corrupt, or unsatisfiable, or a hosted cursor boundary
    /// the deployment has evicted. Each is reported once and then held without re-attempt until the
    /// input that produced it changes, so one bad subscription cannot hot-loop the one-shot pull lane
    /// (the remote protocol "reports a diagnostic, and does not silently choose or delete either").
    pub pull_diagnostics: usize,
    /// First permanent pull-application failure observed in this merged tick.
    #[cfg_attr(feature = "testkit", serde(skip_serializing_if = "Option::is_none"))]
    pub pull_error: Option<String>,
    /// First rejected replay cause observed in this merged tick, as `code: message`.
    #[cfg_attr(feature = "testkit", serde(skip_serializing_if = "Option::is_none"))]
    pub push_error: Option<String>,
    /// Retained-result cache keys whose entry this tick durably rewrote (Cut 7 §5). These watches
    /// are table-invisible by construction — a scalar/aggregate/transformed result changed server-side
    /// with no member/projection row — so the runtime reruns them by key, bypassing table invalidation.
    pub changed_results: Vec<String>,
    /// Replicated queries whose refusal this tick began or ended, the latest per query last.
    pub refusals: Vec<QueryRefusal>,
    /// Authoritative durable and actor-owned work remaining after this turn.
    #[cfg_attr(feature = "testkit", serde(skip_serializing_if = "Option::is_none"))]
    pub pending: Option<RemotePending>,
}

impl RemoteTick {
    pub(crate) fn has_observable_progress(&self) -> bool {
        !self.changed_rows.is_empty()
            || self.connected.is_some()
            || self.rows_applied > 0
            || self.push_accepted > 0
            || self.push_failed > 0
            || self.push_rebases > 0
            || self.pushed > 0
            || !self.retained_revisions.is_empty()
            || !self.settlements.is_empty()
            || self.pull_changes_applied > 0
            || self.pull_snapshots > 0
            || self.pull_diagnostics > 0
            || !self.changed_results.is_empty()
            || !self.refusals.is_empty()
            || self.reconnected
            || self.store_writes > 0
    }

    pub(crate) fn merge(&mut self, other: Self) {
        self.changed_rows.extend(other.changed_rows);
        for key in other.changed_results {
            if !self.changed_results.contains(&key) {
                self.changed_results.push(key);
            }
        }
        self.refusals.extend(other.refusals);
        self.rows_applied += other.rows_applied;
        if other.connected.is_some() {
            self.connected = other.connected;
        }
        self.pull_attempted += other.pull_attempted;
        self.push_accepted += other.push_accepted;
        self.push_attempted += other.push_attempted;
        self.received += other.received;
        self.reconnected |= other.reconnected;
        self.pushed += other.pushed;
        self.push_failed += other.push_failed;
        self.push_rebases += other.push_rebases;
        self.retained_revisions.extend(other.retained_revisions);
        self.settlements.extend(other.settlements);
        self.sent += other.sent;
        self.store_jobs += other.store_jobs;
        self.store_writes += other.store_writes;
        self.store_wait_ms += other.store_wait_ms;
        self.turn_ms += other.turn_ms;
        self.push_hosted_ms_max = self.push_hosted_ms_max.max(other.push_hosted_ms_max);
        self.receive_ms += other.receive_ms;
        self.settle_ms += other.settle_ms;
        self.dispatch_ms += other.dispatch_ms;
        self.plan_ms += other.plan_ms;
        self.page_write_ms += other.page_write_ms;
        self.hosted_wait_ms += other.hosted_wait_ms;
        self.pull_changes_applied += other.pull_changes_applied;
        self.pull_snapshots += other.pull_snapshots;
        self.pull_diagnostics += other.pull_diagnostics;
        if self.pull_error.is_none() {
            self.pull_error = other.pull_error;
        }
        if self.push_error.is_none() {
            self.push_error = other.push_error;
        }
        if other.pending.is_some() {
            self.pending = other.pending;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        QueryRefusal, RemoteMutationOutcome, RemoteMutationSettlement, RemotePending, RemoteTick,
    };

    #[test]
    fn pending_is_empty_only_when_every_lane_is_clear() {
        assert!(RemotePending::default().is_empty());
        assert!(!RemotePending {
            mutations: 1,
            ..RemotePending::default()
        }
        .is_empty());
        assert!(!RemotePending {
            inflight: 1,
            ..RemotePending::default()
        }
        .is_empty());
        assert!(!RemotePending {
            scope: 1,
            ..RemotePending::default()
        }
        .is_empty());
        assert!(!RemotePending {
            settlements: 1,
            ..RemotePending::default()
        }
        .is_empty());
        assert!(!RemotePending {
            uploads: 1,
            ..RemotePending::default()
        }
        .is_empty());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn result_only_settlement_is_observable_without_network_chatter() {
        assert!(RemoteTick {
            push_accepted: 1,
            ..RemoteTick::default()
        }
        .has_observable_progress());
        assert!(!RemoteTick {
            received: 1,
            sent: 1,
            ..RemoteTick::default()
        }
        .has_observable_progress());
        assert!(RemoteTick {
            pushed: 1,
            ..RemoteTick::default()
        }
        .has_observable_progress());
    }

    #[test]
    fn a_refusal_only_tick_is_observable_and_merges_in_order() {
        let refusal = |message: Option<&str>| QueryRefusal {
            result_cache_key: "result".to_owned(),
            message: message.map(str::to_owned),
        };
        let mut tick = RemoteTick {
            refusals: vec![refusal(Some("refused"))],
            ..RemoteTick::default()
        };
        assert!(tick.has_observable_progress());
        tick.merge(RemoteTick {
            refusals: vec![refusal(None)],
            ..RemoteTick::default()
        });
        assert_eq!(tick.refusals, [refusal(Some("refused")), refusal(None)]);
    }

    #[test]
    fn store_write_only_ticks_are_observable_and_additive() {
        assert_eq!(RemoteTick::default().store_writes, 0);
        assert_eq!(
            RemoteTick {
                store_writes: 2,
                ..RemoteTick::default()
            },
            RemoteTick {
                store_writes: 2,
                ..RemoteTick::default()
            }
        );
        let mut tick = RemoteTick {
            store_writes: 2,
            ..RemoteTick::default()
        };
        assert!(tick.has_observable_progress());
        tick.merge(RemoteTick {
            store_writes: 3,
            ..RemoteTick::default()
        });
        assert_eq!(tick.store_writes, 5);
    }

    #[test]
    fn settlements_merge_in_completion_order() {
        let first = RemoteMutationSettlement {
            mutation_id: "first".to_owned(),
            function: "documents:write".to_owned(),
            outcome: RemoteMutationOutcome::Applied,
            cause: None,
            retained_revisions: Vec::new(),
            hosted_ms: 0,
        };
        let second = RemoteMutationSettlement {
            mutation_id: "second".to_owned(),
            function: "documents:write".to_owned(),
            outcome: RemoteMutationOutcome::Rejected(crate::push::RejectionCode::Rejected),
            cause: None,
            retained_revisions: Vec::new(),
            hosted_ms: 0,
        };

        let mut tick = RemoteTick {
            settlements: vec![first],
            ..RemoteTick::default()
        };
        tick.merge(RemoteTick {
            settlements: vec![second],
            ..RemoteTick::default()
        });

        assert_eq!(
            tick.settlements
                .iter()
                .map(|settlement| settlement.mutation_id.as_str())
                .collect::<Vec<_>>(),
            ["first", "second"]
        );
    }

    #[test]
    fn the_latest_explicit_connectivity_transition_wins_a_merge() {
        let mut tick = RemoteTick {
            connected: Some(true),
            ..RemoteTick::default()
        };
        tick.merge(RemoteTick {
            connected: Some(false),
            ..RemoteTick::default()
        });
        assert_eq!(tick.connected, Some(false));

        // A default tick carries `None`, which is the absence of a transition rather than a
        // transition to unknown: it must not erase the one already recorded.
        tick.merge(RemoteTick::default());
        assert_eq!(tick.connected, Some(false));
    }

    #[test]
    fn the_wire_tick_omits_absent_transitions_and_names_settlement_codes() {
        let tick = serde_json::json!(RemoteTick::default());
        for absent in ["connected", "pending", "pullError", "pushError"] {
            assert!(tick.get(absent).is_none(), "{absent}");
        }
        assert_eq!(tick["settlements"], serde_json::json!([]));
        let tick = serde_json::json!(RemoteTick {
            connected: Some(false),
            pending: Some(RemotePending {
                mutations: 3,
                ..RemotePending::default()
            }),
            settlements: vec![RemoteMutationSettlement {
                mutation_id: "m".to_owned(),
                function: "documents:write".to_owned(),
                outcome: RemoteMutationOutcome::Rejected(crate::push::RejectionCode::Rejected),
                cause: Some(super::RemoteMutationCause::new(None, "refused")),
                retained_revisions: vec![storage::RetainedRevision {
                    table: "documents".to_owned(),
                    local_document_id: "documents|local".to_owned(),
                    archived_rev_id: "rev:archived".to_owned(),
                }],
                hosted_ms: 4,
            }],
            ..RemoteTick::default()
        });
        assert_eq!(tick["connected"], false);
        assert_eq!(tick["pending"]["mutations"], 3);
        assert_eq!(
            tick["settlements"][0],
            serde_json::json!({
                "hostedMs": 4,
                "mutationId": "m",
                "functionName": "documents:write",
                "outcome": "rejected",
                "code": "EMBEDDED_REJECTED",
                "cause": { "message": "refused" },
                "retainedRevisions": [{ "table": "documents", "id": "documents|local", "revId": "rev:archived" }],
            })
        );
    }

    #[test]
    fn terminal_settlement_keeps_its_own_retained_revisions() {
        let revision = storage::RetainedRevision {
            table: "documents".to_owned(),
            local_document_id: "documents|local".to_owned(),
            archived_rev_id: "rev:archived".to_owned(),
        };
        let settlement = RemoteMutationSettlement {
            mutation_id: "mutation".to_owned(),
            function: "documents:write".to_owned(),
            outcome: RemoteMutationOutcome::Rejected(crate::push::RejectionCode::Rejected),
            cause: None,
            retained_revisions: vec![revision.clone()],
            hosted_ms: 0,
        };

        assert_eq!(settlement.retained_revisions, [revision]);
    }

    #[test]
    fn an_admission_refusal_reaches_the_host_as_its_typed_law() {
        let settlement = |outcome| RemoteMutationSettlement {
            mutation_id: "m".to_owned(),
            function: "documents:write".to_owned(),
            outcome,
            cause: None,
            retained_revisions: Vec::new(),
            hosted_ms: 0,
        };
        let refused = serde_json::to_value(settlement(RemoteMutationOutcome::Rejected(
            crate::push::RejectionCode::Inadmissible(storage::Refusal::LimitExceeded),
        )))
        .expect("settlement serializes");
        assert_eq!(refused["outcome"], "rejected");
        assert_eq!(refused["code"], "EMBEDDED_INADMISSIBLE");
        assert_eq!(refused["refusal"], "limitExceeded");
        let denied = serde_json::to_value(settlement(RemoteMutationOutcome::Rejected(
            crate::push::RejectionCode::Rejected,
        )))
        .expect("settlement serializes");
        assert_eq!(denied["code"], "EMBEDDED_REJECTED");
        assert!(denied.get("refusal").is_none());
    }
}
