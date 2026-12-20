---
title: Shipping updates
description: Building and deploying a new version, signing the pack, and what a device on another build, a schema change or a package update does to the writes it holds.
---

An application ships in two halves: its Convex functions, deployed with `npx convex deploy`, and
its client builds (a web build, a native app binary) running on devices that update when their
users do. This page says what has to agree between the two and what happens to a device's writes
when they differ.

## Build, then deploy

Every build writes `convex/_embedded/` from the functions as
they stand ([Browser and Vite](../platform/browser.md)). Commit them and deploy them with the
functions. Each `_embedded/transport/<module>.ts` refuses an application module it was not
generated from, so a deploy of functions changed since the last build fails as Convex analyzes it:
build first, then deploy (`docs/spec/mutations/replay.yaml`, Stale).

## Signing the pack

A device runs the functions from its pack, which the build compiles. Given the developer's Ed25519
private key, a build signs the pack's manifest and writes the public half into the application's
own code; a device then verifies every pack it installs under that key before any of it runs, and
refuses one with no signature, another key's or a changed byte `EMBEDDED_DEFINITION`. A build
without a key installs its pack unverified, trusting the platform's delivery: the page's origin,
the app's code signature, a signed APK or bundle (`docs/spec/runtime/pack/signature.yaml`, Signed,
Verify, Refused, Unsigned).

| Build                                   | The key                                                                         |
| --------------------------------------- | ------------------------------------------------------------------------------- |
| Vite, Metro and the unplugin            | `pack: { signingKey }`, the PKCS #8 PEM text, read from an environment variable |
| Xcode (`PackConvexEmbedded`)            | a path to the PEM file in `CONVEX_EMBEDDED_SIGNING_KEY_FILE`                    |
| Gradle (`sh.estifanos.convex.embedded`) | `convexEmbedded { signingKeyFile.set(file("signing.pem")) }`                    |

```ts
convexEmbedded({ pack: { signingKey: process.env.CONVEX_EMBEDDED_SIGNING_KEY } });
```

The trusted key is part of the build, so changing it takes a new build of the application.

## Devices on another build

A device keeps running the build it has until its user updates it, and its writes still reach the
deployment:

- **A function the deployment no longer has.** A write an older build made through a replicated
  mutation the deployment no longer defines is refused there: its run throws
  `EMBEDDED_INVALID_ARGUMENT` with Convex's text, and the write settles `EMBEDDED_REJECTED`, kept on
  its device as a `rejected` [revision](../features/revisions.md) (`docs/spec/mutations/replay.yaml`,
  Unplaced). Keep a mutation deployed while builds that call it are in use.
- **Changed arguments or rules.** The deployment runs an older build's write with its current
  handler, which validates the arguments and decides the write as it does any other
  ([the CAS model](../architecture/cas.md)).
- **Another package version.** A device and the deployment replicate only while both were built
  from the same wire contract, which the package version decides. Until the package is released,
  any version may change it. A device whose contract differs from the deployment's reads as
  offline: replication reports `offline` with no failure and `client.protocol()` reports
  which side is behind (below), every replicated query answers from the store, the deployment's own queries, mutations and actions keep running, and
  committed writes stay queued, counted in `inflightMutations`. The socket stays open, so the deploy
  (or rollback) that brings the deployment back to the device's contract attaches it with no
  reload, as does a build of the deployment's contract opening the store
  (`docs/spec/sync/replication.yaml`, Mismatch, Unaccepted). Deploy first, then ship clients: writes
  made during a long mismatch replay as plain calls when the update empties the store (below).
  The deployment serves one contract, its own; nothing translates between two
  (`docs/spec/sync/upgrade.yaml`).
- **Another peer release.** Two devices link only while both speak one link contract, which
  digests the peer protocol and the QUIC, TLS and iroh releases under it. An iroh upgrade rotates
  it alone: devices on different releases stop linking to each other, keep their writes and keep
  syncing through the deployment (`docs/spec/sync/upgrade.yaml`, Dependency).

