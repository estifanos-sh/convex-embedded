//! docs/spec/runtime/calls.yaml, Remote

use std::collections::BTreeSet;

use remote::{RemoteConfig, RemoteError, RemoteTick};

use crate::{
    Backlog, Cause, Failure, QueryRefusal, RemoteOptions, Reroot, Settlement, Tick, TickEvent,
};

impl From<RemoteError> for Failure {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(error: RemoteError) -> Self {
        Self {
            refusal: match &error {
                RemoteError::Storage(error) => error.refusal().map(str::to_owned),
                _ => None,
            },
            data: error.data().cloned(),
            ..Self::coded(error.code(), error.message())
        }
    }
}

impl TryFrom<RemoteOptions> for RemoteConfig {
    type Error = Failure;

    /// docs/spec/runtime/calls.yaml, Remote
    fn try_from(options: RemoteOptions) -> Result<Self, Failure> {
        let mut config = Self::new(remote::DeploymentUrl::parse(&options.url)?);
        if let Some(header) = options.convex_client_header {
            config.convex_client_header = remote::ConvexClientHeader::new(header)?;
        }
        if let Some(leeway) = options.auth_refresh_token_leeway_seconds {
            config.auth_refresh_token_leeway = leeway;
        }
        config.runtime = remote::RuntimeWireIdentity {
            schema_hash: options.schema_hash,
            module_graph_hash: options.module_graph_hash,
            contract_id: options.contract_id,
        };
        Ok(config)
    }
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// docs/spec/runtime/calls.yaml, Remote
fn ms(value: u64) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

impl From<storage::RetainedRevision> for Reroot {
    fn from(reroot: storage::RetainedRevision) -> Self {
        Self {
            table: reroot.table,
            id: reroot.local_document_id,
            rev_id: reroot.archived_rev_id,
        }
    }
}

impl From<remote::sync::Logged> for crate::Logged {
    fn from(logged: remote::sync::Logged) -> Self {
        Self {
            function: match logged.function {
                remote::sync::Function::Query => crate::LogFunction::Query,
                remote::sync::Function::Mutation => crate::LogFunction::Mutation,
                remote::sync::Function::Action => crate::LogFunction::Action,
            },
            path: logged.path,
            lines: logged.lines,
        }
    }
}

impl From<remote::RemoteMutationSettlement> for Settlement {
    fn from(settlement: remote::RemoteMutationSettlement) -> Self {
        Self {
            mutation_id: settlement.mutation_id,
            function_name: settlement.function,
            outcome: match settlement.outcome.as_str() {
                "applied" => crate::Outcome::Applied,
                _ => crate::Outcome::Rejected,
            },
            code: settlement.outcome.code().map(str::to_owned),
            refusal: settlement
                .outcome
                .refusal()
                .map(|refusal| refusal.code().to_owned()),
            cause: settlement.cause.map(|cause| crate::Cause {
                code: cause.code,
                message: cause.message,
            }),
            retained_revisions: settlement
                .retained_revisions
                .into_iter()
                .map(Into::into)
                .collect(),
            hosted_ms: ms(settlement.hosted_ms),
            rows: count(settlement.rows),
        }
    }
}

impl TickEvent {
    /// docs/spec/runtime/calls.yaml, Remote
    fn wire(event: remote::TickEvent) -> Option<Self> {
        Some(match event {
            remote::TickEvent::Row(_)
            | remote::TickEvent::Kept(_)
            | remote::TickEvent::Landed(_)
            | remote::TickEvent::Behind(..)
            | remote::TickEvent::Caught(..)
            | remote::TickEvent::PageBehind(_)
            | remote::TickEvent::PageCaught(_) => return None,
            remote::TickEvent::Result(key) => Self::Result { key },
            remote::TickEvent::Refusal(refusal) => Self::Refusal {
                refusal: QueryRefusal {
                    result_cache_key: refusal.result_cache_key,
                    message: refusal.message,
                    code: refusal.code,
                    refusal: refusal.refusal,
                    data: refusal.data,
                },
            },
            remote::TickEvent::Revision(revision, cause) => Self::Revision {
                reroot: revision.into(),
                cause: cause.as_str().to_owned(),
            },
            remote::TickEvent::Settlement(settlement) => Self::Settlement {
                settlement: settlement.into(),
            },
            remote::TickEvent::Diagnostic(cause) => Self::Diagnostic {
                cause: Cause {
                    code: cause.code,
                    message: cause.message,
                },
            },
            remote::TickEvent::PushError(cause) => Self::PushError { cause },
        })
    }
}

impl From<RemoteTick> for Tick {
    fn from(tick: RemoteTick) -> Self {
        let mut tables = BTreeSet::new();
        let mut rows = 0_usize;
        for event in &tick.events {
            match event {
                remote::TickEvent::Row(row) => {
                    rows += 1;
                    tables.insert(row.table.as_str());
                }
                remote::TickEvent::Revision(revision, _) => {
                    tables.insert(revision.table.as_str());
                }
                _ => {}
            }
        }
        let tables = tables.into_iter().map(str::to_owned).collect();
        Self {
            tables,
            rows_changed: count(rows),
            events: tick
                .events
                .into_iter()
                .filter_map(TickEvent::wire)
                .collect(),
            rows_applied: count(tick.rows_applied),
            pull_attempted: count(tick.pull_attempted),
            pull_changes_applied: count(tick.pull_changes_applied),
            pull_snapshots: count(tick.pull_snapshots),
            pull_diagnostics: count(tick.pull_diagnostics),
            push_accepted: count(tick.push_accepted),
            push_attempted: count(tick.push_attempted),
            push_rebases: count(tick.push_rebases),
            push_failed: count(tick.push_failed),
            pushed: count(tick.pushed),
            received: count(tick.received),
            sent: count(tick.sent),
            store_jobs: count(tick.store_jobs),
            push_hosted_ms_max: ms(tick.push_hosted_ms_max),
            stale: count(tick.stale),
            pending: tick.pending.map(|pending| Backlog {
                inflight: count(pending.inflight),
                mutations: count(pending.mutations),
                refused: count(pending.refused),
                scope: count(pending.scope),
                settlements: count(pending.settlements),
                uploads: count(pending.uploads),
                paused: pending.paused.map(crate::Paused::from),
            }),
        }
    }
}

/// docs/spec/sync/status.yaml, Paused
impl From<remote::Paused> for crate::Paused {
    fn from(paused: remote::Paused) -> Self {
        match paused {
            remote::Paused::Token => Self::Token,
            remote::Paused::Identity => Self::Identity,
        }
    }
}
