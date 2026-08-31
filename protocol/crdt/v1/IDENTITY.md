# Production identity contract

This document is the normative identity and retry contract for the custom CRDT engine. The fixed
identities, counter lifecycle, SHA-256-plus-length equality, outer owner, and provisional field
lineage below are ratified. They do not reinterpret the readable test codec, authorize a production
merge engine, or close the separate hosted transaction, actor-binding, attempt-nonce, restore-origin,
and production-codec gates.

## Identity widths

Version 1 uses these abstract identities:

```text
ActorIdV1  = 16 raw bytes; the all-zero value is invalid
GroupIdV1  = ActorIdV1 || counter:u64_be              // 24 bytes
OperationIdV1 = GroupIdV1 || ordinal:u8               // 25 bytes
ScalarIdV1    = OperationIdV1 || scalarOffset:u16_be  // 27 bytes
ContainerIdV1 = OperationIdV1
ElementIdV1   = OperationIdV1
NodeIdV1      = OperationIdV1
PositionIdV1  = OperationIdV1
```

The original `u16` ordinal candidate is sound but oversized. V1 permits exactly 256 operations per
group, so ordinals are exactly `0..255`; `u8` represents the complete domain and saves one byte in
every full operation reference. Increasing the atomic-operation limit requires a new protocol
version rather than unused v1 encodings. The 32,768-scalar text-operation limit likewise fits scalar
offsets `0..32767` in `u16`.

Every integer is unsigned and big-endian. The bytewise order of the fixed binary identity is the
tie-break suffix order `(actor bytes, counter, ordinal)`. Full operation priority is
`(causalHeight, actor bytes, counter, ordinal)`; `causalHeight` is one plus the greatest terminal
height in the resolved authored causal context, or zero for the empty context, and is
deliberately absent from identity bytes. Operation ordinals are derived from their position in a
canonical group and are not redundantly carried beside each operation; a reference uses the
complete fixed-width identity.

The canonical derived full-priority encoding is:

```text
PriorityKeyV1 = causalHeight:u64_be || OperationIdV1 // 33 bytes
```

Its lexicographic byte order is exactly full operation-priority order. It is derived and verified by
the engine rather than accepted as authored bytes. Packed storage and in-memory kernels may keep the
33 raw bytes; a Convex index may use those bytes only where the deployed Convex value-order contract
is proved, otherwise it uses the equivalent fixed-width 66-character lowercase hex form. The key
does not by itself make the first historical candidate the materialized winner: visibility,
retraction, ownership, and cycle eligibility must already be represented by the physical index or a
separate materialized winner before a descending first-row lookup is valid.

The equal-width aliases are distinct public brands, not interchangeable values. A dynamic
container's `containerId`, a sequence insertion's `elementId` and initial `positionId`, a tree
insertion's `nodeId` and initial `positionId`, and a move's new `positionId` are typed views of the
creating `operationId`. [`PRIMITIVES.md`](./PRIMITIVES.md) fixes which authoring call returns each
identity. `ActorIdV1` remains internal actor-session currency; the public API exposes no actor-id
setter.

An identity is scoped to one CRDT field lineage across all of its epochs. Reusing the same
bytes in another field is harmless because the field address is the storage namespace.

## Text and Convex index forms

Binary is authoritative. Lowercase fixed-width hex is the only diagnostic form:

```text
actor  a1_<32 hex>
group  g1_<32 hex>_<16 hex>
op     o1_<32 hex>_<16 hex>_<2 hex>
```

These canonical diagnostic strings belong to logs, fixtures, and internal indexes; neither public
binding accepts them as identity authority. TypeScript and Rust public identities are copy-owned,
structured-cloneable opaque `{ bytes: ArrayBuffer, key }` wrappers. The bytes are the complete
scoped binding token, not raw protocol identity bytes. `GroupId` uses `GroupTokenV1`; operation, container, element,
node, and position values use `CausalIdentityTokenV1`; `ScalarId` composes one scoped operation
token and a bounded scalar offset into its own 73-byte wrapper payload. [`BINDING.md`](./BINDING.md) registers their exact bytes and
canonical read-only `key` spellings. Comparing `key` values is public identity equality; object
reference equality is not. Construction, raw binary/text parsing, actor/counter access, and using a
key as an identity argument remain private. Bindings and the engine retain raw fixed-width bytes
internally for ordering, packed storage, and wire use.

