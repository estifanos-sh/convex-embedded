# Ids

Ids are opaque and scoped to one field.

## Writer

A namespace byte and a 16-byte author: `0x01` a replica's, `0x02` the deployment's.

## Owner

A replica writes every field as one writer, `0x01 ‖ H(author, lp(replicaId))` cut to 16 bytes, which
names no deployment, so a store authors before it learns one.

## Counter

A replica's one counter numbers its records and its one clock names the scalars and items they mint,
across its fields; an `Id` is the writer and that clock, minted in order from the record's `clock`.

## Deployment

`0x02` writers name Head outcomes, hosted writes, drops and cycle reverts; no replica writes as one.

## Root

A replica's owner is its root, the replica id its partition was first minted with, kept by a
reclaim's fresh replica; a push carries both (`replicaId`, `replicaRoot`).

## Prefix

The first insert under an id prefix binds it to the inserter's owner (`minters`); a replay claiming
an id under another owner's prefix, or another row's lineage or counter, is
`EMBEDDED_INVALID_ARGUMENT`. A reclaim's moved records insert under the replica's own prefixes, and two
signed-out replicas never share a writer or owner.

## Expected

A path names a nested container for life (a map key, list item or tree node). Every op carries the
ids it expects (an insert's or placement's left neighbour; a delete's, mark's or retraction's first
and last; an unplace's target) and applies only where they hold, never by position.

## Containers

A document's nested containers are its schema's, made with the field; an item's or node's is made by
the op placing it, under its id, and kept for the field's life, its item retracted or not.

## Mismatch

Ids that do not hold, or an edit naming a container or item the state lacks, is `EMBEDDED_INVARIANT`:
a device's feed page writes nothing and installs a snapshot; a deployment batch places nothing and
reruns its field half as large down to one record, which stays queued with its field's later records.

## Widths

A writer is 17 bytes; a record is its writer and counter, a scalar, item or node its writer and
clock, 25 bytes each, no ordinal or offset. An item's or node's `_id` is those bytes in unpadded
base64url, written back only as read.

## Spelled

A message (a record's field, an entry, a step, a text's lists) spells an id as its writer's slot, the
writer's 17 bytes only at first mention, and its clock less the last of that writer spelled; the id
is unchanged, each message reads alone, and a key keeps all 25 bytes.
