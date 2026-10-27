# Upload

How a device's file reaches the deployment, and how replays wait for it.

## Order

A record naming a file still uploading (in its arguments, a carried revision or its stored files)
waits for it however many are queued, the batch before it ending first.

## Named

A file is any string, at any depth and whatever the validator (`v.string()`, `v.any()`), that is a
minted `_storage` id the store holds an upload of (`driver/dispatch.rs`, `uploading`); others are
sent as written. A record naming a file no upload will map settles `EMBEDDED_REJECTED`, archived.

## Reserve

Uploads go through the push endpoint beside its batches on the one session; there is no upload
function. `upload` reserves by identity key, replica,
local id, sha256 and size, answering an upload URL or the file an earlier attempt bound.

## Bind

`uploaded` binds the stored file once Convex's sha256 and size match, else
`EMBEDDED_INVALID_ARGUMENT` (bound elsewhere, stored before reserving, unreserved, mismatched),
deleting nothing; the device retries later. A refused reservation (`EMBEDDED_INVALID_ARGUMENT`,
which reserving again would repeat) drops the upload, its replays settling `EMBEDDED_REJECTED`.

## One

A lane moves one file at a time: at most one unbound reservation, a new one retiring it.

## Beside

The POST runs beside the driver, never in its turn (`driver/uploads.rs`), its answer the input that
binds; it is the core's operation, holding upload, partition and claim, the host reading bytes by it
(`transfer.chunk`).

## Answer

Only its answer ends a POST: socket loss, driver end, partition move or shutdown abort downloads,
never an upload or its response.

## Provenance

A bound reservation answers a retried reserve or bind and is forgotten only by a `ctx.storage`
delete in a replicated mutation, the device's replay included; nothing else collects a bound file,
and binding waits for no row naming it.

## Elsewhere

A file deleted by anything else (a plain mutation, action, HTTP action, dashboard) keeps its
reservation, unseen by the component: a retry answers the deleted id, its row stays unscanned. There
is no quota.

## Walk

The lane walks its queue once from the front (`UploadPlace`), a POST pausing it; a failed upload
stays claimed until the walk ends, blocking none behind it, and a transient one goes to the next walk
after the reconnect clock.

## Receipt

The POST's stored file is kept with its upload before binding, so a failed binding or ended driver
leaves it first to bind, posted once; a refused binding forgets it.

## Orphan

An answer its driver no longer awaits keeps its receipt in the partition and claim it was taken under
and lets that claim go, never writing the current partition; with no driver the core takes it behind
its gate. Until it comes no session claims that upload.

## Close

A closing driver stops issuing, takes its POSTs' answers, and settles once each kept its receipt; a
failed one leaves them to the core.

## Release

Every native driver end, a caught panic included, releases its claims; a trapped browser module's go
to the store's next owner, its lease naming an ended owner.