Parsers reject uppercase, missing zero padding, alternate separators, and numeric spellings. For
Convex indexes use `actorKey` as 32 hex characters and `counterKey` as 16 hex characters, or one
48-hex `groupKey`. Fixed-width hex preserves unsigned lexical order and avoids storing the full
`u64` domain in Convex's signed `Int64`. Packed checkpoint and group formats keep raw bytes.

Convex supports first-class `ArrayBuffer` byte values, while its integer database type is signed
64-bit: [Convex data types](https://docs.convex.dev/database/types).

## Actor session lifecycle

An actor identifies one independently writing field session, not a user or device.

- Mint 16 bytes from `crypto.getRandomValues` in browsers/workers and the operating-system CSPRNG
  in Rust. Never fall back to `Math.random`; entropy failure fails closed.
- Redraw the forbidden all-zero value.
- Separate tabs, workers, and concurrent handles mint separate actors.
- Start the group counter at zero. Reserve and durably advance it before authored bytes become
  observable. A rejected or abandoned group leaves a permanent gap. Never wrap or reuse.
- A durable local writer normally reopens by restoring the actor's complete local state and next
  counter under an exclusive writer lock. Its unresolved envelopes retain their original actor and
  bytes for exact re-offer; the hosted design stores no pending group. This is the normal writer
  lifecycle, not an exceptional repair path, because same-actor visibility controls and bounded
  frontiers must survive reload.
- A writer mints a new actor when no complete durable actor state exists, when it is genuinely
  concurrent with the recovered writer, or under a later protocol version that explicitly replaces
  v1's no-retirement law.
  Actor recovery is a local-store invariant, not a public id setter and not something the host can
  infer.
- An epoch restore causes live writers to mint fresh actors. Correctness does not depend on that
  convention because epoch remains in every group and counters are never reused.

The manifest-hashed `binding/writer-identity.json` v3 fixture fixes the local durable-writer state
machine before a production store adapter exists. Writer creation commits a nonzero allocator-owned
actor with next counter zero. Counter reservation advances the durable counter in its own atomic
transition before a group can become observable; a crash after that commit leaves a gap. Publishing
the group bytes and its unresolved push envelope is one atomic transition: crashes after either
individual write but before commit expose neither, while a crash after commit reopens the exact
group identity, body bytes, byte length, and SHA-256. A clean reopen drops only the process-local
lease and recovers the same actor. A concurrent open while that lease is held mints a different
actor. The maximum `u64` counter may be reserved once; the record then carries a language-neutral
`exhausted` state which survives close/reopen, and the following reservation fails closed without
rotating actors. Restore accepts a canonical decimal `u64` epoch strictly greater than the current
epoch and starts it with a fresh actor and counter zero.

The durable record is exactly version byte, 16 actor bytes, counter-state byte, and eight big-endian
counter bytes, protected by an IEEE CRC-32 checksum. Every reopen validates the raw version, width,
actor, state, counter invariant, and checksum. Sixteen draws is an implementation constant, repeated
by the fixture only as an assertion: a valid sixteenth draw succeeds and sixteen consecutive
all-zero draws fail. A missing or malformed draw fails immediately rather than being skipped toward
a later valid draw. Complete local-store eviction has no actor evidence to recover and therefore
starts a fresh actor at counter zero. Partial
writer-record corruption fails the store closed and preserves the suspect bytes for diagnosis. If
an unresolved envelope survives while its writer record is lost, that envelope remains evidence and
the store still fails closed rather than treating the loss as complete eviction. It must not silently
reset. A byte-for-byte copied writer state can produce the same actor and counter
in two physical stores and is not locally detectable without external provenance. Equal resulting
group bytes classify as a duplicate and unequal bytes as `identityConflict`; the contract does not
claim a hosted session detector. These are reference-subject obligations, not proof that the current
Embedded store already implements the durable records or transaction boundaries.

When several durable writer records exist, internal record order deterministically reacquires each
unleased writer after reopen; neither record identity nor actor is accepted from the binding caller.
An opaque handle may reacquire only through the exact store instance that minted it; another store
or epoch refuses it even when its internal record number happens to match.
Importing an occupied same-actor group identity before local reservation never lets local authoring
overwrite it: reservation consumes the counter and authoring fails with an identity conflict.
Actor-scoped visibility also requires the target counter to be strictly below the assigning writer's
next counter. Equal and future same-actor targets are refused as non-prior even after import.

Web Crypto specifies `getRandomValues` as cryptographically strong and makes it available in
workers: [Web Crypto `getRandomValues`](https://developer.mozilla.org/en-US/docs/Web/API/Crypto/getRandomValues).

The approximate birthday-collision probability for uniform 128-bit actors is `1.47e-21` after one
billion sessions and `1.47e-15` after one trillion. A collision is nevertheless never merged
silently: an existing actor registration bound to another authenticated identity is refused, and a
colliding group identity is classified through the settlement fingerprint. Copying an actor between
two concurrent writers of the same authenticated identity is not claimed detectable by the host;
the local exclusive-writer rule forbids it, while hosted causal and identity checks still make the
resulting work converge or refuse deterministically.

Actor randomness is **not authorization**, authentication, ownership, a session identifier, or a
signature. At the first official handler-authorized CRDT apply, hosted code lazily binds exactly
`(field lineage, ActorIdV1) -> IdentityKeyV1` before speculative application. There is no hosted
authoring-session claim. V1 is authenticated-only unless a real server-minted field capability and
its revocation contract are specified. An attacker who can choose an actor is not prevented from
copying a visible id merely because it was random.

The immutable historical binding is separate from its active-writer lease. Active leases must be
bounded per client, principal, and field. Historical actor and settlement growth is the accepted
linear identity ledger for v1: it is packable and query-bounded, but it is not semantically retired
or collapsed inside a retained lineage. Lease expiry may release active quota; it cannot reassign an
actor or change exact retry classification.

Production-authored groups carry one engine-derived canonical causal-context root rather than a
caller-selected dependency-head list. Normal actor recovery prevents needless state growth, while a
known root may represent more than 64 independent writers without retirement or destructive
collection. The host accepts only roots already published for that lineage/epoch or derived by
earlier members of the same bounded bundle; an unknown arbitrary join private-aborts without a
settlement. The readable codec's 64 dependency labels remain current-oracle notation, not the
production frontier shape.

This follows the safe lifecycle shared by existing CRDTs while using a larger collision domain.
Loro uses a random 64-bit peer per editing session and warns against reusing one without its durable
counter state or in parallel: [Loro peer-id management](https://www.loro.dev/docs/concepts/peerid_management).
Yjs recommends a new client id per session and warns that concurrent reuse can permanently corrupt
a document: [Yjs FAQ](https://docs.yjs.dev/api/faq). Current Yrs uses a JavaScript-compatible
53-bit client id and a `u32` item clock: [Yrs identity source](https://docs.rs/yrs/latest/src/yrs/block.rs.html).
Those representations optimize their own item streams and interoperability; this protocol instead
identifies bounded atomic groups and their ordinal operations.

## Authenticated identity key

Custom CRDT authoring is authenticated-only in v1. Hosted code derives the principal key from the
current Convex identity exactly as follows:

```text
IdentityKeyV1 = SHA-256(
  UTF8("convex-crdt/authenticated-identity/v1\0") ||
  tokenIdentifierLength:u32_be ||
  UTF8(identity.tokenIdentifier)
)
index = "ik1_" || lowercaseHex(IdentityKeyV1)
```

`identity.tokenIdentifier` is limited to 1,024 UTF-8 bytes on this path. Equal token identifiers are
the same v1 principal; changing the provider subject or token identifier intentionally creates a new
principal. The application wrapper obtains the value from current `ctx.auth`, recomputes the digest,
and passes the package-controlled result to the isolated component, which does not inherit
`ctx.auth`. Neither client nor application code may supply an `identityKey`. Existing native
maintenance selectors may continue to accept their server-controlled identity-key spelling at their
own boundary; that does not authorize CRDT writes or become `IdentityKeyV1` input.

## Same-identity retry fingerprint

Retaining canonical group bodies forever would defeat normalized source-body deletion. V1 defines
settlement equality through this fingerprint:

```text
FingerprintV1 {
  length: u32_be,
  digest: [u8; 32]
}

digest = SHA-256(
  UTF8("convex-crdt/group-fingerprint/v1\0") ||
  length:u32_be ||
  completeCanonicalGroupBytes
)
```

The primary lookup key is `(field lineage, GroupIdV1)`. Its durable value includes fingerprint
version, length, digest, `OuterOwnerV1`, authored epoch, causal metadata, and the applied or rejected
disposition. The host recomputes the group fingerprint; a client-provided digest is never
authoritative.

`OuterOwnerV1` is a stable logical owner derived only by hosted code:

```text
digest = SHA-256(
  UTF8("convex-crdt/outer-owner/v1\0") ||
  identityKeyRaw[32] ||
  replayIdLength:u32_be ||
  UTF8(replayId)
)
index = "oo1_" || lowercaseHex(digest)
```

`identityKeyRaw` is exactly the 32-byte `IdentityKeyV1` digest and `replayId` is the stable authored
replay identity, limited to 128 UTF-8 bytes. V1 is
authenticated-only. Hosted code recomputes `OuterOwnerV1` under current authentication and never
accepts a client-claimed owner. Outer-owner equivalence is equality of the authenticated identity
and stable authored replay pair, represented by equal `OuterOwnerV1`; it is not equality of a
physical request, mutation execution, or database row. A Convex mutation settlement row id is not
the owner. `mutationId`, fingerprints, client ids, request ids, commit sequence, and settlement-row
ids are attributes or transport state, not substitute owners.

The full outer settlement is the whole-mutation idempotency record; there is no permanent outer
skeleton. The official client first atomically installs the terminal local outcome and a durable
acknowledgement intent bound to the replay id and exact full fingerprint while removing the replay
envelope from dispatchable and reoffer state. Only that intent may request authenticated hosted
compare-deletion. The hosted result distinguishes deletion, proven prior absence, and fingerprint
conflict; the client retires the intent only for the first two. This ordering makes removal an
irreversible idempotency horizon without creating a crash window in which a local envelope survives
its hosted settlement. A manually reconstructed mutation using the former replay identity after that horizon is
a new execution, whether ordinary-only or mixed with CRDT members. Exact applied groups are admitted
CRDT no-ops, exact rejected groups reproduce their stored code, and ordinary effects plus unseen
groups execute again under current authorization. A new full settlement records that execution; no
old result or insert result is reconstructed. Persistent per-group rows still retain
`OuterOwnerV1`, so deletion cannot change an established group's exact-retry or conflict
classification; this narrower property must not be described as resurrection of whole-mutation
idempotency. Before deletion, the same outer owner with a different full fingerprint is an outer
replay conflict before handler execution.

The closed equality rule is:

- same group id, identical `FingerprintV1`, and identical outer owner: reproduce the prior
  settlement;
- same group id under a different outer owner: `identityConflict`, even if bytes match;
- same group id and a different length or digest: `identityConflict`;
- unseen group id: continue canonical decoding, semantic validation, and settlement.

An application `ConvexError` creates only outer-attempt member claims and never establishes this
hosted group identity. The honest local counter remains permanently spent. The same group id in a
different outer attempt is therefore hosted-unseen, must run current authorization, and becomes
owned only if that later bundle terminally establishes a hosted group row.

Once bounded framing establishes an identity, an exact semantic decoder/validator failure not covered
by another closed disposition establishes a terminal `invalidGroup` row under that outer owner. The
durable row stores `invalidGroup`, not the exact semantic failure; its typed code/message travels only
as a bounded nonpersisted `cause`. Raw bytes that cannot establish the fixed identity create no row.

The fixed group prelude must expose a bounded identity and declared length so a known id with a
different length can settle as a conflict without allocating its body. New oversized identities
settle `limitExceeded`. Exact settled identity is checked before epoch, preserving duplicate
outcomes for old-epoch retries.

SHA-256 is selected instead of BLAKE3 because it is already implemented across this repository,
standardized, available through browser Web Crypto, and requires no additional browser/Convex Wasm
or package. Groups are capped at 256 KiB, so BLAKE3's large-input throughput does not justify another
mandatory runtime. SHA-256 is specified by
[NIST FIPS 180-4](https://csrc.nist.gov/pubs/fips/180-4/upd1/final).

SHA-256 equality is a **ratified cryptographic assumption** for all four domain-separated identity
uses in this document. Equal group fingerprints are normatively treated as equal canonical bytes;
equal `IdentityKeyV1`, `OuterOwnerV1`, and provisional-lineage digests are normatively treated as
equal preimages in their respective v1 domains. This is not a mathematical proof of byte equality. A
contract requiring proof without that assumption must retain the full preimages forever; it cannot
also claim complete source-body deletion or digest-only identities. Every algorithm and domain is
versioned so a future digest change cannot be silent.

## Epoch and ordering

Epoch is canonical group content but is not part of `GroupIdV1` or `OperationIdV1`. The order for a
delivered group is:

1. context-free `replayWrite` establishes only bounded framing, raw-length disposition, full replay
   fingerprint, fresh attempt nonce, and exact cached outer settlement;
2. at first handler-authorized CRDT apply, establish the bounded group identity and lazy authenticated
   actor binding before speculative overlay;
3. on a non-retired lineage, reproduce only an equal settled fingerprint **and outer owner**, or
   reject a conflict; a removal tombstone wins before any new or exact group admission;
4. for an unseen hosted identity, decode and validate canonical bytes;
5. compare the authored epoch with the active epoch;
6. validate exact restore-origin membership, causality, and semantics; and
7. final commit repeats sensitive classification before publishing the complete application bundle
   atomically.

Therefore an exact old-epoch retry remains the same applied or rejected settlement, a changed group
under that old id is an identity conflict, and only a previously unseen old-epoch group settles
`staleEpoch`.

Including epoch in the id would permit `(actor,counter)` reuse after restore, fragment the settlement
ledger, and complicate stable identities retained by a revision. Restore instead records the
revision's causal state as the new epoch origin while leaving its operation identities
unchanged.

Version one has no semantic actor or replica retirement. Closing a handle releases only its local
exclusive-writer lease; expiry of an active-writer lease releases only concurrency quota. Neither
event, nor elapsed time, inactivity, acknowledgement, checkpoint publication, replica eviction, or
the absence of a subscription makes unseen work impossible. An immutable hosted actor binding and
terminal group identity therefore never expire within a retained field lineage.

This is a deliberate closed decision, not an omitted garbage-collection policy. The host never
persists request group bodies; the local outbox removes its last exact copy only after a terminal
receipt. A normalized base may replace other representation bytes only when source-free
future-suffix equivalence and the registered bounded fold authorize that exact removal. It may not
discard the settlement membership, visibility facts, historical placement/scalar anchors, actor
clock, or group identity needed to admit an older replica and reproduce exact retries. Destructive
causal collapse is forbidden in v1. Superseded-epoch and detached-field removal remain the explicit
application-owned operations already registered by repository law; their tombstones prevent a
removed lineage from being silently revived.

Restore origin uses the normalized checkpoint's exact settlement-plus-sparse-clock predicate:
`settlement == applied && counter <= clock[actor]`, after lineage and epoch-root validation.
Epoch equality, a manifest label, or asserted frontier containment cannot replace that bounded
membership proof shared by canonical-tail and normalized-fact validation. Production storage and
wire integration remain gated even though the semantic rule is fixed.

## Attempt identity and provisional lineage

Authored `replayId` is stable across exact reoffer. Only the transport `requestId` and fresh secret
attempt nonce change. The nonce is bound to the full replay fingerprint, remains outside application
arguments/results/logs/durable hashes, and may be recognized only by the generated wrapper's lexical
catch. A real Convex serialization and rollback fixture must prove that application code cannot forge
that provenance.

A same-mutation inserted collaborative field has no final hosted field lineage when its group bytes
are authored by the client. `WriteCapture` invokes the real `ctx.db.insert` inside the captured child
transaction; the alias is not compensation for a deferred component insert. V1 needs the retained
provisional lineage because the client authored before that deployment-specific hosted id existed.
Its canonical preimage is:

```text
UTF8("convex-crdt/provisional-field-lineage/v1\0")
|| identityKeyRaw[32]
|| mutationIdLength:u32_be || UTF8(mutationId)
|| insertOrdinal:u32_be
|| tableLength:u32_be || UTF8(table)
|| fieldLength:u32_be || UTF8(field)
```

`identityKeyRaw` is the exact 32-byte server-derived authenticated identity digest. `mutationId` and
`table` are each limited to 128 UTF-8 bytes, `field` to 1,024 UTF-8 bytes, and `insertOrdinal` is an
unsigned `u32`. The externally indexable spelling is `pf1_` followed by the 64 lowercase hex
characters of the SHA-256 digest of the complete preimage. Length prefixes are part of the hash and
there is no delimiter-based alternative.

The hosted lineage key is an explicit sum: either the final addressed field lineage or the retained
`pf1_` provisional alias. Group and actor ledgers use that immutable sum member forever. Successful
provisional commit installs only `alias -> final field` mapping; it does not promote, copy, or rewrite
alias-keyed ledgers. Thus a prior terminal alias-keyed `invalidGroup` may coexist with a later valid
commit and remains classifiable, but that later commit must execute a matching insert whose complete
authenticated alias preimage derives the same still-unbound alias. A CRDT-only attempt cannot mint
the first mapping. The mapping is created in the same transaction that resolves the
inserted row and maps immutably to exactly one `crdtFields._id`. Mapping races serialize or roll the
attempt back; they never remap. It is retained across exact retry, later writes, revision restore,
and epoch changes and is never reassigned. A refused or rolled-back attempt creates neither mapping,
field, group, nor actor row. `clientId`, `requestId`, `replayId`, commit sequence, and the eventual
hosted row id are deliberately excluded: none is stable authored lineage currency.

Exact reoffer freezes `mutationId`, insertion ordinal, table, and field; changing any one is a new
lineage, not a retry of the alias. The first bounded page of explicit current-field `crdt.remove`
atomically marks removal and installs the non-reassignable `(alias, original field id)` tombstone.
A retained full outer settlement may still reproduce first. Otherwise the tombstone has precedence
over identity-before-epoch: current authorization runs, the complete attempt returns deterministic
nonpersisted `staleEpoch` / `bundleRejected` outer claims, and it creates no outer, group, actor,
field, or mapping row. Repeated or response-lost retries therefore cannot regrow a ledger.

Later bounded pages remove group, actor, and causal rows, then the field and live mapping, while
retaining exactly one tombstone. Identity-before-epoch applies only to non-retired lineages. Removing
only a superseded epoch retains lineage identity and the active alias. For custom structural state it
is permitted only when the active restore state is self-contained without the superseded causal
rows; otherwise removal is refused.

## Migration from readable test actors

The current semantic corpus uses readable opaque UTF-8 actor labels and orders them by UTF-8 bytes.
They are test vocabulary, not durable production identities. Do not hash labels or reinterpret the
current test byte format as production data; either would silently change priority order.

Migration of the suite should:

1. keep readable labels in semantic scenarios;
2. add an explicit label-to-16-byte table whose assigned bytes preserve each fixture's intended
   ordering;
3. make production codec vectors carry raw actor bytes only;
4. use a distinct durable production codec discriminator rather than repurposing test-only
   `CCRD/v1`; and
5. leave durable `"loro"` histories untouched, applying this identity only to new custom-CRDT
   fields.

There is no durable-data migration from the test actor contract because it has not been a production
format.

## Required fixtures

- Golden Rust, Node, and Chromium vectors for the exact binary and text forms at actor nonzero-min
  and max, counter zero and `u64::MAX`, and ordinal zero and 255.
- Rejection of zero actor, truncation, extension, uppercase/non-padded text, counter overflow, and an
  ordinal outside the decoded group's operation count.
- Bytewise identity ordering equal to the `(actor bytes, counter, ordinal)` tie-break suffix in Rust
  and TypeScript, with separate fixtures proving `causalHeight` leads full priority.
- Counter gaps across reopen; same-outer equal-fingerprint reuse as duplicate; unequal or
  different-outer reuse of an established hosted id as conflict.
- Application refusal leaving no hosted group identity, with an honest spent counter and a
  different outer forced through fresh authorization as unseen.
- Actor and next-counter recovery across close/reopen under an exclusive writer lock; distinct
  actors for concurrent sessions belonging to one user.
- Lazy actor binding only at first handler-authorized apply; active lease expiry cannot reassign a
  historical actor.
- Restore covering exact old retry, conflicting old id, unseen stale work, and fresh-session work.
- Duplicate and conflict classification after source group bodies have been removed and only the
  settlement fingerprint remains.
- Fingerprint vectors proving domain, length, epoch, and every canonical byte affect identity.
- Raw ordering for known different length, known different digest, unseen oversized input, and
  identity-before-epoch.
- An injected entropy provider that requests exactly 16 bytes, redraws the forbidden all-zero value,
  fails after exactly 16 all-zero draws, and never falls back to non-cryptographic randomness; a
  duplicate nonzero actor is handled separately by hosted actor binding and settlement collision.
- Explicit readable-label mappings that preserve all existing semantic priority winners.
- Stable authored `replayId` across attempts with fresh `requestId` and unforgeable secret nonce.
- `IdentityKeyV1` vectors for ASCII and non-ASCII token identifiers, exact 1,024/1,025-byte bounds,
  domain and length sensitivity, current-auth derivation, and refusal of caller-supplied identity.
- `OuterOwnerV1` vectors proving derivation stability across irrelevant transport metadata and
  settlement-row deletion. They prove group ownership only, not resurrection of a removed
  whole-mutation settlement. Also cover different authenticated identity, different replay,
  non-ASCII UTF-8 length, and exact 128/129-byte replay bounds.
- Exact provisional-to-final retry, collision, refusal, rollback, immutable-mapping, and restore
  vectors, including frozen/change mutation identity, every length bound, and exclusion of rotatable
  client/request identity. Hosted fixtures additionally cover alias-keyed invalid-group coexistence,
  mapping races, `crdt.remove`, an old exact retry with and without its cached outer settlement,
  nonpersisted `staleEpoch`/`bundleRejected` claims without outer or field-ledger growth, bounded
  crash/retry deletion pages, and later field reattachment without alias reuse.

## Required mutants

The suite must kill implementations that truncate actors to 53 or 64 bits, route `u64` counters
through JavaScript `number`, use little-endian integers, accept an alternative ordinal width, include
epoch in identity, reset a reused actor counter, compare decoded values instead of exact
canonical-byte fingerprints, omit the fingerprint domain or length, trust a client digest, discard
settlements during checkpoint/restore, check epoch before settled identity, accept zero actor,
ignore outer ownership, substitute a client attribute or removable mutation-row id for the
server-derived outer owner, treat an
application-refused member as hosted identity, eagerly bind an actor before handler authorization,
rotate authored `replayId` on retry, derive provisional lineage from client/request/replay/final-row
identity, promote alias-keyed ledgers to final ids, reassign a provisional alias, retain a permanent
outer skeleton, replay an acknowledged/deleted ordinary envelope, admit through a tombstone, omit a
length prefix, or use `Math.random`. It must also reject
treating SHA-256 and another algorithm as interchangeable without a fingerprint-version change.
