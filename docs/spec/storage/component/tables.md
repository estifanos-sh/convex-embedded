# Tables

An app row holds only its declared fields; every piece of protocol state lives in the component.

## Protocol

The component holds each collaborative field's log, root, rendered tail, control document, pages,
nodes, ids, keys and lists by `fieldRef`, the lineage id of a row a replica inserted offline,
each replica's admission row and receipts, and its render of each held field it writes
(fields/log.yaml, Render).

## Crossed

Embedded's hot tables stay in `components.embedded`, and a write or rerun crosses into it only for
what its own writes must commit with, each crossing started through the run's one guard
(runtime/limits/transactions.yaml, Overhead, Guarded): a call into
`components.embedded` beyond the calls the same function makes without Embedded is a crossing, and
the application's own component calls, its authentication's among them, are not. A call one function of `components.embedded` makes to another, a nested query
or mutation, is a crossing too, since it runs as a function of its own.

## Schema

No app table's schema gains a field.

## Contract

The component's state is one wire contract's: a rotation clears all of it but each row's lineage and
each field's value, which it places again (sync/reset.md, Kept), so no other state one
contract wrote is read by another's code. The wire contract's identity digests the component's
tables as their schema declares them and what their columns of bytes and packed text are written as
(docs/spec/sync/contracts.yaml, Stored), so a change of their layout rotates it.
