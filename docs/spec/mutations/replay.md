# Replay

How the deployment runs a device's batch (`embedded:push`): each record's replicated mutation, once.

## Admit

The call admits each record before it runs it (mutations/admission.md, Verdict).

## Ahead

It reads ahead the `B` of every field of each row each record reads, as it stands once the records
before merged as authored (`sequencer.prepare`): one query per `LIMITS.sequencerBatch` records, under
half of what the call holds, the next as the call reaches the last's end; the first on the push's
snapshot outside its conflicts, the rest in its transaction.

## Run

Each admitted record runs its mutation through its transport in a nested `ctx.runMutation` of its
own, under what the call has left less what settling a refusal spends (`Meter.SETTLE`).

## Transport

A mutation's transport is an internal mutation the bundler generates (`_embedded/transport/<module>`,
sync/pages.yaml, Transport): the mutation's arguments plus the reserved `embeddedTransport` (a record's
replay or a nested call's join), the same handler, and `ctx.meta.getFunctionMetadata()` answering the
mutation's own name and visibility.

## Hosted

So the mutation registers exactly the arguments and return value it declares, and a call of it no
replicated mutation runs is a hosted run.

## Internal

A record naming an internal mutation is refused `EMBEDDED_UNSUPPORTED`.

## Unknown

A record naming a function the manifest lacks (an older or newer deployment) is refused
`EMBEDDED_INVALID_ARGUMENT` with Convex's text; either refusal settles it `rejected`.

## Manifest

The push and page endpoints (`convex/embedded.ts`) hold the whole manifest, the only one a record or
page is checked against.

## Builders

A module's replicated functions run on its generated builders' manifest (`_embedded/<module>`, which
it imports `replicated` and `revisions` from, registering no function): its own functions and every
one a reference in its import closure names (`api.x.y`, `internal.x.y`, `anyApi.x.y`,
`makeFunctionReference("x:y")`).

## Computed

A chain cut by a computed segment names every function under its static part; a bare `api` or a
non-literal reference names every function.

## Reach

Nested calls are checked against that manifest, so a module's bundle changes only when its functions,
or the placements of those it reaches, do.

## Stale

A transport module refuses an application module it was not generated from (`Transport.of`), so a
deploy before regeneration fails.

## Alone

A record applies or is refused alone, and the batch commits as if its records ran back to back in
device commit order.

## Throw

A handler that throws settles its record `rejected` (`sequencer.refuse`), spending its counter so later
records are admitted.

## Budget

A later record the call's budget cannot hold, or that crosses a Convex limit, ends the call, which
answers the records it ran; a first record crossing a limit is refused `limitExceeded`.

## Prepare

A record whose admission or read-ahead throws is refused `EMBEDDED_REJECTED` (`#prepare` admits the
segment's first record alone before blaming it), and a nested fold of a batch's records stops only at
a Convex limit, so only Convex's own rollback (time, memory, conflict past retries) leaves a call
untyped.

## Rows

Each answer carries the record's settlement and every row the run wrote as the deployment holds it; a
receipt or refusal answers none.

## Truth

The replay runs the device's handler on what the deployment holds and is the truth: for plain fields
the later sync wins unless the handler reads and decides.

## Unwitnessed

No plain read is witnessed: a replay reads the deployment's whole range.

## Written

The device writes each row the answer carries (collaborative-only writes included: its plain fields,
beside the record's `follow`, each moved field's ref and seq) over its optimistic write in the
settling transaction, unless a later local write stands on the row.

## Untouched

A row the device's run wrote that the answer omits settles onto its base, the version its pages hold;
one with no base leaves the device.

## Based

A page arriving while a write of its row is queued updates the row's base, leaving the optimistic row
until the mutation settles.

## Inserts

Per table the device's inserts take the run's in order (`server/inserts.ts`): the settlement names
each by the device's ordinal, bound to its hosted id, and rows the run did not make leave in the
settling transaction.

## Extra

A row the run made beyond them is the deployment's, seeded as a hosted insert, reaching devices by
sync.

## Merged

Collaborative fields merge or Head (fields/merge.md) and never conflict; nothing is sent again.

## Deployment

A replicated function's read of a deployment-only table (a plain `defineTable`, `kind: "table"` in the
pack) is `EMBEDDED_UNSUPPORTED` with the deployment's words (`assertReplicatedTable`) on both sides; a
name in no schema is `EMBEDDED_INVALID_ARGUMENT`.
