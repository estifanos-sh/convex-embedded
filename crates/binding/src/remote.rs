//! The replication client's values across the call table: its options in, its ticks out.

use std::time::Duration;

use remote::{
    RemoteConfig, RemoteCursor, RemoteError, RemoteScope, RemoteSubscription, RemoteTick,
    RemoteTiming,
};

use crate::{
    ChangedRow, Failure, Pending, QueryRefusal, RemoteOptions, Reroot, Scope, Settlement,
    Subscription, Tick,
};

impl From<RemoteError> for Failure {
    #[cold]
    #[inline(never)]
    fn from(error: RemoteError) -> Self {
        Self(format!("[convex-embedded:{}] {error}", error.code()))
    }
}

impl TryFrom<RemoteOptions> for RemoteConfig {
    type Error = Failure;

    /// The client's configuration; the host answers its auth, when `auth` says it has one.
    fn try_from(options: RemoteOptions) -> Result<Self, Failure> {
        let mut config = Self::new(remote::DeploymentUrl::parse(&options.url)?);
        if let Some(header) = options.convex_client_header {
            config.convex_client_header = remote::ConvexClientHeader::new(header)?;
        }
        config.runtime = remote::RuntimeWireIdentity {
            schema_hash: options.schema_hash,
            module_graph_hash: options.module_graph_hash,
            contract_id: options.contract_id,
        };
        let millis = |value: Option<u32>, default: Duration| {
            value.map_or(default, |value| Duration::from_millis(u64::from(value)))
        };
        let timing = RemoteTiming::default();
        config.timing = RemoteTiming {
            receive_timeout: millis(options.receive_timeout_ms, timing.receive_timeout),
            operation_timeout: millis(options.operation_timeout_ms, timing.operation_timeout),
        };
        Ok(config)
    }
}

impl TryFrom<Scope> for RemoteScope {
    type Error = Failure;

    /// The subscriptions a host took on and let go; each query's arguments, cursor boundary and
    /// pinned end stay the JSON the deployment reads them as.
    fn try_from(scope: Scope) -> Result<Self, Failure> {
        let subscriptions = |subscriptions: Vec<Subscription>| {
            subscriptions
                .into_iter()
                .map(|subscription| {
                    Ok(RemoteSubscription {
                        pull_fn: subscription.r#fn,
                        pull_args: json(&subscription.args)?,
                        result_cache_key: subscription.result_cache_key,
                        cursor: subscription
                            .cursor
                            .map(|cursor| {
                                Ok::<_, Failure>(RemoteCursor {
                                    path: cursor.path,
                                    boundary: json(&cursor.boundary)?,
                                })
                            })
                            .transpose()?,
                        end: subscription.end.as_deref().map(json).transpose()?,
                    })
                })
                .collect::<Result<Vec<_>, Failure>>()
        };
        Ok(Self {
            hold: subscriptions(scope.hold)?,
            release: subscriptions(scope.release)?,
        })
    }
}

#[cold]
#[inline(never)]
fn unparsed(error: &storage::StorageError) -> Failure {
    RemoteError::Command(format!("scope was not a scope: {error}")).into()
}

/// The Convex value the Convex JSON `text` spells.
fn json(text: &str) -> Result<storage::Value, Failure> {
    storage::json::parse(text).map_err(|error| unparsed(&error))
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// A duration for JavaScript: exact below 49 days, the saturated bound beyond.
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
        }
    }
}

impl From<RemoteTick> for Tick {
    fn from(tick: RemoteTick) -> Self {
        Self {
            connected: tick.connected,
            changed_rows: tick
                .changed_rows
                .into_iter()
                .map(|row| ChangedRow {
                    table: row.table,
                    id: row.id,
                    fields: row.fields,
                })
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
            reconnected: tick.reconnected,
            sent: count(tick.sent),
            retained_revisions: tick
                .retained_revisions
                .into_iter()
                .map(Into::into)
                .collect(),
            settlements: tick.settlements.into_iter().map(Into::into).collect(),
            store_jobs: count(tick.store_jobs),
            store_writes: count(tick.store_writes),
            store_wait_ms: ms(tick.store_wait_ms),
            turn_ms: ms(tick.turn_ms),
            push_hosted_ms_max: ms(tick.push_hosted_ms_max),
            receive_ms: ms(tick.receive_ms),
            settle_ms: ms(tick.settle_ms),
            dispatch_ms: ms(tick.dispatch_ms),
            plan_ms: ms(tick.plan_ms),
            page_write_ms: ms(tick.page_write_ms),
            hosted_wait_ms: ms(tick.hosted_wait_ms),
            pull_error: tick.pull_error,
            push_error: tick.push_error,
            changed_results: tick.changed_results,
            refusals: tick
                .refusals
                .into_iter()
                .map(|refusal| QueryRefusal {
                    result_cache_key: refusal.result_cache_key,
                    message: refusal.message,
                })
                .collect(),
            pending: tick.pending.map(|pending| Pending {
                inflight: count(pending.inflight),
                mutations: count(pending.mutations),
                refused: count(pending.refused),
                scope: count(pending.scope),
                settlements: count(pending.settlements),
                uploads: count(pending.uploads),
            }),
        }
    }
}
