# Internal maintenance transition design

This directory records the smallest logical state machine needed to specify checkpoints, retained
roots, collection, revisions, and restoration before a production engine exists. Its fixtures use
`convex-crdt-maintenance-transition/v1` and are executed through a strict TypeScript decoder and
stateful subject. They are normative test semantics once listed by the corpus manifest; that does
not authorize a production collector where the repository policy below still prohibits one.

Every command name in this directory is **test-internal vocabulary**. It does not add a public
namespace or operation. In particular, `checkpoint`, `collect`, `replicaAdvance`,
`revisionCreate`, and `anchorCreate` are not proposed application APIs. The public maintenance
surface remains the one registered in the repository lexicon: `crdt.get`, `crdt.list`,
`crdt.remove`, `rev.create`, `rev.get`, `rev.list`, `rev.restore`, and `rev.remove`.

## Fixture shape

A maintenance transition starts in `initialEpoch` and reuses the existing container, group,
delivery-outcome, observation, and `reopen` shapes. It adds one step:

```ts
type MaintenanceStep = {
  type: "maintain";
  command: MaintenanceCommand;
  expected: MaintenanceOutcome;
};
```

The command union is intentionally logical rather than storage-shaped:

```ts
type Frontier = string[]; // a sorted causal antichain of group ids in fixtures

type MaintenanceCommand =
  | { kind: "checkpoint"; id: string; through: Frontier }
  | {
      kind: "replicaAdvance";
      replica: string;
      epoch: string;
      checkpoint: string;
      frontier: Frontier;
    }
  | { kind: "revisionCreate"; revision: string }
  | { kind: "revisionRemove"; revision: string }
  | {
      kind: "anchorCreate";
      anchor: string;
      containerId: string;
      token: string;
      side: "before" | "after";
    }
  | { kind: "anchorRemove"; anchor: string }
  | { kind: "collect"; checkpoint: string; through: Frontier }
  | { kind: "restore"; revision: string; nextEpoch: string };
```

Outcomes are closed for these cases:

```ts
type RetentionRoot =
  | `replica:${string}`
  | `visibility:${string}:${string}`
  | `revision:${string}`
  | `anchor:${string}`
  | `pending:${string}`;

type MaintenanceOutcome =
  | { status: "applied" }
  | { status: "duplicate" }
  | { status: "collected"; retained: RetentionRoot[] }
  | { status: "restored"; from: string; to: string }
  | {
      status: "rejected";
      code:
        | "anchorUnavailable"
        | "checkpointMissing"
        | "frontierUnavailable"
        | "frontierRegression"
        | "revisionActive"
        | "revisionMissing"
        | "staleEpoch";
    };
```

Arrays named `through`, `frontier`, and `retained` use ascending UTF-8 order. The strict decoder
rejects duplicates, non-antichain frontiers, unknown group ids where the command requires known
history, and unknown fields.

`frontierUnavailable` is the closed execution outcome when `checkpoint.through` or
`replicaAdvance.frontier` names a corpus group that is known to the fixture decoder but has not
been applied or carried by the active checkpoint. The command makes no durable change. This is
distinct from `checkpointMissing`, which means the named checkpoint identity does not exist.

## Durable logical state

A fresh conformance subject persists at least the current epoch, live and pending groups, the
settlement ledger, immutable checkpoints, the active checkpoint, replica records, revision roots,
and durable anchors. Every ordinary group remains a permanent visibility target for its actor in
the retained lineage. `reopen` constructs a fresh subject from a clone of only that durable state.

The logical oracle models a checkpoint as the full causal groups covered by its frontier. `collect`
only relocates those groups into `baseGroups`; it does not normalize them or prove that their source
payloads can be removed. This deliberately preserves every stable scalar, element, node, placement,
tombstone, dormant contribution, and topological relation needed by a legal future suffix or a
retained root, but it is not a proposed storage representation. A visible JSON value is not a
checkpoint. Losing placements remain anchors.