When a deployment first serves a new wire contract, its component clears the replication state the
older contract wrote, keeping every collaborative field's value; a device of the new release opens
an emptied store and replays its unsent writes from the outbox (below). The first device of the
release to connect, or the first hosted mutation to write a replicated row, starts the clearing;
hosted queries and mutations keep working throughout (`docs/spec/sync/reset.md`).

## Asking users to update

A device on a build the deployment no longer speaks reads as offline, which looks like a lost
connection. `client.protocol()` says which it is and which side is behind: `"current"` while the
two speak one contract; otherwise `"update"` when the deployment's release is newer, so this device
needs the new build, `"deploy"` when the device's is newer (or the deployment predates the
envelope), so the deployment needs a deploy, and `"rebuild"` when both name one release but were
built from different sources. In a browser, a tab whose store another build's tab is leading
holds the same way: `"update"` when that build's release is newer, `"tabs"` otherwise, until the
other build's tabs reload or close; nothing it was asked fails. Releases compare by the package version. `client.subscribeToProtocol(fn)`
calls `fn` with each change, as `subscribeToConnectionState` does. The notes demo shows the prompt in its
sync badge:

<!-- sample: demos/notes/lib/stance.ts -->

```ts
if (this.client.protocol() !== "current") return { kind: "outdated", links };
```

The badge reads "Update to keep syncing" while it is not `"current"`, and goes back to its usual
label once a deploy, a rollback or an update brings the two to one contract
(`docs/spec/sync/status.yaml, Protocol`). Swift publishes it as `watchProtocol()` and Kotlin as
`protocolFlow`.

## Schema changes

A new build whose schema differs migrates each device's store when its pack installs, in bounded
steps, and the install answers once the store stands on the new schema. Rows are copied into the new schema and checked against it whole.
A queued write the new schema refuses is cut, with every queued write that depends on it, and kept
as a `rejected` revision, never replayed. A row the new schema refuses fails the migration with
`EMBEDDED_STORAGE`, naming the table, the row and the remedy, and the store stays on its old schema
(`docs/spec/storage/migration.md`, Policy, Failure).

## Package updates and the store

The store's file layout belongs to the package version. A store another version laid out is emptied
when it opens, and the writes it had not yet sent survive in the outbox: files beside the store
(the store's path plus `-outbox-0`, `-outbox-1`, `-outbox-kept-0` and `-outbox-kept-1`) in a
format of their own. They are replayed into the new store: each is run on the
deployment with its current handler, as a write of no device run, and a refusal is kept as a
`rejected` revision with the plain values the write left (`docs/spec/storage/outbox.md`, Replay,
Rejected). Before the stable release (1.0) the outbox's format is not frozen: an update that
changes it empties everything at open, the outbox and its kept files included, so the device loses
its unsent writes and its local-table rows and `rejected` revisions (`docs/spec/storage/outbox.md`,
Frozen). From 1.0 every later version reads each earlier format.

From a store another version laid out, the outbox carries a write's call and its plain values,
not the rest of the store: local tables, device-only mutations, revisions only this device kept,
collaborative values and files not yet uploaded are not carried (`docs/spec/storage/outbox.md`,
Dropped). A store this version reads and the deployment reset under it (a new epoch, or a device
it forgot) keeps more: before it is emptied, its local tables, its `rejected` revisions and its
files waiting for upload go to the outbox, and the emptied store holds them again once its unsent
writes replay, but for a row the schema now refuses, which stays in the outbox
(`docs/spec/storage/outbox.md`, Kept, Restored). A store found corrupt keeps
nothing but the calls, since its bytes cannot be read. A write sent before the update
and answered after it may run twice, since the deployment does not deduplicate across the change
(`docs/spec/storage/outbox.md`, Twice). An outbox a later version wrote that this version cannot
read refuses the open `EMBEDDED_STORE_INCOMPATIBLE`; `client.reset()` deletes the store and its
outbox ([Client](./client.md#flush-close-and-reset)).

## Further reading

- [Functions](./functions.md), what a replicated write does on the device and the deployment.
- [Revisions](../features/revisions.md), how an application lists and restores a refused write.
- [Errors](../reference/errors.md), every code above.
- Convex's [schemas](https://docs.convex.dev/database/schemas) and
  [command line](https://docs.convex.dev/cli), for the deployment's side of a change.