Advancing a same-epoch checkpoint does not invent causality for an offline author. In this readable
logical oracle, a delivered group follows the immutable epoch origin plus the test-only dependency
frontier it names; production `CGRP/v1` carries one `authorContextRoot` instead. A readable
dependency covered by a checkpoint remains satisfied after its group payload is collected. The settlement
ledger separately retains the group's identity, canonical digest, causal height, and exact applied
or rejected outcome.

Delivery checks identity before epoch. Thus identical retries of old applied or rejected
groups reproduce their settlement, a different canonical value under the same identity is always
`identityConflict`, and only a previously unseen old-epoch group settles as `staleEpoch`.

## Retention and collection

Replica records are explicit epoch-scoped membership and monotonic acknowledgement records. V1 has
no semantic retirement command: acknowledgement, close, lease expiry, inactivity, or an application
policy cannot remove a replica record or prove unseen authored work absent. Every ordinary group and
visibility fact remains retained for the field lineage, so a later same-actor
`groupVisibilityAssign` can still target any causally prior ordinary group. The strict fixture
decoder rejects the removed `replicaRetire` and `visibilityHorizon` command tags and the removed
`visibilityExpired` disposition.

A revision is an immutable self-contained snapshot root of the Convex document after-image and its
matching CRDT state. The one-field fixture is the smallest witness, not a relaxation of that
whole-document requirement. A revision pins its own snapshot manifest, identity catalog, and
shards; it need not pin every operation payload used to construct them. `revisionRemove` unlinks a
non-active draft root, and does not itself collect bytes.

A durable anchor pins an exact stable token and affinity. The draft does not translate anchors.
Translation is a later algorithm choice that would require relational suffix tests proving identical
resolution across retraction, visibility changes, and collection.

The durable token set is closed: sequence insert/move position operation ids, tree insert/move
position operation ids, and text scalar ids (`<textInsert operation id>/<Unicode scalar offset>`).
Container values, register assignments, retractions, visibility controls, bare text-insert operation
ids, and out-of-range scalar ids are not stable positions and reject as `anchorUnavailable`.

`collect` is an explicit logical test event, not a public or currently authorized internal command.
It moves covered groups out of the oracle's live tail while preserving the published logical
checkpoint, settlement ledger, and every item required by a reported retention root. It does not
remove causal group payload from the oracle. A second checkpoint is required after roots are
released before their previously retained material becomes logically collectible. The `retained`
result reports semantic roots, not storage rows or byte counts; physical layout is deliberately
outside the protocol.

## Restore and epochs

`restore` atomically switches one small epoch-root pointer to the named revision snapshot. The
revision remains retained. It never reauthors, translates, or partially imports old operations. The
snapshot stores its causal frontier as the new epoch's immutable origin. In the readable logical
oracle, every group first authored in the new epoch has an implicit edge to every group in that
origin frontier. Production represents the same authored cut in its scope-bound context root, not a
stored dependency array. The logical edge does not change group identity and is reconstructed from
the durable epoch root after every reopen. Thus every new-epoch suffix is strictly after the
restored after-image and may reference stable identities carried by it without declaring
cross-epoch dependencies.

The pointer switch makes every old pending group inert without scanning it. The next delivery of an
old pending group settles it stale; a later retry reproduces that rejection. Previously settled old
groups continue to reproduce their ledger outcome. This lazy rule is required for a bounded Convex
transaction.

Snapshot construction and physical deletion may require internal bounded pages, immutable candidate
manifests, and a final compare-and-swap publication. Those are hosted storage algorithms, not this
logical command surface. No public request/status/cancellation system follows from these fixtures.

## Production repository-policy blocker

Passing these fixtures does not authorize production active-epoch causal collection. The repository
lexicon currently says that true causal GC is private, only explicit application calls may start the
registered destructive maintenance operations, and the internal in-push fold may remove one
redundant checkpoint but no causal effect. A production collector that removes active-epoch
causal payloads therefore requires an explicit policy-law change. Until then, implementation may
only reclaim state made unreachable by an already authorized operation such as `crdt.remove` or
`rev.remove`.

Automatic collection because of time, lease age, byte count, write count, a cron, a timer, or a
scheduler remains prohibited in either design.
