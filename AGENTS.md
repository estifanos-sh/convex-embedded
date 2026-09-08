- don't run the dev server, that is manually handled by another proccess
- we use vp and pnpm

--- project-doc ---

<!--VITE PLUS START-->

# Using Vite+, the Unified Toolchain for the Web

This project is using Vite+, a unified toolchain built on top of Vite, Rolldown, Vitest, tsdown, Oxlint, Oxfmt, and Vite Task. Vite+ wraps runtime management, package management, and frontend tooling in a single global CLI called `vp`. Vite+ is distinct from Vite, and it invokes Vite through `vp dev` and `vp build`. Run `vp help` to print a list of commands and `vp <command> --help` for information about a specific command.

Docs are local at `node_modules/vite-plus/docs` or online at https://viteplus.dev/guide/.

## Built-in Commands vs Scripts

`vp <name>` runs a built-in command. `vp run <name>` runs a `package.json` script or a `vite.config.ts` task. Scripts cannot overwrite built-ins, so `vp dev` and `vp run dev` may do different things. Check `package.json` and `vite.config.ts` first, and run `vp run <name>` when the project defines a script or task with that name.

## Tool Versions

Run `vp toolchain` to show versions and relationships in the active Vite+
release. Add a tool name to select part of the graph. For example, run
`vp toolchain vite`. Use `--global` to ignore the local `vite-plus` package. Use
`vp why <package>` to show the package-manager dependency graph.

## Review Checklist

- [ ] Run `vp install` after pulling remote changes and before getting started.
- [ ] Run `vp check` and `vp test` to format, lint, type check and test changes.
- [ ] Check if there are `vite.config.ts` tasks or `package.json` scripts necessary for validation, run via `vp run <script>`.
- [ ] If setup, runtime, or package-manager behavior looks wrong, run `vp env doctor` and include its output when asking for help.

<!--VITE PLUS END-->

## Lexicon — API vocabulary for @estifanos-sh/convex-embedded

This section is the authoritative naming and shape contract for public APIs,
component functions, storage interfaces, and bindings. Read it before adding or
renaming a public function, validator, argument, return field, or namespace.
Deviating from it requires updating this section in the same change. <!-- law:lexicon-authority -->

Convex API names, platform APIs, generated files, external protocols, and
tool-required configuration keep their native spellings. Embedded does not force
one vocabulary across architectural boundaries. <!-- law:native-spellings -->

### Public entity verbs

Public client APIs, server facades, and app-facing component functions use these
verbs for ordinary entity operations: <!-- law:entity-verbs -->

| Verb     | Meaning                                                     | Do not use                               |
| -------- | ----------------------------------------------------------- | ---------------------------------------- |
| `get`    | Read one entity by identity or an explicit selector         | `read`, `fetch`, `find`, `lookup`        |
| `list`   | Read a bounded or paginated collection of entities          | `read`, `scan`, `query`, `all`, `getAll` |
| `create` | Create a new durable entity                                 | `insert`, `add`, `make`                  |
| `update` | Partially update an entity; the payload argument is `patch` | `write`, `patch`, `modify`               |
| `upsert` | Idempotently create or update an entity                     | `save`, `set`                            |
| `remove` | Permanently remove a public entity                          | `delete`, `destroy`, `clear`             |

`delete` remains correct for `ctx.db.delete` and low-level storage. It is not a
public entity verb: TypeScript cannot declare `export const delete`, which
otherwise produces aliases such as `export { deletion as delete }`. <!-- law:public-delete -->

### Public domain verbs

A workflow that is more specific than CRUD uses a domain verb whose semantics
are registered here. Do not hide a meaningful state transition behind `write`.
The custom CRDT authoring handles use exactly the receiver-scoped vocabulary
below; these meanings do not rename current CRDT APIs, storage methods, Convex
primitives, or versioned protocol data. No custom CRDT handle exposes `undo`,
`redo`, `transact`, `commit`, or `abort`. `group.create` is the sole ordinary
atomic authoring boundary and returns its primary `id`.
`group.visibility.assign` authors a separate sole-operation control group; it
never mixes with ordinary operations. <!-- law:domain-verbs -->

| Verb      | Registered public meaning                                                                                                                                                        |
| --------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `create`  | Keep the entity meaning above. On `group`, create one ordinary atomic authored group; on `container`, create one owned dynamic container.                                        |
| `assign`  | Author one register contribution on `register`, `map`, `text.mark`, or `group.actor-scoped-visibility` through `group.visibility.assign`.                                        |
| `add`     | Author one exact signed contribution on `count` or one membership contribution on `set`; never use it as an entity-create synonym.                                               |
| `insert`  | Create ordered content at one stable causal `position` on `sequence`, `text`, or `tree`; never use it as an ordinary entity-create synonym.                                      |
| `move`    | Author a new `position` for an existing `element` or `node` without resurrecting a retracted identity.                                                                           |
| `retract` | Author absence against the group's frozen causal view while retaining identity and history. It is not permanent entity `remove`, storage `delete`, or maintenance `crdt.remove`. |

The mechanical local binding verbs are `capture`, `locate`, and `subscribe`.
`capture` turns a current materialized insertion index plus required left/right
affinity into one stable causal `position`; `locate` projects that position back to a current insertion index;
and `subscribe` registers a local `change` invalidation or status listener and returns an
idempotent unsubscriber. They never author CRDT traffic. Text capture and locate
count Unicode scalar values, never UTF-16 code units. Hidden or retracted
content and losing placements remain traversable anchors but contribute no
visible item to the located index. These mechanical verbs do not authorize
editor commands, operation-log subscriptions, or hosted watches. <!-- law:crdt-binding-verbs -->

Container observation uses the entity verbs directly on the handle: `get`,
`list`, and `has` where the kind supports them. There is no public `read`
namespace or compatibility alias. `text.mark.get` / `text.mark.list` remain
nested because `mark` is a real subresource that also owns `assign` and
`retract`. <!-- law:crdt-binding-observation-verbs -->

Every unordered-container `list` has a canonical order. Set and map pages walk
ascending `(SemanticRoute, semanticKey)` using the registered family tag and
canonical semantic-key bytes; a route tie is resolved by the semantic-key bytes.
Text-mark pages are scalar-local and walk mark keys by raw UTF-8 byte order
through the scalar-major mark overlay. JavaScript insertion order and default
UTF-16 string sorting are never ordering authority. A continuation cursor binds
the complete selector, ordering version, and materialized cut, so reopen and page
boundaries reproduce the same sequence. <!-- law:crdt-binding-list-order -->

Local invalidation and status listeners observe only already-committed local
transitions. A listener throw is isolated: it cannot reject, roll back, or
reclassify the authoring, recovery, or lifecycle transition it observes.
The two channels may coalesce independently and have no relative callback
order; after either callback begins, status and bounded reads expose the whole
committed transition and never an intermediate state. For local authoring, the
`group.create` or `group.visibility.assign` promise resolves with its durable
group id before this handle's change listener may fire for that transition; an
adapter therefore needs no arbitrary caller-supplied origin token.
<!-- law:crdt-binding-listener-isolation -->

These binding names and shapes are reserved so implementation cannot invent a
second dialect. Their independent read, position, notification, recovery,
lifecycle, and one-root fixtures have passed the review recorded in
`protocol/crdt/v1/BINDING.md`. That accepts the behavioral design contract, not
a production adapter: no package export may expose it until the remaining
production implementation gates pass. <!-- law:crdt-binding-candidate -->

- `restore`: make a retained revision the active document state. Restoration
  preserves the revision record and must restore its matching CRDT state. <!-- law:restore-semantics -->

`compact` is not a public verb. Compaction is internal representation work with
one call site, the push fold defined below; do not re-expose it. <!-- law:compact-not-public -->

Add a new domain verb here before exposing it. `squash` is not a synonym for
revision removal. `checkpoint`, `payload`, `blob`, and similar representation
terms do not become public operations merely because the implementation uses
them. <!-- law:domain-verb-registry -->

### Storage-shaped verbs

Rust stores, napi/wasm bindings, and TypeScript modules under `storage/` use the
small storage vocabulary below. These restrictions do not apply to public APIs
or native Convex calls. <!-- law:storage-verbs -->

| Verb                | Meaning                                                        | Absorbs — do not use                                                                                                       |
| ------------------- | -------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
| `read`              | Read one value, a range/page, or a count                       | `get`, `scan`, `list`, `gather`, `project`, `count`, `lookup`, `find`, local `fetch`                                       |
| `write`             | Persist a value or bytes — new, whole, partial, or lease state | `store`, `set`, `insert`, `replace`, `patch`, `stage`, `import`, `put`, `persist`, `claim`, `renew`, `release`, `complete` |
| `delete`            | Remove a durable record                                        | `drop`, `prune`, durable `remove`, `deleteAll`                                                                             |
| `clear`             | Reset or empty a whole collection/scope                        | `deleteAll`, `truncate`                                                                                                    |
| `encode` / `decode` | Bytes/transport codec                                          | `serialize`, `deserialize`                                                                                                 |
| `is` / `has`        | Boolean predicate                                              | `check`, `should`, `due`                                                                                                   |
| `push` / `pull`     | Remote wire transfer (the only replication verbs)              | `replicate`, `sync`, `apply`, `ack`, `settle`                                                                              |

Whole-store and transaction-scope roots stay bare verbs: `open`, `setup`,
`commit`, `close`. Durable job lifecycle transitions stay `complete`, `fail`,
and `cancel`. <!-- law:bare-verbs -->

An authorized local CRDT field handle keeps the existing `DocHandle` lifecycle
verbs `flush` and `close`. `flush` is the necessary local durability fence for
work observed before the call; it does not await hosted settlement. `close`
performs that local fence and detaches the handle without discarding durable
dirty, error, or refusal recovery state. They are mechanical lifetime
boundaries, not CRDT mutations, remote workflow commands, or synonyms for
`group` settlement. Close is idempotent; once it resolves, status remains
readable but every authoring, container/read/position/refusal operation,
invalidation subscription, and `flush` on that handle rejects as closed.
<!-- law:crdt-binding-lifecycle -->

Within the storage and binding layers, names flatten mechanically across the
FFI: `rev.read` (TS) → `revRead` (napi/binding) → `rev_read` / `rev::read`
(Rust). A public operation maps to those primitives through an explicit adapter;
its name is not mechanically inherited from the storage method it calls. <!-- law:ffi-flattening -->

### Convex-native vocabulary

Code operating directly on Convex primitives keeps Convex's terminology:
`ctx.db.get`, `query`, `insert`, `patch`, `replace`, `delete`, `collect`, `take`,
`first`, `unique`, and `paginate`; `ctx.scheduler.runAfter` / `runAt`; and
`query`, `mutation`, and `action` for function kinds. Do not rename these through
the Embedded lexicon. <!-- law:convex-native-vocabulary -->

### Public nouns and boundaries

- `crdt`: the live replicated state belonging to one collaborative document
  field, including the causal history required to merge future operations. The
  custom engine's complete container nouns are `register`, `count`, `set`,
  `map`, `sequence`, `text`, and `tree`: a `register` holds one priority-selected
  scalar value; `count` holds an exact signed sum; `set` holds unique values;
  `map` holds string-keyed values; `sequence` holds ordered elements; `text`
  holds ordered Unicode scalars and marks; and `tree` holds ordered nodes. Their
  causal nouns are `epoch`, `group`, `container`, `operation`, `element`,
  `scalar`, `node`, and `position`. An `epoch` is one restorable field
  generation. A `group` is an actor-authored atomic unit; a visibility control
  is a distinct sole-operation group. A `container` is a typed root or
  single-owner dynamic container. An `operation` is one ordinal member of a
  group. An `element`, `scalar`, or `node` is stable content identity, and a
  `position` is a stable causal placement or gap reference rather than a numeric
  index. `group.actor-scoped-visibility` is the registered semantic name for
  replicated visibility state whose authority and target are restricted to one
  actor session. V1 retains every such visibility fact for the field lineage;
  it has no retirement horizon after which an older group ceases to be a legal
  target. Call only device-local policy such as an application history stack
  `local`. <!-- law:noun-crdt -->

Each authorized custom-CRDT field has exactly one schema-typed root, acquired
from its environment adapter as `field.root`. The root belongs to one field
lineage and epoch and is not a named dynamic container. A `GroupAuthor` is an
opaque callback capability branded at both the type and runtime levels to that
same field and epoch; no public scope token exists. Its ordinary group may span
the root and owned dynamic containers in that one field only. Cross-field
atomicity is supplied only by the outer replicated mutation replay bundle.
`container.get` is dynamic-only and accepts a nominal typed ref, never a
caller-supplied kind or the root address. <!-- law:crdt-field-scope -->

`container.create` returns the new container's primary `id`, the foreign
`operationId`, a nominal typed ref, and its typed handle. It accepts no owner
path: the engine derives the owner operation and canonical path from exactly one
publication of that ref in the same group. Zero or multiple publications, a
wrong-kind ref, or publication through another field rejects the whole group.
A fresh ref may be published as a value only in its creating group and exactly
once. A materialized ref may be used by `container.get` or a non-publishing
selector, but assigning or inserting it again would alias or move an already
owned container and rejects. The active dynamic-container owner path is bounded
at 64 containers; attempting to create a sixty-fifth owner level rejects the
complete group with `limitExceeded`. Tree parent depth is topology inside one
tree container and does not consume this owner-path budget.
<!-- law:crdt-container-ref -->

`text.mark.assign` and `text.mark.retract` each carry independent `start` and
`end` affinity, whose values are exactly `fixed` or `expand`. There is no global
mark-key policy and no implicit default. A mark target is one nonempty,
duplicate-free, contiguous frozen scalar range. Its paired historical boundary
anchors determine concurrent and later inclusion: interior inserts are covered;
an insert at either boundary is covered exactly when that boundary expands, and
covered boundary insertion extends the boundary transitively. Assignment and
retraction are distinct interval candidates; explicit `null` remains an assigned
value. Physical packing may use scalar-id intervals but must retain source
operation identity and both anchors, never visible indexes.
<!-- law:crdt-text-mark-affinity -->

Every custom-CRDT causal identity carries a hidden field-and-epoch scope brand
in binding types and is checked against its owning container at runtime.
`GroupId`, `OperationId`, `ElementId`, `ScalarId`, and `NodeId` cannot cross that
scope; sequence and tree `PositionId` values additionally have distinct kind
brands. Bypassing a type brand does not widen admission: a same-kind identity
from another container, field, or epoch rejects rather than resolving as
unknown. `ScalarId` is the intentional structural exception: callers construct
`{ operationId, scalarOffset }` from one text-insert result, and runtime admission
validates that operation's text container, field, epoch, inserted scalar count,
and the v1 offset ceiling. Structural construction never bypasses provenance or
`scalarOutOfRange` validation. <!-- law:crdt-binding-identities -->

Operation, container, element, node, and sequence/tree position wrappers carry
`CausalIdentityToken`, exactly `ASCII("CCII") || 01 || identityKind:u8 ||
FieldLineageKey[32] || epoch:u64_be || OperationId[25]`, with kind tags one
through five in that order. Every opaque identity is the copy-owned, structured-cloneable
`{ bytes: ArrayBuffer, key }` wrapper; `bytes` contains the complete scoped binding token rather
than raw protocol identity. Every wrapper exposes an immutable canonical
`key` for equality and UI/Map use: `ci1_`, `cg1_`, or `cp1_` plus unpadded
base64url of the complete causal, group, or stable-position token respectively.
`ScalarId.bytes` is its scoped operation token followed by `scalarOffset:u16_be`, and
`ScalarId.key` is `cs1_` plus unpadded base64url of those 73 bytes. Keys survive clone, persistence, close, and same-epoch
reopen; object-reference equality is unsupported. A key is diagnostic and is
never accepted as identity authority. The binding exports no constructor or raw
decoder and copies, reparses, scope-checks, kind-checks, and membership-checks
every wrapper argument. Restore preserves raw state identities but makes old
wrappers stale; fresh reads rewrap them under the new epoch. <!-- law:crdt-identity-token -->

The public `GroupId<Scope>` value is a copy-owned, structured-cloneable
`GroupToken`, exactly `ASCII("CCGI") || 01 || FieldLineageKey[32] ||
epoch:u64_be || GroupId[24]`. Raw `GroupId` stays internal; the binding
exports no constructor, decoder, or group-history listing escape hatch. Every
argument reparses and runtime-validates field, epoch, ordinary-group kind, and
membership in the current restored state. A persisted pre-restore wrapper is
stale. Fresh post-restore materialized reads rewrap retained lineage-wide raw
identities in the new binding scope after current-state membership validation,
so restored content remains editable without accepting old-epoch wrappers.
<!-- law:crdt-group-token -->

A public sequence, text, or tree `Position` is an opaque copy-owned token whose
bytes seal version, kind, field lineage, epoch, container address, tree parent
when present, and exactly one of absolute start, absolute end, left historical
anchor, or right historical anchor. `capture` requires `affinity: "left" |
"right"` with no default. Start remains zero, end remains current visible
length, left resolves immediately after its historical anchor, and right
immediately before it; hidden, retracted, losing, and cycle-suppressed anchors
remain locatable but contribute no visible item. A moved placement does not drag
the token from its historical location. Authoring resolves the token once in the
group's frozen view, including earlier ordinals, into the existing wire
`afterPositionId` / `afterScalarId`; token bytes and affinity never enter a CRDT
operation. Malformed, cross-scope, unknown, physically unavailable, and
wrong-parent tokens reject. Physical unavailability is corruption or explicit
epoch/field removal, never active-epoch collection. Canonical token bytes are
the exact `convex-crdt/position/v1\0` grammar
in `protocol/crdt/v1/BINDING.md`: fixed `FieldLineageKey`/epoch and root-or-dynamic
container address, kind tag, mandatory tree parent, affinity tag, and one
kind-valid absolute or historical anchor. Left permits absolute start and right
permits absolute end; the opposite pair is noncanonical. Production fixed-width
identities are used directly, unknown tags and trailing bytes reject, and the
complete token is capped at 160 bytes. Ordered `list` accepts an optional stable
position selecting the first visible item at or right of that gap; omission is
absolute start, the continuation binds the selector, and tree requires the
token parent to equal its explicit direct-child parent selector. Capture indexes
and locate results are exact unsigned `bigint` through the u64 order-measure
range, never a narrowed JavaScript `number`. <!-- law:crdt-binding-positions -->

The TypeScript custom-CRDT value currency is the closed recursive union of
`null`, `boolean`, `string`, exact `bigint`, `number`, copied `ArrayBuffer`, a
nominal typed container ref, arrays, and string-keyed objects. Exact count
values and deltas are `bigint`; bounded scalar offsets and limits are validated
safe non-negative `number` values, while stable-position indexes are exact
unsigned `bigint` and page sizes are positive safe integers capped at 64. This
value category contract is encoded by the normative v1 production body codec:
it canonicalizes NaN, retains infinities,
distinguishes `0` from `-0`, walks recursive values, and copies byte inputs. No
runtime may publish the unimplemented adapter until its independent production-decoder and
decoded-byte admission gates pass. <!-- law:crdt-binding-values -->

Custom-CRDT materialized reads use asynchronous `get`, `has`, and bounded
`list` methods. Every growing result paginates with the canonical
`paginationOpts` / `{ page, isDone, continueCursor }` shape. Text pages are
bounded in Unicode scalars and carry their exact `ScalarId` values; marks page
separately. Tree lists exactly one parent's direct children. No binding returns
an unbounded full text, sequence, recursive tree, operation log, or raw causal
payload. <!-- law:crdt-binding-reads -->

Custom-CRDT `numItems` is a positive safe integer capped at 64. Except for the
`change` cursor below, an opaque continuation cursor is at most 256 UTF-8 bytes
and is bound to one field, epoch, container, read kind, selector, and
materialized snapshot. Cross-boundary, malformed, oversized, or stale cursors
reject; a local invalidation makes a prior cursor stale, so the caller restarts
from `cursor: null` rather than the binding retaining an unbounded hidden
snapshot. The independent canonical encoded-result ceiling is 262,144 bytes per
page. The binding measures actual production-codec-shaped return values and
stops before adding an item that would cross it, yielding a shorter non-final
page; item-count-only, caller-supplied metrics, and write-then-notice overfull
pages are invalid. A single legal value fits under its separate 196,608-byte
maximum. Text counts `numItems` in Unicode scalars and splits a run only at a
scalar boundary. <!-- law:crdt-binding-cursors -->

The low-level materialized-change subresource is exactly `field.change.list`
and `field.change.subscribe`. Its coalescible listener carries no payload;
`list` returns bounded, versioned, state-setting after-images with origin,
changed container, and the complete immutable owner-publication path. It exposes no raw group,
causal bytes, hosted event, editor command, or merge authority. Its cursor is
scoped to one local replica and field lineage and survives coalescing,
suspension, handle reopen, and restore. `cursor: null` begins a finite
stable-key baseline followed by retained versions after its captured high-water.
The bounded derived journal keeps immutable materialized key versions: a baseline
reads the greatest version at or below that high-water and admits only keys whose
birth version is no later, so repeated pages are byte-identical and continuous
writes cannot extend the scan. Retention preserves one floor after-image for
every live key and a tombstone floor for every deleted key while the oldest
retained high-water can reference it; these are shared bounded MVCC facts, never
cursor-owned snapshots or pins. After that high-water expires they are removed
atomically with the complete old journal versions.
<!-- law:crdt-binding-change-baseline -->

Retention loss or a transition above 256 change items or 256 KiB of encoded
change data yields a scoped `reset` instead of rejecting a valid CRDT group.
Repeated pages are idempotent. All items of one version share an origin and only
its canonical final item is marked last. Materially losing operations emit no
change. The cursor is the exact sealed `CCCH` v1 payload in
`protocol/crdt/v1/BINDING.md`; it stores no server-side cursor row or hidden
snapshot, uses a durable local replica id and cursor key, binds the lineage by
the ratified SHA-256-plus-length equality assumption, and remains below 256
base64url bytes. Change overflow is derived from canonical after-image bytes;
caller-supplied metrics are forbidden.
The derived journal retains the smallest complete suffix capped at 1,024
versions and 8 MiB while always retaining the newest complete version; retention
advances atomically with publication and a cursor below the floor restarts a
baseline. It has no public acknowledgement or retention control, and removes no
causal state.
<!-- law:crdt-binding-changes -->

Custom-CRDT binding status is device-local recovery state, not a parallel
hosted request/status system. Its facts are orthogonal: local handle
`lifecycle`, whether any work is `dirty`, the first current transient `error`,
and the count `refused`. Error and refusal may coexist, and closing the handle
changes only its lifecycle; replication connection disposition remains on the
existing independent connection status. A nonterminal failure retains the
exact authored groups for automatic identity-preserving reoffer and reports an
error cause; it never authorizes raw-byte export/import or `apply`/`reapply`. A
terminal refusal preserves its local materialized recovery view and blocks
dependent authoring until the application explicitly removes that refused local
group. Refusal inspection uses the same bounded reads. No terminal verdict may
be inferred from an unclassified error. <!-- law:crdt-binding-recovery -->

A `refusal` is the device-local retained recovery record for one terminally
refused authored group. It is not a hosted settlement, job, CRDT container, or
raw operation log. `refusal.get` and bounded `refusal.list` report its group id
and exact closed `GroupRejectionCode` disposition separately from its bounded
diagnostic `cause`; the group disposition is not an `EMBEDDED_ERROR_CODES` value.
Applications inspect its authored value through ordinary bounded container
reads. `refusal.remove` permanently discards that one local
recovery contribution only after every dependent refusal is removed, authors no
traffic, and removes no hosted data. This noun and its entity verbs are
mechanically necessary to prevent a binding from silently destroying rejected
authored work; they do not form a retry, cancellation, or history workflow.
<!-- law:crdt-binding-refusal -->

`refusal.list` orders descendants before every refusal they depend on, then
orders causally incomparable eligible refusals by descending canonical group-id
bytes. This makes the reverse-causal removal order discoverable without another
method; `refusal.remove` still revalidates retained causal dependents atomically because the
list is advisory. <!-- law:crdt-binding-refusal-order -->

Custom CRDT causal identities use one fixed v1 derivation. An internal `ActorId`
is 16 random bytes and cannot be all zero. `GroupId` is those bytes followed by
an unsigned big-endian `u64` counter; `OperationId` is that group identity
followed by its `u8` canonical-operation ordinal; a text scalar adds its unsigned
big-endian `u16` scalar offset, whose v1 maximum is 32,767. `ContainerId`,
`ElementId`, `NodeId`, and `PositionId` are distinct nominal types derived from
the creating `OperationId`, never interchangeable aliases. Epoch is canonical
group content but is excluded from every causal identity. Full operation
priority has the canonical derived 33-byte key
`causalHeight:u64_be || OperationId`; its lexicographic order is the exact
priority order, and engines derive rather than trust it from authored input.
That key does not make an ineligible historical candidate a materialized
winner. Increasing a width or reinterpreting an identity requires a new
protocol version. <!-- law:crdt-identity-v1 -->

An actor names one independently writing field session, never a user, login,
device, authorization capability, or public setter. It is minted from a CSPRNG;
after 16 all-zero draws minting fails closed. A group counter is durably reserved
before authored output becomes observable, a failed or abandoned attempt leaves
a permanent gap, and `u64::MAX` is usable once before that actor is exhausted.
Concurrent writers use distinct actors. A durable local writer normally reopens
by recovering its actor's complete durable state and next counter under an
exclusive writer lock; this preserves same-actor visibility targets across
reload and avoids manufacturing a frontier head per page load. It mints a new
actor only without recoverable complete state, for a genuinely concurrent
writer, after restore, or under a later protocol version that explicitly
replaces v1's no-retirement law. Recovery is internal and never a public actor
setter.
<!-- law:crdt-actor-session -->

Version-one actors and replicas are never semantically retired. Handle close and
active-writer lease expiry release only local concurrency; time, inactivity,
acknowledgement, checkpoint publication, subscription loss, and replica eviction
cannot prove that unseen authored work no longer exists. Immutable hosted actor
bindings and terminal group identities therefore remain for the retained field
lineage. A normalized fold may remove only representation bytes whose
source-free future-suffix equivalence is proved; it must retain settlement
membership, sparse-clock state, visibility facts, and every historical
placement/scalar anchor needed by an older replica or stable position.
Destructive active-epoch causal collapse is forbidden in v1. Superseded-epoch
and detached-field removal remain explicit application-owned operations and
retain the registered tombstones. <!-- law:crdt-v1-no-session-retirement -->

One authored group commits one engine-derived, lineage-and-epoch-bound canonical
sparse causal-context root, never a caller-selected dependency array. Each actor
leaf stores its greatest applied counter and terminal causal height; an absent
leaf is distinct from a present counter zero. A root is admissible only when the
host already stores its exact canonical nodes or derives it from earlier members
of the same bounded atomic bundle. An unknown digest creates no hosted pending
state. The host advances a context incrementally as groups settle, so one known
root may represent more than 64 independent writer heads without a residual-head
list, actor retirement, or destructive collection; a previously unknown
unbounded join is still not uploadable in one transaction.
<!-- law:crdt-sparse-causal-context -->

An admitted group's causal height is always derived as the resolved author
context's maximum terminal height plus one. No body, envelope, caller argument,
or stored proposal may supply or override it. If that predecessor is `u64::MAX`,
the group deterministically reaches `limitExceeded` with zero speculative or
durable writes; wrapping, saturating, narrowing through JavaScript `number`, or
falling back to an actor-local height is forbidden. The canonical sparse-context
fixture executes the derivation, overflow disposition, all 129 empty-depth
hashes, and a 4,096-actor persistent advance through the exact compressed physical
clock grammar with bounded work in independent TypeScript and Rust subjects.
<!-- law:crdt-causal-height -->

For a settlement already scoped by `(field lineage, GroupId)`, membership in a
context is exactly `settlement == applied && counter <= clock[actor]`. Settlement
classification precedes the clock comparison, so an exact retry reproduces, a
rejected dependency remains `dependencyRejected`, an absent dependency remains
absent, and only an applied group outside the clock is `dependencyExcluded`.
Actor histories are linear. Admission proves the authored context root known or
derivable before it compares actor components; an unknown root is a nonterminal
private abort and establishes no settlement. After exact-settlement and
known-root classification, a proposed counter at or below the hosted actor
component is a permanently sealed gap. For a greater counter, an authored actor
component behind the hosted component is a terminal actor fork; one ahead of
the hosted component is impossible for a proven root and fails through the same
nonterminal missing-context path rather than manufacturing a terminal verdict.
Only equal components admit the group. Applying counter `N` permanently seals
every absent lower counter. The local outbox may pipeline a same-actor or cross-
actor dependent after its canonical local prerequisites have been durably
submitted in topological order; terminal/pulled provenance is immediately
eligible. A raced child still private-aborts without hosted state, parks after
one abort, and resumes only after prerequisite progress. An
implementation must not conflate an absent actor with counter zero, discard
causal membership, trust an unknown root, classify before proving that root,
or expose a dependency-selection escape hatch.
<!-- law:crdt-frontier-heads -->

A settled custom CRDT group is keyed by `(field lineage, GroupId)` across every
epoch. Exact retry equality is the pair of canonical byte length and SHA-256 of
`UTF8("convex-crdt/group-fingerprint/v1\0") || length:u32_be ||
completeCanonicalGroupBytes`; equal fingerprints are normatively treated as
equal canonical bytes. The host recomputes this fingerprint and never trusts a
client digest. Same lineage and group id with a different length, digest, or
outer owner is `identityConflict`; an equal settled identity is classified
before epoch and reproduces its stored applied or rejected disposition, so an
exact old-epoch retry reproduces its settlement while only
an unseen old-epoch group is `staleEpoch`. Changing the algorithm, domain, or
equality assumption requires a new fingerprint version. The same ratified
SHA-256 collision assumption applies to the domain-separated `IdentityKey`,
`OuterOwner`, and provisional-lineage digests: equal digests are normatively
equal preimages for their v1 identity domains. <!-- law:crdt-settlement-fingerprint -->

Custom CRDT authoring is authenticated-only in v1. `IdentityKey` is the
SHA-256 digest of `UTF8("convex-crdt/authenticated-identity/v1\0") ||
tokenIdentifierLength:u32_be || UTF8(tokenIdentifier)`, where `tokenIdentifier`
is taken directly from the current Convex authenticated identity and is at most
1,024 UTF-8 bytes. Its index spelling is `ik1_` plus 64 lowercase hex
characters. The custom-CRDT write path always derives it under current auth and
never accepts a caller-supplied `identityKey`; native maintenance selectors may
keep their existing server-controlled spelling at their own boundary. Equal
token identifiers name one v1 principal, while a changed provider subject or
token identifier intentionally names another. <!-- law:crdt-authenticated-identity -->

The native hosted kernel is an isolated packaged Convex component. Its
application wrapper obtains the current authenticated identity, validates the
application `v.id` plus table/row/field authorization, derives
`IdentityKey`, and passes that server-derived value through the
package-controlled component call. The client never supplies it, and the
component does not rely on inherited `ctx.auth`. Application document ids cross
that boundary only as validated `{ table, rowId: string, field }` addresses;
component `_id` values, actor bindings, context/state nodes, feed entries,
capsules, and checkpoints remain component-internal. Package-exported component
calls are wrapper-facing, not client-public: they are limited to bounded selector
reads, staged authoring admission/finalization, replication transfer/receipt, and
registered `crdt` / `rev` maintenance. Every write receives only authorization
and identity data derived by the app wrapper. Raw merge, page, node, hash, and
physical-layout functions remain internal.
<!-- law:crdt-component-boundary -->

The codec-one native component schema is the exact 15-table, 26-index contract executed by
`hosted/native-component.json#schema`; a handwritten approximation receives no evidence credit.
Every `crdtFields` row preserves `lineagePreimage` as the exact structured final
`{ table, hostedRowId, field }` tuple or provisional raw `pf1` digest, and every provisional alias
row preserves the same typed preimage beside its alias key. The component recomputes
`FieldLineageKey` before accepting either row; a matching digest without matching kind and exact
body is a storage collision/invariant failure, never permission to trust a caller label or split a
delimiter string.
`crdtActorClocks` is the mutable causal-scope guard indexed by
`(lineageKey, epoch:u64Hex16, actor)`, while immutable clock nodes remain scope-free and reusable.
`crdtCheckpoints.throughCommitTs` is optional and `baseKind` is exactly `genesis | confirmed |
restored`; a restored count-zero/null-through base remains discoverable through
`(lineageKey, epoch, throughCommitTs)`. `crdtRootPins.owner` is exactly
`revision(string) | activeOrigin(id(crdtFields))`. Every pin records the immutable node's
`ownerEpoch` and exact source `throughCommitTs`, and is indexed by both
`(lineageKey, ownerEpoch, owner.kind, owner.ownerId)` and
`(lineageKey, ownerEpoch, throughCommitTs)`; an active origin pins the reusable clock, state,
page-directory, order-directory, and source settlement `NodeRef` values, never the raw semantic-
root digest, and removing a source
revision cannot remove those pins. Checkpoint and revision `retentionRoot`/`semanticRoot` values are
raw 32-byte digests stored as canonical lowercase hex, not invented node families.
`canonicalGroupLength` has the structural `u32` domain stored in a safe
Convex int64 column; admission separately enforces the 262,144-byte group ceiling, and a larger
context-free request is rejected outer-only before identity publication.
The custom schema stores no physical link from a group to its feed row or from a group/feed row to
the removable outer `mutations` row. Feed membership already carries semantic `GroupId` values;
groups are point-readable by `(lineageKey, groupId)`; and outer acknowledgement is keyed by the
authenticated owner, replay id, and full fingerprint. Admission inserts the coalesced feed row and
all immutable group rows atomically, but no permanent `feedEntryId`, `outerSettlementId`, or
`by_feedEntry` index survives merely for diagnostics. Feed bytes and roots never contain physical
group ids. The fixture's strict validators, derived
cross-epoch restore-survival case, and schema mutants are normative reference evidence. Its storage projection
uses actual Convex validators: refined string/u64/hex values store through `v.string()`, bounded
integers through `v.int64()`, bounded arrays through `v.array()`, and the remaining shapes through
`v.optional`, `v.id`, `v.commitTs`, `v.bytes`, `v.number`, and `v.union`. Package admission must
separately enforce every canonical spelling, length, range, and cardinality refinement; a storage
`v.string()` is never proof of valid hex or `u64Hex16`. The contract hash covers both storage shape
and admission refinements and publishes a separate storage-schema hash. Real schema execution,
Convex metrics, and contention remain external gates. <!-- law:crdt-native-schema-v1 -->

The native feed relies on one versioned Convex platform assumption. Within one
Convex deployment/database, every successful write transaction is assigned one
resolved signed-int64 commit timestamp; every `ctx.db.vars.commitTs` placeholder
in that transaction resolves to that same value; and if distinct successful
write transactions A and B commit in that order, then `commitTs(A) <
commitTs(B)`. The values need not be consecutive. No ordering or uniqueness is
assumed across deployments or for a mutation invocation with no database
writes, which Convex treats as read-only rather than allocating a new commit
timestamp. This assumption is pinned to the installed Convex 1.45 contract and
must remain guarded by the real-deployment baton witness in
`protocol/crdt/v1/IMPLEMENTATION-GATE.md`; a local mock or an unexecuted fixture
is not evidence for it. <!-- law:convex-commit-ts-total-order-v1 -->

The native terminal feed is ordered by Convex commit time, never document
creation time. The outer adapter coalesces every newly terminal member for one
`(lineage, epoch)` into exactly one bounded `crdtFeedEntries` row per outer
mutation and writes `committedAt: ctx.db.vars.commitTs`; an all-existing exact
retry or private abort writes zero, and more than one row for the same field and
outer mutation is an invariant failure. The component indexes
`(lineage, epoch, committedAt)`. Convex assigns `_creationTime` from function
start, so neither `_creationTime` nor `(_creationTime, _id)` is a valid durable
feed watermark. The platform assumption makes `committedAt` unique and strictly
ordered across distinct successful write transactions. Every feed row written
by one outer transaction shares its one timestamp, so the one-row-per-field rule
coalesces that transaction to at most one position in each field feed. Splitting
one field's outer bundle into two feed rows is a storage invariant failure, not
a case repaired by an ordinal.
`ctx.db.vars.commitTs` is unresolved inside the writing mutation. No code may
compare it, serialize it into capsule bytes, hash it into `EntryDigest`, return
it, or use it as an index bound before commit. The feed row stores only the
placeholder field; `EntryDigest` and every feed-prefix step are derived later
from the resolved value read from storage. A same-transaction private overlay
uses official staged member order and is not assigned a canonical feed position.
Opaque native
pagination cursors are query-bound accelerators and must not be persisted in a
replica, checkpoint, revision, or wire record. Component feed traversal uses an
explicit indexed `gt/lte` range plus bounded `take`, or a separately reviewed
component-compatible helper; built-in `.paginate()` is not used inside the
component. <!-- law:crdt-feed-order -->

A native confirmed feed prefix is the server-derived tuple `(lineage, epoch,
throughCommitTs, entryCount, prefixDigest, contextRoot, stateRoot,
pageDirectoryRoot, orderDirectoryRoot)`. `throughCommitTs` is a nonnegative resolved Convex commit
timestamp and is null only at genesis; `entryCount` is `u64`. At the test/JSON
boundary timestamps, epochs, and counts are canonical decimal strings. In
physical Convex rows every full-domain unsigned `u64` used as an indexed or
independently stored scalar—epoch, actor counter, causal height, and entry
count—uses its fixed 16-character lowercase big-endian hex spelling; adapters
translate it to raw `u64_be` canonical bytes. It must not be narrowed into
Convex's signed int64. Resolved `CommitTs` remains the native signed int64 value
accepted by `v.commitTs()`. `FieldLineageKey` is
`SHA256(UTF8("convex-crdt/field-lineage-key/v1\0") || kind:u8 || bodyLength:u32_be || body)`.
For `kind = 0` (final), `body` is the independently `u32_be`-length-framed UTF-8
`table`, `hostedRowId`, and `field`. For `kind = 1` (provisional), `body` is the raw 32-byte `pf1`
digest. Its external spelling is `fl1_<64 lowercase hex>`. Codec one has exactly two
scope currencies: `CausalScope = FieldLineageKey[32] || epoch:u64_be` and
`StateScope = FieldLineageKey[32]`. Groups, normalized capsules, feed entries,
settlements, retention/full-fold wrappers, and causal-context digests consume
`CausalScope`. Immutable merge-state facts, family pages, state/page-directory
roots, order/rank pages, and value nodes consume `StateScope`; any fact that is
genuinely epoch-sensitive must encode that origin explicitly rather than inheriting
it from a page. Actor-clock leaf and branch nodes remain scope-free and are bound to
a field epoch only by the `CausalContextRoot` digest. No delimiter-separated
lineage spelling enters canonical bytes. <!-- law:crdt-scope-currencies -->

The genesis digest is
`SHA256(UTF8("convex-crdt/feed-prefix/genesis/v1\0") || CausalScope)`. Each entry
digest is `SHA256(UTF8("convex-crdt/feed-entry/v1\0") || CausalScope ||
committedAt:i64_be || outerOwnerRaw[32] || memberCount:u16_be || members)`, where
each official-order member is `groupIdRaw[24] || disposition:u8 ||
capsuleDigest[32]`; prefix step `N` is
`SHA256(UTF8("convex-crdt/feed-prefix/step/v1\0") || prefix(N-1)[32] ||
entryDigest[32])`. A durable feed/settlement disposition is exactly `0 = applied`,
`1 = staleEpoch`, `2 = limitExceeded`, `3 = dependencyRejected`,
`4 = dependencyExcluded`, `5 = invalidGroup`, or `6 = bundleRejected`.
`identityConflict` is classified before identity admission and creates no durable member;
`dependencyCycle` belongs only to the readable dependency-array oracle and is unreachable from the
root-only production context. Component ids,
creation times, physical hints, diagnostic causes, and transport cursors are
excluded. An epoch with no restore origin has an empty genesis: null `throughCommitTs`, zero count,
the genesis prefix digest, the lineage/epoch-bound sparse empty context, and codec-one state and
directory node refs over canonical bytes
`UTF8("convex-crdt/normalized-state-empty/v1\0") || StateScope` and
`UTF8("convex-crdt/page-directory-empty/v1\0") || StateScope`. An empty hosted feed
has null `upperCommitTs` and materializes that genesis. A restored epoch also begins at null
`throughCommitTs`, zero count, and its own genesis prefix digest, but its origin-aware base carries
the restored context and merge state plus an empty current-epoch settlement root; zero feed entries
must never erase the restored value. Starting only at genesis or another confirmed prefix, the
component queries the contiguous `(oldThroughCommitTs, fixedUpperCommitTs]`
range and derives every field itself. The prefix digest chains each entry's
commit timestamp, outer bundle identity, official member order, terminal member
identities and dispositions, and capsule digest. Every terminal entry advances
the delivery timestamp, count, and digest. A rejected entry may leave causal and
merge-state roots unchanged; an applied semantic no-op advances the causal root
but may leave the merge-state roots unchanged. A causal context publication proves an author base;
it does not prove delivery completeness and is never a resume base. A receipt
starts from its component-owned confirmed prefix, so a caller may bound progress
but cannot supply a start position or skip the next entry. A hosted read that
cannot reach its captured upper commit timestamp within its bound reports the
internal catch-up outcome and must not publish a truncated value as current.
<!-- law:crdt-feed-prefix -->

`FeedPrefix.stateRoot` is the merge-state root. It and
`pageDirectoryRoot` commit only to the visibility and container-family facts
needed for bounded reads and future applied merges. Terminal identity and
rejection facts are committed separately by the checkpoint's `settlementRoot`;
`orderDirectoryRoot` is the source-free order/rank acceleration commitment for one exact hosted
feed prefix, not merge-state authority. The full checkpoint `semanticRoot` binds the feed cut,
context root, merge-state roots, order acceleration, settlement root, and the epoch-semantic `retentionRoot`. That retention root
commits only to the one schema root's `rootKind` and an optional restore origin. Visibility facts
remain in merge state for the retained v1 lineage and have no retirement horizon. Replica
acknowledgements, revision pins, active-epoch origin pins, durable
anchors, and other mutable reachability owners are excluded: they may change without a feed entry
and therefore cannot change a root identified by one feed cut. A rejected entry may
therefore preserve the prefix's causal and merge-state roots while changing its
delivery digest, settlement root, and full checkpoint root. An applied semantic
no-op advances the causal root and may preserve the merge-state roots. The v3
logical normalizer's settlement-inclusive `familyDirectoryRoot`
and cursor-inclusive `semanticRoot` remain full-checkpoint oracles and must not
be substituted for either feed-prefix merge-state root.
<!-- law:crdt-normalized-root-split -->

A selectable `FullFoldBase` is the confirmed `FeedPrefix`, including its paired
`orderDirectoryRoot`, plus the complete clock-node reference
and derived maximum height that witness its context root, the current-epoch settlement root, the
canonical epoch-retention value and its root, and the composed semantic root. Epoch retention is the
one schema root's `rootKind` and an optional restore origin. A restore origin commits to
the revision id and the captured source base's epoch, feed cut/count/digest, context and clock
witness, merge-state roots, settlement root, retention root, and semantic root. The active restored
epoch owns an independent origin pin to that complete source base; removing the revision owner can
never orphan the active epoch.
<!-- law:crdt-full-fold-base-shape -->

Every custom field has exactly one reserved root address (`00`), so the retention input is only its
`rootKind:u8`. Dynamic containers live in the container family and never enter a parallel root
catalog. Let `RestoreOriginBytes` be the revision id as
`byteLength:u16_be || UTF8(revId)`, then source epoch `u64_be`, nullable source commit timestamp,
source entry count `u64_be`, source prefix digest, source context digest, source clock, state,
page-directory, order-directory, and settlement `NodeRef` values, source maximum height `u64_be`,
source retention root, and source semantic root, in that order. The nullable source timestamp is `throughTag:u8`
(`0 = null`, `1 = present`) followed by `i64_be` only when present. <!-- law:crdt-restore-origin-bytes -->

Settlement reuses codec-one immutable radix pages with `family = settlement`, history page kind,
`semanticKey = groupId[24]`, a zero `PriorityKey`, zero eligibility flags, and the complete
packed settlement payload (the logical fact without page-owned `CausalScope` and semantic-key
`groupId`). Facts are unique by group id. Settlement pages are routed by the same recursive
`PageTreeNode` grammar as other families. `SettlementRoot` bytes are
`UTF8("convex-crdt/settlement-root/v1\0") || CausalScope || factCount:u64_be ||
NodeRef(settlementTreeRoot)`, and its own `NodeRef` family is `settlement`. The same 16 KiB target
and 32 KiB maximum apply; missing, extra, duplicate, or changed facts cannot reproduce the root.
The roots are: <!-- law:crdt-full-fold-base-codec -->

```text
RetentionRoot = SHA256(
  UTF8("convex-crdt/epoch-retention/v1\0") || CausalScope || rootKind:u8 ||
  restoreTag:u8 || RestoreOriginBytes?
)

SemanticRoot = SHA256(
  UTF8("convex-crdt/full-fold-base/v1\0") || CausalScope ||
  throughTag:u8 || throughCommitTs:i64_be? || entryCount:u64_be || prefixDigest[32] ||
  contextRoot[32] || NodeRef(clockRoot) || maximumHeight:u64_be ||
  NodeRef(stateRoot) || NodeRef(pageDirectoryRoot) || NodeRef(orderDirectoryRoot) ||
  NodeRef(settlementRoot) ||
  RetentionRoot[32]
)
```

`orderDirectoryRoot` is a physical acceleration commitment to one exact feed prefix. Its
`TransitionDigest` is `SHA256(UTF8("convex-crdt/order-transition/v1\0") ||
GroupFingerprint[32])`; every page birth caused by one admitted group shares
that digest and one group-wide split-ordinal stream. `PageId` is
`SHA256(UTF8("convex-crdt/order-page-id/v1\0") ||
StateScope || OrderIndexKey[32] || leftPageId[32] || TransitionDigest ||
splitOrdinal:u16_be)`. The per-group page-birth bound must reject before the
ordinal could exceed `u16`. Restore births no pages. Epoch, receipt pagination/timing,
checkpoint timing, local delivery order, and outer mutation batching are forbidden inputs, so every
fold from the same published base through the same official atomic group sequence derives the same
order root. Different feed histories may retain different acceleration roots even
when their canonical CRDT state converges; `stateRoot` and `pageDirectoryRoot` remain the
operation-set/schedule-convergent merge-state authority. <!-- law:crdt-order-root-determinism -->

Production begins at canonical empty order genesis and evolves only by replaying the official
atomic CGRP sequence from the previous published root. A bulk sorted-fact builder is a semantic or
test oracle only; it cannot publish an `OrderRoot`, replace an equal-cut root, or earn production
byte-equivalence credit. <!-- law:crdt-order-production-replay -->

The StateScope-bound `OrderDirectoryRoot` is
`UTF8("convex-crdt/order-directory-root/v1\0") || StateScope || indexCount:u64_be ||
NodeRef(directoryTreeRoot)`. Its immutable binary Patricia leaves are
`UTF8("convex-crdt/order-directory-page/v1\0") || StateScope || 0 || entryCount:vu32 ||
(OrderIndexKey[32] || NodeRef(OrderRoot))*`, sorted by raw index-key bytes and capped at 64
entries. Branches under the same page domain are `StateScope || 1 || prefixBits:u16_be ||
prefixByteLength:u8 || maskedPrefix || descendantCount:u64_be || leftCount:u64_be ||
NodeRef(left) || rightCount:u64_be || NodeRef(right)`. A branch splits at the first differing key bit, has exactly two children, and the
path is at most 256 branches plus one leaf; unused low prefix bits are zero. A flat lifetime
directory, duplicate key, overfull leaf, inconsistent count/prefix, missing referenced root, or
trailing byte is invalid. Root-pin removal therefore needs at most 64 child slots for a leaf, two
for a branch, and one for the root. <!-- law:crdt-order-directory-codec -->

Codec one order pages and metadata have closed byte grammars. `OrderPage` is
`UTF8("convex-crdt/order-page/v1\0") || StateScope || OrderIndexKey[32] || PageId[32] ||
pageTag:u8 || pageBody`. A leaf body is `itemCount:vu32 || (itemLength:vu32 || item)*`; item tags
0/1 are sequence open/close with `PositionId`, 2/3 are nonempty text slice with `ScalarId`,
checked `u16` scalar count, canonical visibility/UTF-8 and text close with `OperationId`, and 4/5
are tree-placement open/close with `PositionId`. A branch body is `childCount:vu32 ||
(PageId[32] || NodeRef(OrderPage) || OrderMeasure)*`, with 2..64 unique children and exact
decoded reference/measure agreement. <!-- law:crdt-order-page-codec -->

All four order metadata maps use the immutable keyed B+ grammar. A root is
`UTF8("convex-crdt/order-metadata-root/v1\0") || StateScope || OrderIndexKey[32] ||
mapKind:u8 || entryCount:u64_be || NodeRef(rootPage)`. A page repeats the domain
`convex-crdt/order-metadata-page/v1\0`, scope, index, and map kind; leaf tag zero carries at most 64
strict-unique raw-key-sorted framed key/value rows, while branch tag one carries 2..64
`firstKey || subtreeEntryCount || NodeRef` summaries. Empty is one empty leaf and 65 splits 32/33.
Map kinds are locator/version/parent/child-index 0/1/2/3. Locator tuples, the cut-free
`PageId -> NodeRef` version tuple, parent tuple, and
`OrderKind || Anchor || bitwiseNOT(PriorityKey) -> openPageId || closePageId` child tuple are
spelled completely in `DESIGN.md`. Root/child counts, first keys, global ordering, NodeRefs,
scope/index/kind/family, nonzero causal actors, minimal lengths, checked sums, and exhaustion are
strict; one point/predecessor lookup or insert/replace reads/COWs one path and an identical replace
writes nothing. <!-- law:crdt-order-metadata-codec -->

Every codec-one order measure component—historical anchors, visible items,
Unicode scalars, UTF-8 bytes, and UTF-16 units—is an unsigned big-endian `u64`.
All leaf/branch additions are checked exact arithmetic. A transition whose
result would exceed `u64::MAX` settles `limitExceeded` before writing any order
page, version, locator, parent, or directory row; wrapping is forbidden.
<!-- law:crdt-order-measure-u64 -->

A base is complete only when its feed prefix is contiguous through the cut; the clock witness
recomputes the context root; settlement contains exactly the newly durable current-scope feed
members through the cut; merge state contains exactly the effective applied origin/current-epoch
contributions; the page directory resolves only pages and aggregates for that state; the order
directory matches the exact feed cut and resolves its source-free acceleration; retention and
semantic roots recompute; and every referenced node resolves and verifies before publication.
Rejections never enter merge state. The order fixture resolves each accepted group's retained
sparse author-context publication, recomputes its clock root and maximum height, and derives
`causalHeight = maximumHeight + 1`; a caller height, missing publication, mismatched root/maximum,
or present actor leaf with zero counter or height is invalid. Its stale-epoch member carries an
old-epoch `CGRP/v1` and old-scope publication; the current processing cut records the terminal
refusal without applying an order node. A restored count-zero base reuses the source clock
`NodeRef` and the source `stateRoot`, `pageDirectoryRoot`, and `orderDirectoryRoot`
byte-for-byte. It recomputes a distinct context digest under the new `CausalScope`,
uses an empty new-scope settlement root, and verifies the complete source base rather
than trusting a revision-supplied digest. Future applied groups copy on write from the
lineage-scoped state/order roots. A nested restore selects another captured root triple
directly; it never constructs an origin overlay or increases an overlay depth. The active
epoch's independent origin owner pins every reused node before the revision owner may be
removed. Publication of
nodes, base owner, replica confirmation, and ahead-record removal is one transaction; a precommit
crash leaves the old base, while a lost response after commit reopens at the new base and makes the
receipt retry a zero-write duplicate. An unseen stale-epoch group that is otherwise authorized and
identity-admitted retains its authored old-scope identity/context evidence while the current
processing cut records the terminal refusal; it never enters the active epoch's merge or order
roots.
<!-- law:crdt-full-fold-base -->

A native hosted read independently performs exactly one descending indexed
`take(1)` for the latest feed entry, the greatest immutable checkpoint, and the
greatest `crdtReplicaFields.confirmedPrefix` in the requested lineage/epoch. It
chooses base `B` from the later checkpoint/confirmed-prefix candidate, or the epoch's origin-aware
genesis when both are absent. Equal base timestamps must carry byte-identical complete
`FullFoldBase` values, not merely equal feed prefixes; a mismatch is a storage invariant failure. Fixed `U` is the
greater of the latest feed timestamp and `B.throughCommitTs`, and is null only
when the feed and both prefix sources are absent. This definition remains exact
when packing has removed every feed entry at or before `B`; such removal is
valid only while the retained base remains. A working/ahead root, context
publication, wrong lineage/epoch, or prefix with an unresolved semantic node
reference is not a base. The feed suffix is queried as `(B, U]` with
`take(bound + 1)`; the
extra row produces catch-up and no materialized result. Base selection and
folding may not enumerate replicas, checkpoints, actors, normalized pages, or
feed history at or before `B`. A retained context publication resolves its `contextRoot` only to
the actor-clock `NodeRef` and derived maximum height; the context digest alone is never treated as
a physical clock-node locator. It is causal-membership authority, not a historical materialized-
state pin. Reference validity is proved from retained settlements against that clock and a merge
applies to the current working state roots. Revisions, checkpoints, and active restore origins are
the only owners that retain historical state/page/order roots; stable binding tokens resolve
against current semantic state and never pin a historical physical version.
<!-- law:crdt-feed-base-selection -->

A native receipt claim is exactly
`{ upperCommitTs, pageEntryCount, entries: [{ entryDigest, capsuleDigests }], result }`,
where `result` is the claimed `{ entryCount, prefixDigest, contextRoot,
stateRoot, pageDirectoryRoot, orderDirectoryRoot }`. It contains no start position. The component
starts from its own confirmed prefix, re-queries the indexed range through the
fixed upper timestamp with `take(receiptBound + 1)`, and independently derives
the count, order, entry and capsule digests, and result. A missing, extra,
skipped, reordered, changed, or over-bound entry writes nothing.
<!-- law:crdt-receipt-claim -->

Receipt folding updates the persistent sparse actor clock from the retained old root. Physical
`ClockPatriciaNode` is either a leaf carrying `actor[16] || counter:u64_be || height:u64_be`, or a
compressed branch carrying its canonical common-prefix bit length and masked bytes followed by two
nonempty child references and each child's committed full-depth sparse hash and maximum height.
Node refs bind the exact domain-separated bytes. Every newly published node is decoded to
exhaustion; its prefix, reference, child summaries, maximum height, and reconstructed normative
128-level sparse hash must verify. The exact immutable-node read set is the union of old Patricia
paths for changed actors and its exact write set is new verified Patricia nodes absent from the old
snapshot. A one-actor clock occupies one physical leaf; the 4,096-actor fixture occupies 8,191
physical nodes, has maximum path 17, and a 64-actor receipt reads and writes the exact derived 136
nodes while performing at most 8,256 semantic sparse hashes. Synthetic numbered writes, fake
summaries, corrupt bytes, and a full-129-physical-row-per-actor representation are invalid. The
durability fixture executes these paths independently in TypeScript and Rust.
<!-- law:crdt-receipt-clock-transition -->

Immutable state/page/order/value node bytes are content-addressed semantic data, but a physical row
is one lineage-owned logical-node version, never a shared refcounted singleton. Its noncanonical
lifetime key is `(lineageKey, ownerEpoch, logicalNodeKey, fromCommitTs)`; closing it records the
exclusive next commit timestamp and a replacement
version or tombstone for that logical key. Canonical edges continue to carry `NodeRef`, not the
lifetime key. One field has one coalesced feed row per outer transaction, intermediate member state
roots are never published or pinned, and the transaction folds all official members in memory
before persisting only final logical-node versions. A member ordinal in the physical lifetime key
is therefore forbidden overhead. Every durable revision, checkpoint, and active-origin pin names a
complete transaction-boundary feed prefix; no public revision can pin an intermediate member state
inside one outer transaction. Current versions remain. A closed version may be deleted only after an indexed range
proves that no revision, checkpoint, or active-origin retention cut
lies in its `[fromCommitTs, throughCommitTs)` interval. A retained version therefore always supplies a
physical byte copy for every root at its cut without graph tracing, a shared reference count, or a
mutable global head. Restore pins the source owner epoch and cut; nested restores add direct pins
and never create an overlay chain. Before replacing a current version, COW range-reads the first
checkpoint or root-pin cut at or after that version's `fromCommitTs`. Every committed cut is
strictly before the current transaction's commit timestamp. When none exists, it atomically deletes
the old version and inserts the replacement without comparing, serializing, or indexing the
unresolved `db.vars.commitTs`; a concurrent pin insertion conflicts with that range read. When a
cut exists, it closes and retains the old version. A same-transaction revision describes the new
post-state and cannot retain the old version. Physical reclamation is therefore driven only by the
logical keys the bounded COW already changes: fresh keys create current semantic state but no
closed garbage, and an unpinned replacement reclaims its predecessor in the same transaction.
Pinned versions cannot starve unrelated keys. `rev.remove({ numItems })` retains a private
removal-owned root/cut/traversal position after hiding the revision and deletes newly unpinned
versions through its existing paged retries before reporting `isDone`; explicit superseded-epoch
`crdt.remove` owns active-origin cleanup analogously. This is
physical representation reclamation; it cannot remove causal facts, settlements, visibility,
anchors, or any canonical node version covered by a retained cut. The durability fixture executes
4,096 alternating COW transitions and 4,096 one-time existing-key replacements, a pin release, an
enduring active-origin pin, pin-insertion OCC, rollback/retry, bounded steady-state storage, and
mutants for ignored pins, no reclamation, placeholder comparison, source lookup, partial commit,
and shared-refcount contention. Real Convex access counts remain an integration gate.
<!-- law:crdt-physical-node-lifetimes -->

`LogicalNodeKey` is the closed lineage-local identity of that noncanonical physical slot. A root
key is
`SHA256(UTF8("convex-crdt/logical-node-root/v1\0") || scopeKind:u8 || scope || rootRole:u8)`.
The only root pairs are `(scopeKind=1, CausalScope, rootRole=0 clock | 4 settlement)` and
`(scopeKind=0, StateScope, rootRole=1 state | 2 pageDirectory | 3 orderDirectory)`.
A child key is
`SHA256(UTF8("convex-crdt/logical-node-child/v1\0") || parentLogicalNodeKey[32] ||
edgeKind:u8 || selectorLength:u16_be || selector)` with exactly four edge kinds: <!-- law:crdt-logical-node-key-derivation -->

```text
0 fixedField:  selector = fieldTag:u8, for a named wrapper/root/manifest field
1 radixChild:  selector = prefixBits:u16_be || prefixByteLength:u8 ||
               zeroMaskedPrefix || side:u8, where side is zero or one
2 keyedEntry:  selector = keyLength:u16_be || canonicalKey, for family-page,
               directory, order, locator, mark-overlay, and other canonically
               keyed entries; when one record has several child refs,
               canonicalKey ends with that record's registered child-field tag
3 valueChunk:  selector = valueDigest[32] || occurrencePathLength:u16_be ||
               occurrencePath || chunkOrdinal:u32_be
```

Lengths are byte lengths, every integer is minimal in the enclosing codec, and the decoder must
consume the parent bytes completely while returning every child as `(EdgeSelector, NodeRef)`.
An array ordinal, page rank, physical component id, human label, or child `NodeRef` alone is never
a selector. Thus two logical positions may carry byte-identical `NodeRef` values and still have
different logical keys, and removal by a non-unique content-ref lookup is forbidden. Every root pin
stores and verifies its exact root `LogicalNodeKey` in addition to the root ref.
The non-unique `by_ref` lookup is qualified by `lineageKey` and may only find a byte-verified present
copy for that lineage. A same-ref row owned by another lineage is not retention evidence. Exact
interval lookup, pin safety, replacement, and removal use
`by_logical_version(lineageKey, ownerEpoch, logicalNodeKey, fromCommitTs)` exclusively.
That range selects the greatest `fromCommitTs <= cut` and then verifies
`cut < throughCommitTs` (or current infinity). It never collapses multiple retained intervals for
one hot logical key into one entry: removing one revision owner may delete only its exact
`(logicalNodeKey, fromCommitTs)` version after another retained interval and the current row are
proved safe.
<!-- law:crdt-logical-node-key -->

A private removal cursor is a canonical postorder stack of
`{ logicalNodeKey[32], node: NodeRef, nextChild:u16 }`. On every reopen the component reads the
exact logical version covering the retiring cut, verifies/decodes its canonical bytes, re-derives
each child's logical key from the decoded selector, and requires
`nextChild <= decodedChildRefCount`; it never follows an arbitrary row returned by `by_ref`.
Parents remain until every decoded child has been visited. The maximum stack is 528 frames: the
registered 520-level family `PageTree` route plus the root pin, state root, page directory, family
directory, family root, route root, value manifest, and terminal occurrence frames. The child
ordinal is `u16` because codec-bounded leaves can expose more than 64 refs; each codec must reject a
child count above 65,535. The fixture executes a 128-child node, an actual 528-frame chain, a
rejected 529th frame, duplicate refs at distinct logical keys, two retained intervals plus current
state for one hot key, crash/reopen, and malformed/preorder/collapsed-history mutants. Its
instrumented 64-node removal transaction derives 64 logical-version reads, 64 current-
version reads, zero returned checkpoint-pin documents, 64 returned root-pin documents, one cursor
read, at most 33 version deletes, and one cursor write—193 documents read and 34 written. These are
reference-store traces; real Convex meters remain required.
<!-- law:crdt-removal-cursor -->

The hosted OCC oracle starts every modeled transaction from literal actor/counter/height clock
state and derives each admitted transition through that same persistent sparse-clock update.
Logical conflict resources (`actorGuard`, replica, lifecycle, settlement, feed, and application-row
keys) remain separate from immutable physical clock-node writes. Physical write keys are verified
content hashes for new node bytes absent from the transaction's old node store; a numbered
`129 * appliedMembers` write formula is invalid even when its count happens to match. The formula is
only a hash-work ceiling. Real Convex retry and meter behavior remains deployment evidence.
<!-- law:crdt-occ-clock-transition -->

Hosted layout proof uses a source-free retained base and an instrumented store,
not exposed in-memory collections. Pre-base feed entries and source group bodies
are absent. The correct store surface is limited to point lookup, bounded indexed
range, complete-`NodeRef` lookup, actor-path update, and bounded
directory/page search. Every attempt derives
`{ pointLookups, indexedRangeLookups, documentsRead, bytesRead,
canonicalBytesDecoded, recordsDecoded, immutableNodesRead,
immutableNodesWritten, hashesComputed, documentsWritten, documentsDeleted }`
plus ordered range records, read keys, and write keys from actual accesses. A
caller- or fixture-supplied metrics object is forbidden, as are correct-subject
operations that scan all history, replicas, checkpoints, actors, or pages.
<!-- law:crdt-hosted-access-meter -->

Native clock and normalized-state nodes use semantic `NodeRef` values shaped
by `(family, codec, canonicalLength, rootHash)`, canonically encoded as
`family:u8 || codec:u16_be || canonicalLength:u32_be || rootHash[32]` with
families `clock = 0`, `state = 1`, `directory = 2`, `settlement = 3`,
`visibility = 4`, `capsule = 5`, `container = 6`, `register = 7`, `count = 8`,
`set = 9`, `map = 10`, `sequence = 11`, `text = 12`, `tree = 13`, and
`value = 14`. For canonical node bytes `B`, `canonicalLength = |B|` and
`rootHash = SHA256(UTF8("convex-crdt/node-content/v1\0") || family:u8 ||
codec:u16_be || canonicalLength:u32_be || B)`. Every root, directory edge,
child edge, and revision or active-origin pin stores that content identity, never a
physical component document id. A physical id may accompany storage as a
non-authoritative lookup hint, but it is excluded from canonical bytes and root
identity; readers verify it against the complete `NodeRef` and, when it is
missing or stale, use `take(1)` on a non-unique index over the complete
`(family, codec, canonicalLength, rootHash)` tuple. Duplicate count can never
make valid state unreadable. Physical ids are storage-local addresses only.
The physical index stores `family`, `codec`, and `canonicalLength` as exact
Convex int64 columns and `rootHash` as 64 lowercase hexadecimal characters;
canonical reference bytes still use the registered unsigned binary widths.
The complete-reference index is non-unique; admission must not read it to
deduplicate a write and must not call `.unique()`. A reader recomputes the
registered node-content hash and length from canonical bytes before accepting the
selected physical row. A selected row whose bytes do not reproduce its complete
`NodeRef` is an invariant failure, not permission to scan for a different
copy. <!-- law:crdt-node-identity -->

Codec-one normalized state uses immutable radix-partitioned family pages. `SemanticRoute` is
`SHA256(UTF8("convex-crdt/page-route/v1\0") || family:u8 || semanticKey)`. The partition key is
`SemanticRoute || bitwiseNOT(PriorityKey)` for history and `SemanticRoute` for projection and
aggregate pages. Complementing the priority makes ascending partition bytes preserve
the canonical descending priority order while keeping every candidate for one semantic key
contiguous. Records sort by `(SemanticRoute, semanticKey, PriorityKey descending)`, and a
duplicate `(semanticKey, PriorityKey)` is invalid. Exact `FamilyPage`, `StateRoot`, and
`PageDirectory` byte grammars are registered in `protocol/crdt/v1/DESIGN.md`. Page scope is derived
from the registered family: settlement pages consume
`CausalScope`, while merge-state history/projection/aggregate pages consume
`StateScope`; a decoder never accepts a caller-selected page scope. Partitioning begins at
partition-prefix zero and recursively splits an oversized page on the next of 520 history bits or
256 projection/aggregate bits. Empty children are omitted, prefix padding bits are zero, and
a single record or duplicate partition key may exceed the selected target but never the 32 KiB hard maximum. Values that would violate the
maximum are referenced `value` nodes. Thus membership and roots depend only on canonical keys and
bytes, never arrival order or physical component ids. History pages retain every candidate;
projection pages contain only flags-zero eligible winners, at most one greatest complete priority
per semantic key. The paired fact directory routes every history, projection, and aggregate leaf;
`stateRoot` commits the ordered history references but is not a substitute routing index.
Eligibility flags are `bit0 = hidden`, `bit1 = retracted`, and `bit3 = cycle suppressed`; bit two
and bits four through seven are invalid in codec one. Dynamic-owner activity is a bounded container
owner-path gate evaluated before descendant projection. It never rewrites or annotates descendant
family, value, mark, scalar, or order facts. A selector routes through projection/aggregate pages and
does not scan history to skip a false winner. Every directory embeds its complete paired
`stateRoot`; a stale pair is an invariant failure before output. Decoders bound before allocation,
verify minimal lengths, semantic routes, order, eligibility, root-bound subtree summaries,
recursively reachable cold references, complete child references, and exact
exhaustion, and decode only selected framed records. Codec one fixes 16,384/32,768-byte
target/maximum hot pages, 4,096/8,192-byte directory pages, and 65,536/131,072-byte cold value
chunks; changing them is codec two. Real Convex measurements calibrate work bounds but never reopen
the root shape. <!-- law:crdt-page-codec-v1 -->

Canonical values in normalized state are the already-validated production `CrdtValue` bytes, never
source operation/group bytes. `ValueDigest` is
`SHA256(UTF8("convex-crdt/value-digest/v1\0") || StateScope || totalLength:u64_be || valueBytes)`.
`ValueSlot` stores values through 1,024 bytes inline with that digest; larger values use a complete
`NodeRef(value)` to `ValueManifest`. Manifests partition the complete encoded value, in byte
order, into nonempty 65,536-byte chunks with at most three chunks and a 196,608-byte total maximum.
Each chunk and manifest repeats `StateScope`, total/value identity, ordinal/count/length as
applicable; the manifest count is minimal `vu32`; and each is accepted only after its complete
value-family node reference reproduces. A full
install verifies the whole digest; a later range read uses the verified manifest and reads only
intersecting chunks. Restore reuses the same lineage-scoped bytes and references exactly; another
lineage cannot reuse them as authority. <!-- law:crdt-value-codec-v1 -->

The codec-one merge-family payload registry is closed for `visibility`, `container`, `register`,
`count`, `set`, `map`, `sequence`, `text`, and `tree`. Tag `value = 14` is a cold content node
family, never a merge-history family or `StateRoot` entry. Semantic keys use only stable CRDT
identities, UTF-8 key bytes, and scoped value digests. Register candidates carry `ValueSlot`;
set/map/sequence/text/tree retractions retain the retractor identity and frozen coverage. Coverage
through 4,096 identities packs inline or into deterministic 16-KiB chunks referenced by one slot;
no giant fact is admitted. Sequence/tree inserts expand into separate value and placement facts.
Text retains one operation and stable scalar-id interval while splitting UTF-8 only at scalar
boundaries into deterministic 16-KiB fragments, so the 32,768-scalar limit never creates an
oversized fact or per-scalar row. Count
history carries the production signed-magnitude delta. Its aggregate uses `ExactCount = sign:u8 ||
magnitudeLength:vu32 || minimalMagnitude`, where zero is `00 00`, sign is one positive or two
negative, and magnitude is at most 57 bytes. The bound is complete: fewer than `2^200` possible
contributor operations times authored `|delta| < 2^256` gives `|sum| < 2^456`; 57 bytes are accepted
and 58 rejected. Sequence/text/tree family facts name their registered `OrderIndexKey`; ordered
viewport authority remains the separately paired `orderDirectoryRoot`, not a duplicate fact-page
rank structure. History PageTree nodes carry a hashed canonical summary. A single-key summary names
the semantic key, eligible count, and greatest eligible complete `PriorityKey`; it lets a 4,096-
candidate hidden-leader fallback choose one bounded path. Page-kind-three retraction aggregates
retain sorted active retractor identities per target, so hiding one retractor cannot revive a target
still covered by another. <!-- law:crdt-family-payloads-v1 -->

Text-mark codec one is a lineage-scoped immutable index, not a per-scalar table.
`TextMarkIndexRoot` binds `StateScope`, the text container, the independent text order-index
and anchor-locator roots, and distinct history, eligible-projection, and
expanding-boundary tree roots. Its domain-separated page/tree nodes carry sorted
route/offset directories and framed interval records under the same 16/32 KiB
hot-page limits. History preserves assign/retract identity, priority, key/value,
stable boundary anchors, both independent affinity bits, source-stable scalar
intervals, and author-context membership. Projection preserves only disjoint
winning intervals; the boundary tree indexes only expanding edges. Interior
later/concurrent inserts are included, and each admitted boundary insert expands
transitively according to that edge's affinity. Incremental text, mark, and
visibility updates rewrite only affected paths. Owner inactivity is checked once
through the bounded owner path and never rewrites descendants. Restore reuses the
exact lineage-scoped mark root/pages with zero mark writes. The exact domains,
payloads, access-derived meters, source-free viewport reads, limits, and mutants
execute in `hosted/native-component.json#textMarkIndex` in independent TypeScript
and Rust subjects. <!-- law:crdt-text-mark-index-v1 -->

Point mark reads do not stab the canonical interval-history tree. Codec one pairs
that history with a lineage-scoped lazy range overlay referenced by `orderDirectoryRoot`.
`MarkKey = keyLength:vu32 || UTF8(key)` is ordered by raw UTF-8 bytes and is the
pagination currency for `text.mark.list`. Stable `ScalarId` first resolves
through the text rope's anchor locator; the query follows one canonical dyadic
rope-cover path and k-way merges immutable mark-map pages. The accelerator domain
is `convex-crdt/text-mark-accelerator/v1\0`; it binds `StateScope`, the text
container, independent `OrderIndexRoot` and locator roots, plus overlay,
visibility, and boundary roots. It never binds its parent `orderDirectoryRoot`.
The subordinate domains are `convex-crdt/text-mark-{map-page,map-root,overlay-cover,
overlay-root,visibility-page,visibility-root,boundary-root}/v1\0`. Candidate
visibility is a separate COW bit-page tree, so hiding or revealing a mark spanning
one million scalars—derived from a legal 4,096-scalar seed and 31 later insertion
runs of at most 32,768 scalars—changes only a bounded visibility path and
accelerator root.
Interior insertion changes one counted-rope path and a bounded boundary path;
full-subtree overlays remain shared. Restore reuses the root with zero mark-node
reads or writes and one durable owner-pin write. The million-scalar, 257-key,
64-key-page vector also exercises a 30-node adversarial unaligned cover under the
40-node worst-case bound and kills scalar-span rewrites, full overlay scans,
favorable-alignment assumptions, stale summaries, and restore rebuilds independently
in TypeScript and Rust.
<!-- law:crdt-text-mark-overlay-v1 -->

`NormalizedCapsule` codec one is the exact closed byte grammar registered in
`protocol/crdt/v1/CHECKPOINT.md`: its domain and scope precede the group id; delta tags are only
rejected-none, applied-ordinary, and applied-visibility; ordinary records are independently length-
framed and use only normalized tags `0x80..0x91`; and unknown tags, optional suffixes, trailing bytes,
nonminimal lengths, and authored-operation tags are rejected. Frame index is source ordinal, so each
ordinary capsule carries exactly `1..256` frames including the narrowly registered `noEffect`
records. Codec-one values are inline. Frozen contribution/scalar sets are sorted, duplicate-free,
and encoded in the capsule; mark records carry both historical boundaries and the required two
affinity bits (bit one for expanding start, bit zero for expanding end); container owners are derived from a later value-bearing frame and a canonical path of
at most 16 segments. Cross-record semantics are validated before any settlement or feed write.
Persisted corruption is a storage invariant failure, never a new group disposition. The normalized
encoder admits at most 65,536 aggregate encoded owner-path bytes and 589,824 complete canonical
capsule bytes. It meters both incrementally, rejects the next byte as `limitExceeded` before a
durable write, and never relies on the authored-body ceiling as a proxy. The manifest-listed exact
fixture derives a conservative 564,909-byte maximum from all earlier meters, accepts the exact owner-
path boundary, rejects the next owner-path and capsule byte, recomputes every `NodeRef`, and runs
independent TypeScript and Rust structural subjects.
<!-- law:crdt-normalized-capsule-codec -->

The native hosted kernel persists no canonical group-body table. The local
outbox is the sole durable owner of exact authored bytes until a terminal receipt
is installed. Hosted admission decodes those request bytes and atomically
publishes only the ratified length-plus-hash fingerprint, terminal settlement,
normalized capsule, feed member, and derived immutable nodes. An exact retry is
classified by fingerprint and outer owner before semantic execution. Local bytes
are removed only by the fingerprint-bound acknowledgement transition after an
authoritative outcome exists; an ambiguous failure retains them. Rejected groups
use their settlement plus canonical no-delta capsule. <!-- law:crdt-no-hosted-source-bodies -->

The custom-CRDT portion of one outer application mutation is either absent or one
canonical `CBND/v1` frame. Its 11-byte header is `ASCII("CBND") || 01 ||
declaredBytes:u32_be || memberCount:u16_be`, followed by `1..256` members in
official application order. Each member carries one structured final or
provisional field lineage, `groupBytesLength:u32_be`, and one complete
`CGRP/v1` byte string; the decoder derives `FieldLineageKey` and `CausalScope` and
accepts neither from the caller. One frame admits at most 1 MiB of raw group
bytes, 1,024 operations, 64 distinct lineage keys, and 1,379,083 total bytes.
Each complete group is additionally capped at 262,144 bytes by codec-one
admission. `CGRP/v1.declaredBytes` retains its full structural `u32` domain so
identity bytes can be read for classification without allocating its body. An
existing hosted settlement/owner/fingerprint is classified first; an unseen
262,145-byte claim is context-free `limitExceeded` before durable identity
admission and publishes no group, actor, feed, or settlement row. The bundle
decoder derives that length from the framed member; it accepts no caller meter.
Repeated `(lineage key, group id)` with equal bytes is `duplicateMember`; unequal
bytes are `identityConflict`. Ordinary arguments, reads, revisions, schedules,
uploads, results, and after-images retain native Convex encodings outside this
sub-frame. The manifest-listed `production-codec/bundle.json` is the executable
byte contract; actual outer replay and Convex admission remain production-gated.
<!-- law:crdt-bundle-frame -->

`protocol/crdt/v1/hosted/durability.json` is the consolidated executable
reference contract for causally complete local scheduling, terminal receipt
installation, and acknowledgement. Its members are canonical `CGRP/v1` bytes;
the independent TypeScript and Rust subjects derive actor, counter, epoch, the
opaque `authorContextRoot`, length, fingerprint, and touched containers, and
reject supplied dependency arrays, metrics, container lists, identity keys, or
outer owners. `fixtureLimits` are
small test branch thresholds, never v1 production ceilings. The fixture proves
the language-neutral state machine but not local database atomicity, Convex
subtransaction error provenance, OCC behavior, or deployed component limits.
<!-- law:crdt-durability-reference -->

A native custom-CRDT field is component-authoritative state, not an eagerly
materialized column on the application row. Its environment adapter yields the
bounded `AuthorizedField` surface; native `ctx.db.get` does not synthesize an
unbounded field value. A hosted read fixes an immutable feed upper cut, selects
an exact-prefix base with no replica-ahead work, and folds only bounded capsules
and normalized pages needed by its selector. A CRDT-only outer mutation writes
no application-row after-image; a mutation that also changes plain state commits
that ordinary row write atomically with its CRDT members. An indexable preview,
timestamp, or aggregate is an explicit app-owned projection whose chosen key may
serialize writers; the kernel never patches one implicitly. This does not alter
the earlier `e.doc` row-overlay contract during migration. Within one outer
handler, a private transaction-local overlay makes earlier staged groups visible
to later bounded native reads; abort publishes neither the overlay nor a partial
group.
<!-- law:crdt-native-projection -->

The immutable outer owner of a hosted group settlement is `OuterOwner`, the
SHA-256 digest of `UTF8("convex-crdt/outer-owner/v1\0") || identityKeyRaw[32]
|| replayIdLength:u32_be || UTF8(replayId)`. Hosted code derives it from the
authenticated server-derived identity and the stable authored `replayId`; its
index spelling is `oo1_` plus 64 lowercase hex characters. `replayId` is at most
128 UTF-8 bytes. In v1 `identityKeyRaw` is exactly the 32-byte `IdentityKey`
digest; unauthenticated custom-CRDT writes are refused.
Outer-owner equivalence means equality of this authenticated identity and stable
authored replay pair, represented by equal `OuterOwner`, not equality of one
physical mutation attempt or row. The server always recomputes the owner under
current authentication and never accepts a claimed value. A Convex mutation-row
id cannot be the owner. Removing its full settlement crosses
`law:replay-settlement-horizon` and does not authorize recreating whole-mutation
idempotency. `mutationId`, fingerprints,
client ids, request ids, commit sequence, and settlement-row ids are attributes
or transport state, not substitute owners. Application refusal creates only
outer-attempt claims and no hosted group identity. A different outer attempt may
therefore reauthorize the honestly spent group id as unseen; after a terminal
group row exists, a different outer owner conflicts even when the canonical
bytes match. <!-- law:crdt-outer-owner -->

A collaborative field on a row inserted by its own mutation is addressed in
the client-authored replay by a retained provisional lineage alias. Convex
executes `ctx.db.insert` immediately inside the outer mutation transaction, but
the client cannot know the hosted row id before that handler runs; the captured
handler therefore maps the authored alias to the final field lineage inside the
same transaction. Its canonical preimage
is `UTF8("convex-crdt/provisional-field-lineage/v1\0") ||
identityKeyRaw[32] || mutationIdLength:u32_be || UTF8(mutationId) ||
insertOrdinal:u32_be || tableLength:u32_be || UTF8(table) ||
fieldLength:u32_be || UTF8(field)`. The alias is `pf1_` followed by the 64
lowercase hex characters of its SHA-256 digest. `identityKeyRaw` is exactly 32
bytes; `mutationId` and `table` are each at most 128 UTF-8 bytes, `field` at most
1,024, and the insertion ordinal is `u32`. The alias maps immutably and
atomically to exactly one `crdtFields._id`, survives retry, restore, and epoch
changes, is never reassigned, and is not created by a refused or rolled-back
attempt. Exact reoffer freezes `mutationId`, insertion ordinal, table, and field;
changing one authors a different lineage rather than a retry. The first page of
`crdt.remove` for the current detached field marks the live mapping retired and
installs its alias and original field id as a non-reassignable tombstone; a later
bounded final page removes the live mapping. Removing only a
superseded epoch retains the active alias and field lineage. After final lineage
retirement, a later field attachment uses a new final-addressed lineage and an
old provisional retry can never recreate or target it. A still cached outer
settlement reproduces normally; otherwise current authorization runs and the
retired alias refuses the complete bundle with nonpersisted `staleEpoch` and
`bundleRejected` response claims while creating no outer, field, actor binding,
or hosted group row. Client id, request id, replay id, commit
sequence, and final hosted row id are excluded from the derivation. <!-- law:crdt-provisional-lineage -->

- `rev`: a retained, restorable after-image of one Convex document. Public
  namespaces and identity fields use `rev` / `revId`, never `history`, `branch`,
  or `ref`. Internal type names and prose may use the full word `revision`. <!-- law:noun-rev -->
- `doc`: two senses, and the namespace root decides which is meant rather than the
  spelling. At the storage boundary a `doc` is a Convex document: `RuntimeStorage.doc`
  reads and writes rows, and `DocSurface`, `DocPage`, and `DocWrite` are that
  boundary's types, reachable only through a store binding and named as an export by
  no entrypoint. In application vocabulary a `doc` is a CRDT field whose value is a
  whole structural document rather than one scalar, the fourth field kind beside
  `text`, `count`, and `set`. Neither sense reaches the other's objects: no
  application `ctx` or client publishes the storage surface, and no store binding
  publishes a field kind. Do not put CRDT maintenance metadata under either one;
  `doc.get` would misleadingly imply that it returns the document, and `crdt` stays
  the maintenance namespace for stored field state. <!-- law:noun-doc -->
- `e.doc(projection)` declares a structural document field, `docField(...)` mints
  the authorization capability an app query returns, `ctx.db.doc.apply` durably
  imports one authored update, and `client.doc(...)` opens a `DocHandle`. <!-- law:doc-field -->

  The handle's nouns are `doc` (the caller's own collaborative document), `value` (the
  materialized projection), and the `dirty` / `rebind` / `error` statuses. <!-- law:doc-handle-nouns -->

  That one property is the only place a public type names the CRDT implementation,
  and it is forced: Embedded never constructs the document, so the handle and an
  editor binding are one runtime instance and no wrapper can stand in for it without
  destroying the property the field exists for. Everything else an application reads
  or writes is implementation-neutral, including the `kind` that `crdt.get` and
  `crdt.list` report. <!-- law:doc-engine-exposure -->

  The durable token is `"doc"`, the same word the public `e.doc` schema type uses.
  It was `"loro"`, translated at the read rather than migrated, while a vendored
  engine of that name was the implementation. That engine is gone, so the token
  names the kind rather than the library, and the rename is a breaking change to
  a column of four component tables, a local SQLite value, and a push-wire
  discriminator — data, not vocabulary. <!-- law:doc-engine-token -->

  Do not name any of this `crdt.*`. <!-- law:doc-crdt-naming -->

  A declared CRDT field holding no causal state reads as its kind's empty value —
  `""`, `0`, `[]`, `{}` — not as an absent field, because the empty value is what
  the field holds rather than a stand-in for what it does not. <!-- law:doc-empty-value -->

  That applies only where the schema declares the field required: under
  `v.optional(e.…)` an unwritten field stays absent, so an application that needs to
  tell never-written from empty says so by declaring it optional. <!-- law:doc-optional-absent -->

  A projection an empty document cannot satisfy is refused where it is declared,
  since every unwritten row of that table would otherwise be unreadable. <!-- law:doc-empty-projection -->

  A storage id declared inside a collaborative field is refused the same way, and
  for the mirror-image reason: the file reference counter diffs storage ids across
  a plain row's before and after images, so a reference the row itself never holds
  is never counted, stays at zero, and lets `file.remove` delete bytes the document
  still points at. The supported route is a plain replicated field beside the
  collaborative one. <!-- law:doc-no-storage-id -->

  A rejected write is not a verdict on what it carried. A terminated worker, a
  suspended runtime, and an indeterminate mutation all reject a write the store
  would have accepted, so the handle first re-derives the operations durable
  state is missing and offers them once more through the same authorized
  mutation. That re-offer names the operations under the `(peer, counter)`
  identities they were authored with — it is a retry of those operations, never
  a re-authoring of them, which is the one divergence a CRDT cannot heal. <!-- law:doc-reoffer -->

  The re-offer's own outcome is then classified, not assumed. Exactly two things
  are a verdict on the operations: a terminal mutation settlement, and a
  `ConvexError` — the value application and component code raise as their own
  answer, and the one error class every boundary between that code and the
  handle rebuilds as itself. Every other failure, a terminated worker and a
  crashed handler alike, arrives as a bare `Error` and names no verdict; the
  codes in `EMBEDDED_ERROR_CODES` cannot supply one either, because each of them
  names an infrastructure disposition and so is evidence for the transient case
  rather than against it. `rebind` therefore reports only a refusal the handle
  can point to. Any other failure, including one it cannot classify, keeps the
  session and its text, reports `error`, and parks the operations to re-offer
  when the field is next writable — an unclassifiable failure must never destroy
  authored text, because preserving it is recoverable and discarding it is not.
  An authoritative settlement skips the re-offer: it has already refused those
  operations downstream of this device. <!-- law:doc-verdict -->

  `rebind` carries `discarded`, the retiring session, alongside its `cause`.
  Discarding authored text is a reportable outcome, not a silent one: the
  retiring session holds the only copy of the operations the replacement lacks,
  and it is handed to status listeners before it is dropped so a refusal can be
  shown, exported, or re-authored. A handle must never destroy authored text
  without the application seeing it first. <!-- law:doc-discarded -->

- `storage`: the implementation boundary for bytes and durable records. Do not
  place revision or CRDT lifecycle operations under a public `storage` namespace. <!-- law:noun-storage -->
- `key`, `blob`, `file`, `id`, `ledger`, `mutation`, `clock`, `schedule`,
  `upload`, and `remote` remain storage or protocol nouns unless a separately
  documented public entity genuinely exists. <!-- law:storage-nouns -->

Public namespaces use singular nouns and `noun.[noun.]verb` grammar. Nest only
true sub-resources. Do not create a public namespace for one method; put that
operation on the closest existing entity until at least two coherent operations
justify the namespace. File organization does not by itself justify a public
namespace. <!-- law:namespace-grammar -->

The canonical public maintenance vocabulary is: <!-- law:maintenance-vocabulary -->

```text
crdt.get
crdt.list
crdt.remove

rev.create
rev.get
rev.list
rev.restore
rev.remove
```

`crdt.remove` removes the CRDT state of exactly one `expectedEpoch`: the current
epoch only once the field is detached, or an epoch already superseded by
`rev.restore` while the field stays active. Removing a superseded epoch retains
the field itself. It must reject the current epoch of an attached field. <!-- law:crdt-remove-epoch -->
`rev.remove` removes one retained revision and must reject the active revision. <!-- law:rev-remove-active -->
Blocking revisions are still revisions: enumerate them through `rev.list`, not
through a single-method `blocker` namespace. Checkpoints and payloads remain
private implementation details. <!-- law:blocking-revisions -->

Embedded exposes maintenance primitives but never chooses a removal policy for
application data. It must not remove, garbage-collect, retain, or restore
application data because of a write count, byte threshold, timer, cron, or
background heuristic, and it never invokes detached-state removal or revision
removal automatically. <!-- law:no-removal-policy -->
Only an explicit application call may start `crdt.remove`, `rev.restore`, or
`rev.remove`. <!-- law:removal-explicit-call -->
An application owns any scheduling or cron policy; Embedded schedules nothing,
and its maintenance operations must not call `ctx.scheduler`. <!-- law:maintenance-no-scheduler -->
Do not add threshold-triggered maintenance beyond the in-push representation work
defined below. <!-- law:threshold-maintenance -->
True causal garbage collection is not part of the public surface. <!-- law:causal-gc-private -->

Compaction is representation, not application data, so it is internal and has no
public entry point. It is the one operation Embedded starts on its own, and only
in the bounded form named here: a push may fold one CRDT field's own checkpoint
and tail into a new checkpoint because that mutation already read and verified
both. The retired wasm verifier imported them into Wasm; the native kernel verifies
canonical bytes directly in TypeScript. The fold reads nothing the push did not already read or
create as required semantic work, except the affected-key retention-cut range proofs registered by
`law:crdt-physical-node-lifetimes`; it never
performs a global duplicate scan. It cannot run outside a mutation the application itself called.
<!-- law:compaction-internal -->

The fold may remove at most one representation record. It is exactly one of: the
checkpoint its own output supersedes, of the same field and epoch; one feed entry
whose `committedAt` is at or before a retained, self-contained `FullFoldBase`
for that field and epoch; or one of two verified byte-identical physical native
node rows for the same `NodeRef`. It cannot combine choices. A checkpoint removal is skipped whenever a retained revision
references it or its blob is shared. A feed entry is removable only after every
root named by the dominating base resolves, the base has no ahead members, the same transaction
has point-read that exact feed row, and
the separate durable settlements for every entry member remain; a missing root,
settlement, or base skips removal. The base may be published in the same atomic
fold, so a crash exposes both base and deletion or neither. Pull always offers the
greatest complete base before its tail: a replica behind a removed entry installs
that base and never advances an old positional cursor across a gap. A retained
revision restores through its own complete base and is independent of feed-row
presence. A node removal is allowed only when the
same transaction has verified a second surviving copy; it cannot orphan a root,
edge, or pin because those address `NodeRef`, not the physical row. Selection
is deterministic within each choice; application code cannot select a row.
Missing or unequal bytes, the last copy, a compaction conflict,
or exhausted fold budget skips compaction and never refuses an otherwise-valid
push. Exact settled retries write nothing and do not compact. Concurrent cleaners
read the same copies, so Convex OCC leaves one survivor and a retry skips.
No causal effect, normalized fact, settlement, payload, revision, or document row is ever
removed this way. Anything wider stays prohibited: no folding a field the push
did not touch, no scheduler, and no timer. <!-- law:fold-single-removal -->

The mutually exclusive one-record fold above is separate from physical logical-version
reclamation. For each logical key the same bounded COW transition already changes, the latter may
delete that key's directly superseded version after the registered retention-cut range proof.
It changes neither a canonical root nor semantic history, reads no global sweep prefix, and is not
a fourth fold choice. <!-- law:physical-node-reclamation-not-fold -->

Because the fold rewrites a field's checkpoint inside one epoch, a checkpoint is
identified by `(epoch, throughCursor)` on both sides of the wire, never by epoch
alone. Every checkpoint manifest — the one `pull` reports per CRDT field and the
one each bounded checkpoint page repeats — carries `epoch`, and the local store
accepts a same-epoch checkpoint whose cursor advances, treats a repeat of the
same fold as a no-op regardless of install time, and refuses a cursor regression
or a kind change. <!-- law:checkpoint-identity -->

A CRDT field's `kind` is part of its durable identity, not a property of the
schema that declares it. Kind is immutable for as long as the field holds causal
state, on the device and on the server alike: a `text`, `count`, or `set` history
is a single mergeable container at the reserved value key, a `doc` history is
whatever containers the application authored, and neither can be read as the
other. The hosted field already refuses a pushed effect whose kind differs from
the one it records; the local store applies the same rule to durable state. <!-- law:kind-immutability -->

Three schema transitions therefore have three distinct, registered outcomes: <!-- law:schema-transition-outcomes -->

- A plain field that becomes a CRDT field (`v.string()` to `e.text()`) is a
  seeded conversion, not a kind change. The field holds no causal state, so
  nothing is reinterpreted: the row's stored plain value stays where it is and
  the first local edit seeds it under `SEED_PEER`, byte-identically on every
  device. Migration must carry this through. A row rebuilt from an after-image
  under the new schema no longer carries that plain value, so the seed exists
  only while the durable row predates the change. <!-- law:seeded-conversion -->
- A CRDT field whose kind changes while it holds causal state is refused, by the
  candidate copy, before the candidate is published and before anything is
  discarded, and the active store is preserved. Embedded does not
  reinterpret the history, and it does not silently start the field over: both
  would destroy collaborative state the application never asked it to destroy. <!-- law:kind-change-refused -->

  The failure names the table, the row id, both kinds, and the
  candidate generation. <!-- law:kind-change-message -->

  The supported route is to declare the new kind under a new field name and carry
  the value across in an ordinary replicated mutation once the store is open — not
  in `setup`, which `law:setup-device-only` forbids a replicated write; the old
  field is then removed by the ordinary `crdt.remove` path once the application has
  detached it. <!-- law:kind-change-migration -->

  A kind change on a field that holds no state is free and is never refused. <!-- law:kind-change-free -->

- A `setup` action writes device-placement rows and nothing else. It is a local
  function, so the placement rule refuses it a replicated mutation, and that refusal
  carries the migration's durability rather than merely tidying the call graph: a
  replicated row written during setup would carry no origin that survives
  `finalizePrepare`, so the very migration that created it would drop it. A device
  row is written with its own origin unconditionally and survives every later
  generation, which is what makes the candidate reset safe. <!-- law:setup-device-only -->
- A CRDT field the target schema no longer declares — dropped, or demoted to a
  plain field — keeps its state dormant in the generation rather than making the
  store impossible to open, the same disposition an incompatible originated local
  field already gets. A later release that declares the same field and kind again
  reclaims it. <!-- law:dropped-field-dormant -->

The candidate CRDT repository copy is the one part of a generation that is
transplanted rather than rebuilt from origins, so a candidate projection reset
must leave it standing and rewind the copy that produced it. Every copy write is
therefore idempotent: re-copying an identical manifest, checkpoint, or effect is
a no-op, and the same effect id carrying different causal bytes is refused. This
is a property of the copy, not of `crdt.effect` appends, which stay append-only. <!-- law:copy-idempotence -->

Expiring internal replay envelopes and protocol leases is transport correctness,
not application maintenance. A durable replay envelope references the single
staged CRDT effect or retained revision blob; it never stores a second copy of
causal bytes. Expiry may remove only uncommitted transport state or a lease; it
must never mutate or remove canonical document, applied CRDT, revision, or file
records. <!-- law:envelope-expiry -->

The durable local outbox pipelines only along canonical causal provenance. A dependent envelope is
dispatchable after every locally produced authored-context or operation-reference prerequisite has
been durably submitted earlier in topological order; a terminal-applied receipt or pulled
canonical/normalized context is immediately sufficient. Submission is not settlement. If the child
reaches the host before a prerequisite, the missing indexed context/reference read OCC-retries or
private-aborts the complete outer transaction with no hosted write. After one private abort the
child is durably parked until prerequisite progress, so retries do not spin; lost response and
reopen preserve that state. A rejected prerequisite refuses descendants, while independent work
continues. No hosted waiting row, dependency array, scheduler, or polling loop exists.
<!-- law:replay-causal-pipeline -->

The full outer mutation settlement is the sole whole-mutation idempotency
record. Embedded retains no permanent compact or irreducible outer skeleton.
Before acknowledgement, the official client atomically installs the terminal
local outcome and a durable acknowledgement intent bound to the replay id and
exact full fingerprint while removing the replay envelope from dispatchable and
reoffer state. Only that intent may acknowledge the hosted settlement. The host
authenticates its owner and compare-deletes the exact fingerprint, returning a
closed internal result that distinguishes `deleted`, `absent`, and
`fingerprintConflict`; absence under a different owner is not proof of absence.
The client removes the acknowledgement intent only after `deleted` or proven
`absent`, and retains it while any conflict is unresolved. A crash therefore
leaves either a replayable envelope whose hosted settlement still exists or an
acknowledgement intent with no replayable envelope, never the inverse.
<!-- law:replay-settlement-acknowledgement -->

Hosted settlement removal is an irreversible idempotency horizon. A later manual replay,
whether ordinary-only or mixed with CRDT members, is a new application
execution. Persistent exact applied members are admitted CRDT no-ops and exact
rejected members reproduce their stored code. Ordinary writes, schedules,
uploads, insert allocation, result validation, and unseen CRDT members run again
under current authorization and create a new full settlement. Group rows never
reconstruct the removed whole-mutation result or insert results. While a full
settlement remains, reusing its outer owner with a different full fingerprint is
an outer replay conflict before handler execution, not an application rejection
or group disposition.
<!-- law:replay-settlement-horizon -->

Only a replay-bundle member actually reached by the handler and then authorized
and identity-admitted may establish a hosted actor binding or new group row. An
actor-owner conflict or conflict with an existing group is outer-only and
mutates neither primary row. When one newly admitted member terminates in a CRDT
semantic rejection, earlier newly admitted members settle durably as
`bundleRejected`, the failing member settles its exact closed code, and later or
otherwise unreached members remain outer-attempt claims. Exact existing applied
members remain applied when a sibling fails; their `bundleRejected` result for
that new execution is outer-only. Exact existing rejected members reproduce the
existing row and code without rewriting it.
An application `ConvexError`, including one caused by omitted, reordered, or
mismatched official applies, rolls back every speculative CRDT field, actor,
group, alias, and application row; all member claims remain outer-only. A
private replay abort publishes no application or CRDT state. <!-- law:replay-member-phases -->

A hosted custom-CRDT field lineage is the explicit sum of a final-addressed
lineage and a retained `pf1_` provisional alias. Actor and group ledgers key the
immutable member of that sum; they are never promoted or rewritten from alias to
final identity. A successful inserted-row transaction installs only the
immutable alias-to-`crdtFields._id` mapping. A semantic-invalid group keyed by
the alias may coexist with a later mapping only when that later authorized
transaction executes a matching insert whose authenticated identity,
`mutationId`, insertion ordinal, table, and field derive the same still-unbound
alias. A CRDT member without that insert cannot mint the first mapping.
Application refusal creates no
field, mapping, actor, or group row, and a concurrent mapping collision aborts
and rolls back the complete outer transaction. <!-- law:crdt-hosted-lineage -->

Hosted actor binding is exactly `(field lineage, ActorId) -> IdentityKey`.
There is no hosted authoring session, device lease, or public actor setter.
Exclusive writer locking, complete-state actor recovery, and counter reservation
are local binding responsibilities. The host does not claim that two devices of
the same principal copying one actor's state can be detected as distinct
sessions. <!-- law:crdt-hosted-actor-binding -->

Same-identity actor copying must nevertheless converge or refuse through causal
and group-identity rules; lack of a hosted session detector is not permission to
accept divergent history.
<!-- law:crdt-actor-copy-convergence -->

The replay abort signal is private and authenticated. The application observes
only a sanitized ordinary error; the captured handler becomes poisoned, so a
user catch-and-continue cannot commit or schedule later work. After the handler
returns or throws, the generated wrapper rethrows the private signal. Only the
outer lexical catch may recognize it, after authenticating a fresh secret
attempt nonce and the complete bundle fingerprint. The nonce never appears in
arguments, results, logs, settlements, or application-visible causes. <!-- law:replay-private-abort -->

The first page of current-detached custom-CRDT removal atomically installs the
one non-reassignable lineage tombstone and starts removal. A cached full outer
settlement is classified first. Without it, a retry against the tombstone runs
current authorization and returns only nonpersisted `staleEpoch` for the retired
member and `bundleRejected` outer claims for otherwise-valid siblings; it creates
no outer row, group, actor, mapping, or per-attempt growth. Later bounded pages delete canonical
rows before the final field/mapping removal and leave exactly one tombstone, with
crash/retry idempotence at every page. Identity-before-epoch classification
applies only to a non-retired lineage. Removing a superseded custom epoch is
allowed only when the active restore source is independently proved
self-contained. <!-- law:crdt-remove-hosted-lineage -->

The closed terminal member-claim rejection union is `identityConflict`,
`staleEpoch`, `limitExceeded`, `dependencyRejected`, `dependencyExcluded`,
`invalidGroup`, and `bundleRejected`. `identityConflict` is an outer-only
pre-admission result: it is never written to a newly durable group, capsule, or
feed settlement. After handler authorization and identity admission, a newly
durable rejected group uses exactly one of the remaining six codes. Detailed
diagnosis travels only as a bounded nonpersisted `cause`; actor and
existing-group conflicts and every failure before identity admission remain
outer claims. An unknown or self-establishing author-context root and an absent
operation-referenced contributor are nonterminal private aborts that roll back
the outer transaction without a group settlement. A referenced contributor
must have same-lineage provenance and belong to the authored context or active
restore origin. The readable dependency-array oracle may diagnose a structural
cycle, but root-only production has no `dependencyCycle` disposition. A handler
schedule or membership mismatch is an outer application rejection, not another
group code. <!-- law:crdt-group-rejections -->

### Public argument and return shapes

- Public facades take `ctx` followed by one object argument. Component functions
  define one flat argument object. Do not add positional domain arguments or
  `input` / `opts` envelopes. A function whose argument is a discriminated union
  is the one exception, because a Convex `args` record spells argument names as
  its keys and so cannot carry a top-level union; that union takes the name
  `request` and no other. <!-- law:facade-arguments -->
- Use `id` for a primary entity identity, `ids` for batch identity, and
  `<entity>Id` for a foreign identity. Revision operations whose authorization
  and idempotency require the document identity use the complete
  `{ table, rowId, revId }` tuple. CRDT field operations use
  `{ table, rowId, field }` and include the expected epoch when a destructive
  transition must compare against one exact generation. Custom CRDT identity
  types use the noun plus `Id`: `GroupId`, `ContainerId`, `OperationId`,
  `ElementId`, `ScalarId`, `NodeId`, and `PositionId`. Their fields still obey
  the general rule: the addressed or returned entity's primary identity is
  bare `id`, while a reference to another entity is `groupId`, `containerId`,
  `operationId`, `elementId`, `scalarId`, `nodeId`, or `positionId`. `epoch`
  names a generation value, not an id alias, and therefore does not become
  `epochId`. <!-- law:id-argument-names -->
- `list` filters live under optional `where`. Sorting uses `orderBy` and `order`. <!-- law:list-filters -->
- Pagination input is `paginationOpts`; pagination output is exactly
  `{ page, isDone, continueCursor }`. <!-- law:pagination-shape -->
- A single `get` returns the entity or `null`. A naturally bounded `list` may
  return an array; otherwise it must paginate. <!-- law:get-list-shape -->
- Public maintenance commands are explicit, idempotent, and independently
  revalidate advisory reads. They must be directly composable with Convex crons,
  `ctx.scheduler`, Workpool, CLI calls, and retries. <!-- law:maintenance-composability -->
- Do not build a parallel request/status/cancellation system when Convex
  scheduling primitives already own orchestration. Expose durable status through
  the entity's existing `get` / `list` result when status is part of that entity. <!-- law:no-parallel-status -->

### Id currency across the replication boundary

A document has two ids and they are not interchangeable. The local id
(`table|<32 hex>`, minted by `createId`) is the application's currency: it is the
only id a replicated read may publish and the only one `v.id()` validation, an
index, or a `db.get` resolves without a lookup. The hosted Convex id is wire
currency: it belongs to the deployment, to a retained result's addresses, and to
`remote.*` functions, which run on the deployment and speak only in it. <!-- law:id-currency -->

The rule is symmetric. An application never sees a hosted id from a replicated
read, and never sees a local id from a `remote.*` function. Between them sit
exactly three translation seams, and each one is total for the values it carries: <!-- law:id-seams -->

- Reads: `reconstruct` turns one retained result entry into an application value.
  Every id it emits is local — the addresses it splices, the `_id` of a
  projection the server could not match whole, the hosted `_id` a dirty-deleted
  row's retained base carries, and every `v.id` position the function's `returns`
  validator declares. An id with no local twin is the same storage-invariant
  fault an unmapped address is, because a pull ships every row its query read;
  the tick reports it as `EMBEDDED_DESYNC` and the local compute answers instead. A retained
  entry itself keeps hosted ids: it is device-independent and outlives any one
  replica's id map, so translation belongs at the read, never in the stored entry. <!-- law:id-seam-reads -->
- Arguments: a hosted id is admissible at a `v.id` position for either function
  kind, and admission substitutes its local twin when the row is disclosed. A
  query admits an undisclosed one verbatim and runs foreign, unless its `returns`
  validator declares a `v.id`: an undisclosed id cannot be translated at the read
  seam and publishing it back is the widening `law:id-no-widening` forbids, so the
  query is refused at admission rather than after it has run. A mutation is
  refused at admission whatever it returns, so it never runs against a row it
  cannot read. <!-- law:id-seam-arguments -->
- Mutation results: the `returns` validator names the id positions a replay
  compares, so a result's ids cross as hosted and come back as local. <!-- law:id-seam-results -->

Do not resolve a mismatch by widening `v.id()`, by publishing the hosted id, or
by dropping the row. Any of the three loses the property that makes a local id
worth having: that whatever the application read, it can write back. <!-- law:id-no-widening -->

### The pull page-commit invariant

Acceptance of a delivered pull change is a statement about the local store, never
a cache of the last wire message. Convex delivers subscription _transitions_, so
a driver whose in-memory acceptance outlives the data it described is never woken
to reconsider, and a store emptied underneath it — a devtools reset, browser
storage clearing, OPFS eviction, partial corruption — could otherwise never be
refilled. A delivered change may be skipped only while the store currently holds
a projection for `(table, serverId)` carrying the same `plainHash` and `rev`, and
only while the row that projection describes is still readable. That is one
indexed point read per changed row in the delivered page, bounded by page size. <!-- law:pull-acceptance -->

The page write then holds the matching invariant: once a pull page commits, every
row that page disclosed resolves locally — its server id maps to a local id, and
that local id carries a projection whose document is readable or is a local edit
awaiting its push. Disclosure is the page's membership plus the rows it wrote
projections for; a retained result received before its first cursor stays
cache-only and claims no projection dependency. The invariant is enforced at
exactly one place, inside the `remote_page_write` transaction, so a violation
rolls the page back and is attributable to the write that created it rather than
surfacing layers later as a document missing under a server id. <!-- law:pull-commit -->

A first violation is recovered, not reported: the driver drops its in-memory pull
acceptance and reprocesses the delivered result against the store, which is
enough whenever the driver was merely behind. Only a repeat violation on the same
page is the `EMBEDDED_DESYNC` failure state. <!-- law:pull-desync-recovery -->

### Connection status values

`connectionState()` reports two independent lifecycles, and a value from one
never stands in for the other. `local` is the device runtime: `idle`,
`starting`, `ready`, `failed`, `closed`. `replication` is durable push/pull:
`disabled`, `starting`, `offline`, `online`, `blocked`, `error`, `closed`. <!-- law:connection-lifecycles -->

`blocked` and `error` name different faults and must not be collapsed. `blocked`
means replication never ran because the local runtime failed to open — a
storage, migration, or wasm fault, reported identically on `local.failed`.
`error` means replication itself failed while the local runtime is usable. An
app that renders both as one "sync error" sends its reader looking for a
replication bug that is really a local one; adding a status that conflates them
again is a regression. <!-- law:blocked-vs-error -->

### Devtools views

The devtools panel's tab identifiers are `activity`, `data`, `replication`,
`crdt`, `storage`, `scheduler`, and `functions`. `replication` renders the
`type: "remote"` diagnostic stream; `crdt` renders device-local collaborative
field state. Neither issues a network round trip: `crdt` reports only what the
local store holds and names `detached` and server-side `compaction` as
unavailable rather than fetching them. <!-- law:devtools-tabs -->

The panel renders the diagnostic stream in-page, which no terminal, headless
run, or remote session can read. `startEmbeddedDevtoolsSink` forwards that
stream to the dev server, which writes it to a local JSONL file during
`vite dev` only. TanStack's own bus carries browser events to server listeners
but not to its SSE clients, so the log is the supported way to read the stream
outside the browser. Forwarding is best-effort telemetry: it disables itself
when the collector is absent and never fails a client operation. <!-- law:devtools-sink -->

One log holds exactly one dev-server run. The prior run is renamed aside to
`*.prev.jsonl` at startup and never merged into the current file, because a log
spanning restarts cannot be read: each client's `at` clock starts at zero, so
interleaved runs produce a timeline that is not one timeline. Each line is
`{ event, seq, session }` — `session` identifies one page load, `seq` orders the
run — so reloads and concurrent tabs stay separable within a run. <!-- law:devtools-log-shape -->

### Failure reporting

An error code is a closed disposition, not a diagnosis. When several distinct
conditions settle under one code, the code is not widened — the failure carries
a `cause` alongside it. <!-- law:error-code-closed -->

- `cause` is the registered name for a bounded reason a closed disposition was
  reached, shaped `{ code?, message }`: `code` is the originating error code
  when the failure carried one, and `message` is that failure's text truncated
  to 512 characters. It is reported, never persisted — the durable record keeps
  the closed code alone, and untrusted application text never enters a wire
  shape that is closed to `code`. Do not name this `reason`, `detail`, `error`,
  or `info`. <!-- law:cause-shape -->
- A per-tick first-failure summary is `<lane>Error`: `pullError` and
  `pushError`, each a single `code: message` line for the first failure that
  lane saw in the merged tick. <!-- law:lane-error -->
- A validation message names the failing value's path, and distinguishes an
  absent required field (`… is required but absent`) from a value of the wrong
  type (`… must be a string; received a number`). A failure on a stored row also
  names the table, the row id, and the candidate generation the row was
  hydrated into. <!-- law:validation-message -->
- Every code the application can receive is registered in `EMBEDDED_ERROR_CODES`
  with the disposition it names, and a code it can receive but cannot find there
  is not closed. The two connection lifecycles each end in a residual
  disposition, and those are what make the set closed rather than open-ended: a
  local fault no narrower code names is `EMBEDDED_RUNTIME`, and a replication
  fault no narrower code names is `EMBEDDED_REPLICATION`. A narrower registered
  code always wins where the failure carries one, and neither residual is
  widened to explain itself — the reason travels in the message. <!-- law:error-code-registry -->
- `EMBEDDED_DESYNC` is the closed disposition for a replica that cannot resolve
  what the deployment disclosed to it. It is a code, never a status: it reaches
  the application as `pullError` on the tick and therefore as
  `replication: "error"`, and it must not be reported as `blocked`, whose fault
  is a local runtime that never opened. <!-- law:desync-disposition -->
  The failure names the table and the row id the pull page-commit invariant
  rejected. <!-- law:desync-message -->

Authored file and folder names under package source, tests, and scripts are one
lowercase word; use folders for broad, meaningful scopes instead of kebab-case,
camelCase, snake_case, or folder-per-test segmentation. <!-- law:file-naming -->

## Test lanes

Every lane is one of three tiers, and the tier decides what a green result is allowed to mean. <!-- law:lane-tiers -->

- **Gate lanes** run on every change and must be green: `unit`, `runtime`, `storage`, `server`,
  `surface`, `browser`, `webkit`, and `demo`. `vp run ready` and CI run all of them. <!-- law:gate-lanes -->
- **Durability lanes** are gate lanes that assert a user's characters are still there afterwards
  rather than that a pixel appeared. `demo` is the only one today. They must never be given
  `retry`: a liveness flake retried into green is a masked data-loss bug, which is the exact class
  these lanes exist to catch. <!-- law:durability-lanes -->
- **Quarantined lanes** are runnable and red — kept red on purpose rather than deleted, because the
  failures are findings. `remote` is quarantined today; `metal` is quarantined today as well. Each
  carries its own entry below. A quarantined lane is not in
  `ready` or CI, and it stays quarantined only while an entry here names what is wrong with it. <!-- law:quarantined-lanes -->

A gate lane that drives a browser needs that browser installed by the workflow that runs it, and by
`scripts/setup.ts` for the machine a person runs `ready` on. A lane whose browser is installed
nowhere does not report red, it reports nothing: it raises out of the provider before its first
test, which is the shape a lane takes when it has never run. <!-- law:gate-lane-browsers -->

A lane that can silently execute fewer tests than it holds proves nothing, so the counts live in
`packages/embedded/tests/testkit/lanes.ts` and the lane script fails a short run. A lane that wrote
no report ran nothing and is counted as the shortest run there is, never as a pass. A lane script
driving more than one lane runs every one of them, because a lane cancelled by an earlier lane's
failure is a lane that cannot fail. A lane whose inputs are environmental checks them in
`globalSetup`, before any test, so "this lane could not run" is a named failure and never a
skip. <!-- law:lane-counts -->

### The custom-CRDT hosted reference corpus

`protocol/crdt/v1/hosted/native-component.json` is manifest-listed normative reference-contract
evidence. Its independent TypeScript and Rust subjects close only the language-neutral byte,
state-machine, root-composition, bounded-access, and mutant outcomes they execute; they are not a
deployed Convex component or production transaction evidence. Real component schema/index behavior,
Convex document/transaction meters and OCC traces, wrapper authorization/error serialization, and
the installed deployment's commit-timestamp witness remain external implementation gates. A green
reference subject must never be reported as satisfying those external gates. The strict manifest
rejects every unlisted JSON except the explicitly named research files. <!-- law:crdt-native-component-corpus -->

### The `remote` lane

`packages/embedded/tests/remote/` runs against an isolated fixture deployment, never the
application deployment. Its safety check refuses to run unless `contract:read` answers with the
fixture sentinel, and that check must not be weakened — it is the only thing between a test run and
the user's data. Satisfying it means genuinely deploying `packages/embedded/tests/fixture`: <!-- law:remote-fixture-safety -->

1. `vp run @estifanos-sh/convex-embedded#build:ts` first — `tests/fixture/convex/convex.config.ts`
   mounts the component from `dist/component`, and a stale `dist` fails in ways that read as a
   Convex bug. <!-- law:remote-fixture-build -->
2. Deploy the fixture from `packages/embedded/tests/fixture`, and put its
   `CONVEX_EMBEDDED_FIXTURE_ADMIN_KEY` in that directory's `.env.local`. <!-- law:remote-fixture-key -->
3. Pass `VITE_CONVEX_URL=<fixture url>` in the child environment. `resolveDeploymentUrl` reads the
   process environment before the root `.env.local`, and the root `.env.local` must not be
   rewritten — the development server depends on it. <!-- law:remote-lane-setup -->

The lane is quarantined because it has drifted from the product while it was unrunnable: 25 of its
36 failures are one root cause, a hosted `documents:write` that the server now refuses because
`documents.body` became a collaborative field, so the tests cannot seed a row. <!-- law:remote-quarantine -->

### The `metal` lane

`packages/embedded/tests/metal/` drives five real browser devices against the workspace deployment
— the same `VITE_CONVEX_URL` the demo reads, not the `remote` lane's isolated fixture. Its one
correctness test covers what no gate lane covers: a late-joining device importing the history it
missed, two devices editing offline and converging on reconnect, and a `rev.create` snapshot
restored across devices. `demo` reaches the same deployment but drives two clients and no
revisions. The lane's other two files are the `bench:metal:*` benchmarks, which `scripts/bench.ts`
drives through `--project metal` and which skip unless their environment opts in.

The lane is quarantined because it drifted from the product while nothing ran it. Its first
failure — `unknown embedded function: documents:read`, from a `tests/metal/convex/` barrel whose
`export * from` produced `embeddedManifest = {}` — is fixed: the bundler resolves re-exports, and
`tests/metal/convex/embedded.generated.ts` now carries the five `documents` and two `remote`
registrations the root modules define.

Four drifts remain, none of them yet observed running, because nothing has driven the lane since
the manifest was repaired: `rev` is not re-exported into the metal directory at all, so
`rev:create` and `rev:restore` name nothing; `documents:revision`, which the snapshot preview
calls, exists nowhere; `documents:write` with `{ id, title }`, which every title edit in the
harness sends, is now refused because an existing title changes through splices; and `splices` now
edits `title` rather than `body`, while `documents:read` returns a summary carrying no `body` for
the harness's `MetalDocument.body` to read. <!-- law:metal-quarantine -->

## Fakes

A fake stands in for a real thing only when it can pass the same file the real thing passes, and
the file must be run against both. A fake that is more permissive than the thing it replaces does
not fail to catch a bug — it certifies the bug as correct, which is strictly worse than no test.
Three tests pinned the reserved WebSocket close code `1009` as expected behaviour because the fake
socket accepted any code; the transport tests now open a real `WebSocket` against a scripted
loopback server (`packages/embedded/tests/testkit/socket.ts`), and reintroducing `1009` fails four
of them. <!-- law:fake-parity -->

The same rule governs fixtures. An id a test mints must come from the production constructor or be
checked against the production grammar before the test sees it, because a fixture id that quietly
fails `isLocalIdShape` reads as a hosted id and the discriminator under test is never exercised.
`packages/embedded/tests/testkit/id.ts` is the only place tests mint ids, and `toBeLocalId` /
`toBeHostedId` (`tests/testkit/matchers.ts`) are implemented from the id-grammar module itself so
an assertion and the product can never disagree. <!-- law:fixture-ids -->

Prefer a real dependency with a scripted server over a fake with a scripted shape. Keep a fake only
for a schedule the real thing cannot physically produce, and then run the same file against both. <!-- law:real-over-fake -->

## Layout

Generated and scratch paths stay out of source control (see `.gitignore`): build
outputs live in `dist/` (bundles) and `target/` (Rust), and bench artifacts write
to `packages/embedded/tests/bench/.out/`, never the package root. <!-- law:scratch-paths -->

Root tool config is `.fallowrc.json` (dead-code baseline) and
`rust-toolchain.toml`. <!-- law:root-config -->

Test harness code — Playwright page installers, bench orchestrators, and
option/env readers — lives in `packages/embedded/tests/browser/harness/` and
`packages/embedded/tests/bench/harness/`. <!-- law:harness-placement -->

Runner-facing setup shared across lanes — `globalSetup` modules, `setupFiles`, id
fixtures, and the scripted socket server — lives in
`packages/embedded/tests/testkit/`. <!-- law:testkit-placement -->

The per-project vitest definitions sit under `packages/embedded/vite/`, so
`vite.config.ts` is imports plus one `defineConfig` assembly and nothing else. <!-- law:project-definitions -->

## Anchors

A law's prose runs from the previous HTML comment to its own `law:` anchor, so the anchor is what
makes a passage a law, and a passage carrying none is not merely unregistered — it is read as part
of the next law down and so reads as covered. Every paragraph and every list item between the first
anchor and the last therefore closes with an anchor of its own, and a table or fenced block stands
as the exhibit of the anchored passage above it. A new normative passage means a new anchor and a
new registry entry in the same change. <!-- law:anchor-coverage -->

## Findings — recorded observations, not law

Everything above this heading is normative and stays true until someone changes the code it governs.
Everything below it is an observation: it was true of one probe, on one date, and it can go stale
without anything failing. Nothing here carries a `law:` anchor or a registry entry, and nothing here
may be cited as a rule. Every entry states the date it was recorded and the artifact or probe it
came from; an entry whose evidence is older than the code it describes is a question, not an answer.

This section is last in the file on purpose. A law's prose runs from the previous HTML comment to
its own anchor, so any passage placed between two anchors is read as part of a law; after the final
anchor, nothing can scoop this up.

### The `demo` lane's failures — recorded 2026-08-31

**Superseded as a tally by the 2026-09-01 entry below; its refutations still hold.** `demo` is
currently red on six of its seven tests, and those are open product bugs, not lane bugs.
Two symptoms are recorded: `EMBEDDED_DESYNC` raised out of the retained-result read path, and a body
that does not materialize for a client that did not author it. **The cause of the first is not
established.** What follows is the evidence and the refutations, and it is deliberately short of a
diagnosis; do not read a cause into it.

Everything below about the lane's own behaviour came from one artifact,
`packages/embedded/tests/browser/.out/demo.jsonl`, which was already stale when this entry was
written — dated 2026-08-29, before the then-current `src/runtime/cache.ts` and `src/schema/id.ts`
(both 2026-08-31), with recorded strings carrying no `table/` segment, the pre-rewrite message
format. **Corrected 2026-09-02: that file no longer exists.** One log holds one run, so the three
demo runs of 2026-09-01 overwrote it; the file at that path today is the 09-01 artifact recorded
under the entry two sections down — 23 lines, eight probes, every one `errors: []`, and not one
`unmapped id` string anywhere in it. Nothing below can be re-checked against its own evidence, and
nothing in the current file corroborates it. Treat the readings in the next paragraph as a record
of what a since-destroyed artifact was read to say, not as a claim about the lane.

What the 08-29 artifact was read to show: every recorded failure carried the one signature
`unmapped id ... at /1/_id`, and the id was always the document the _preceding_ test created, never
the page's own. Index 0 is the page's own row, whose twin its push settlement minted; index 1 is
the first foreign row. It recorded one error string per probe, so how often the throw repeated
within a run was not something that file answered. Re-establishing any of this means running the
demo lane again and reading the artifact it writes; the 09-01 runs did not reproduce the signature.

Two readings this entry previously recorded as fact are false, both established by probe against
the real code:

- _"An inline id is not an address, so it is in none of the disclosure, verification, or retention
  sets."_ False. `QueryCapture.read()` (`packages/embedded/src/server/query.ts`) reports every row
  the handler read, not the subset the result echoes byte-for-byte, so a projecting query's inline
  `_id` is a page **member**; and `remote_page_disclosure_verify_unlocked`
  (`crates/storage/src/store/mod.rs`) verifies members ∪ projections. An inline `_id` for a row the
  query read is therefore already under the page-commit invariant.
- _"The failure is a missing table."_ False. The failing watch is `documents:read`, whose `returns`
  is `v.array(...)` with `_id: v.id("documents")`; `validatorIdReferences` returns
  `table: "documents"` for both `/0/_id` and `/1/_id`, so the `unknown/` fallback in
  `localizeIds` is not what this lane hits. The `v.record(v.string(), v.any())` body projection
  lives in `documentValidator`, which no watched query returns, so that `v.any()` hole does not
  touch this case.

Also ruled out: that the retained entry outlives the id mappings its inline ids need because
`READ_RESULT` filters on `KEY` alone while `READ_RESULT_PATHS`, `READ_RESULT_STALE`, and
`READ_ID_MAPPINGS` are identity-scoped. The mismatch is real in SQL and is pinned in
`tests/runtime/cache.ts`, but it is retention residue rather than a servable read: `resultCacheKey`
hashes the identity into the key, and `subscriptionDescriptor` is the single site that computes it
for both the published scope and the cache-serve lookup, so a key the read path can form under one
identity is never a key an entry was written under another. Filtering on `KEY` alone is already the
`(KEY, IDENTITY)` filter for every key the runtime can construct. Independently, the demo
authenticates nobody, so its identity never moves off `unauthenticated` for a whole run.

Also unproven: the earlier reading that a title draft is overwritten mid-keystroke. The field
converges under a concurrent stale arrival in every sequence tested, so whatever the lane is
failing on there, it is not the field.

One structural fact is worth carrying, because it is about the machinery rather than the cause:
the recovery `law:pull-desync-recovery` names runs only in the driver, on `StorageError::Desync`
out of the pull page write. The read-path throw never reaches it, and the read path's own gate
recovers nothing — see that law's registry entry. So a demo failure that looks recovered on its
first appearance has had nothing repaired.

### The `browser` and `webkit` lanes' first full run — recorded 2026-09-01

Until this date `packages/embedded/scripts/browser.ts` drove its steps through `execFileSync`,
which throws, so the first failing step cancelled every step after it. Step one was
`tests/browser/runtime.ts`, which is red, so `tests/browser/memory.ts`, `tests/browser/stress.ts`,
`tests/browser/protocol.ts`, the whole-project `browser` run, and the entire `webkit` lane had
never executed from the lane script. At that date neither `preview.yml` nor `publish.yml` named
either lane; `publish.yml` ran `stress.ts`, `memory.ts`, and three `-t`-filtered `runtime.ts` tests
on a release only. Nothing anywhere installed the WebKit browser — both workflows installed
`chromium` alone and `scripts/setup.ts` installed no browser at all — so before
`playwright install webkit` was run by hand on 2026-09-01, the `webkit` lane raised
`browserType.launchPersistentContext: Executable doesn't exist` out of the provider and reported
`Tests no tests`, which is a lane reporting nothing rather than a lane reporting red.

**Corrected 2026-09-02: the installation half of that is fixed and the CI half is fixed with a
caveat.** `scripts/setup.ts` now runs `playwright install chromium webkit` and names
`law:gate-lane-browsers` while doing it, so a machine that has run `vp run setup` has both. And
`preview.yml` now carries a `browser` job that installs `chromium webkit` and runs
`@estifanos-sh/convex-embedded#test:browser`, which is the lane script — so both lanes do run in
CI on every push and pull request. The caveat is that the job is `continue-on-error: true`: CI
reports the lanes but cannot fail on them, which is a deliberate state its own comment explains and
not the same thing as a gate. `publish.yml` is unchanged and still runs the three filtered files on
a release only. Nothing here re-measures the lane; only where it runs.

Both lanes now run to completion, and the seven failures the first full run reported are now three.
Four causes were established and fixed; two failures went away with them, and three failures remain,
two of those with a cause established here and one without. Nothing below is pinned.

**Two of the seven were the hosted seed, and are fixed.** `runtime.ts`'s "pushes the first CRDT edit
of a document created by the hosted app" and `webkit.ts`'s "initial pull delivers pre-existing
documents from the remote" both seeded through a hosted `documents:write`, which raises
`EMBEDDED_UNSUPPORTED` — "a hosted insert cannot create the collaborative field documents.body" —
the drift `law:remote-quarantine` records as the root of 25 of the `remote` lane's 36 failures. Both
now seed through a replicated mutation from a separate Embedded client that pushes the row and
closes before the client under test opens, and both `test.fails` pins are removed. The `runtime.ts`
one is renamed to "pushes the first CRDT edit of a document created by another client", because a
hosted app can no longer create such a document at all. Both pass unpinned in the lane run below.
`embeddedRemoteDocumentCreate` and `createRootDocument` are removed with it — a harness command
whose only possible outcome is `EMBEDDED_UNSUPPORTED` is not a seam worth keeping.

**`documents:read` cannot serve more than 64 rows, and the protocol harness asked for 100.**
`MAX_MATERIALIZE_FIELDS` in `packages/embedded/src/component/protocol.ts` is 128, and
`QueryCapture.projectRows` (`src/server/query.ts`) hydrates every CRDT field the table declares for
every row the handler read, in one `materialize` call per `take`. `documents` declares two — `title`
and `body` — so the ceiling is 64 rows. Probed directly against the workspace deployment on
2026-09-01: `limit: 64` succeeds, `limit: 65` throws `CRDT materialization exceeds its field bound`,
and the deployment's own failure log names the chain `documents:read` → `QueryCapture.hydrate` →
`protocol.materialize`. A watch's arguments are the pull scope the deployment re-runs under the
`live` transport, so `installMetalDevicePage`'s `documents:read { limit: 100 }` made every pull for
those pages throw server-side, and the page received nothing. This was invisible for as long as the
shared `documents` table held fewer than 65 rows, and every failing run adds to it. The harness now
scopes its list watch and its `rows()` read to `prefix: runId` — a scope it already filtered to
client-side, so nothing observable changes — which bounds the pull by the run rather than by the
deployment.

Two things about that are worth carrying beyond the harness. `documents:read` caps `limit` at
`MAX_DOCUMENTS = 1_024`, which is unreachable: the real ceiling is `MAX_MATERIALIZE_FIELDS` divided
by the table's declared CRDT field count, and nothing states it where an application would read it.
And the refusal was silent to the page — the observer's diagnostic showed empty `rows`, `idMappings`
and `projections` with `errors: []` and no `status: "error"` remote event, so a pull scope the
deployment refuses is indistinguishable from a deployment with nothing to send. The observer
diagnostic now also carries `connection` and `remoteTickTotals` so the next reader can tell those
apart.

**`writeDraft` sent an argument the deployment refuses.** It called
`documents:write { id, title }`, and `title` is create-only once a row exists — the same drift
`law:metal-quarantine` already records for the metal lane. It now reads the current row and sends a
full-replace splice. Both protocol tests reached this only after the scope fix; each fix moved the
failure one stage later, which is what establishes that both were real and neither was the whole
story.

**The lane tallies, taken 2026-09-01 after all of the above.** `browser` runs 34 passed, 3 failed,
6 skipped of the 43 it holds; `webkit` runs 3 passed, 2 failed of the 5 it holds. Both pinned tests
now pass unpinned, and the follower-incarnation timeout is gone.

Two cautions about measuring this. A concurrent edit to `packages/embedded/src/storage/binding.ts`
briefly initialised `readonly schedule` with a spread that dereferenced `this.inner` before the
field was assigned; `vp pack` baked
`TypeError: Cannot read properties of undefined (reading 'scheduleNextDue')` into `dist/browser.mjs`
and 35 of the browser lane's 37 tests failed on client open. A lane tally taken while any `src/`
edit is in flight measures that edit, not the lane. And the deployment moves under the lane:
`runtime.ts`'s "propagates a hosted delete across independent browser stores" failed at
`expected undefined to match object { title: 'delete-me' }` in one mid-session run and passed in the
lane run either side of it, on unchanged code. Treat a single red run of a replication test here as
unreplicated until it is seen twice.

**Three failures remain. Two have an established cause and one does not.**

_Established — the deployment refuses every hosted authorship of a CRDT field, not just inserts._
`protocol.ts`'s "reconnects an offline mutation…" fails on both engines at the conflict setup, where
the harness makes the deployment's authoritative edit through a `ConvexHttpClient`. Sending
`{ id, title }` is refused for being create-only; sending the splice instead is refused with
`EMBEDDED_UNSUPPORTED` — "A direct hosted call to a mutation that executes a CRDT intent method
fails unless it carries an Embedded-generated effect." The harness now sends the splice, so the
failure names the real boundary rather than the shallow one. There is no hosted route to this test's
premise: the conflicting authoritative edit has to come from a second Embedded client, exactly as
the two seeds now do. The observer page is already an independent, online Embedded browser at that
point in the flow and is the obvious writer — but see the next paragraph before assuming it is
independent on both engines.

_Established — on WebKit the "independent browser" is the same browser._
`browserCommands` builds its second page with
`const context = command.context.browser() ? await browser.newContext() : command.context`, and
Playwright's `BrowserContext.browser()` returns `null` for a persistent context. `vite/webkit.ts`
configures `playwright({ persistentContext: "node_modules/.cache/webkit-userdata" })`, so on WebKit
both the device page and its observer land in one context: one origin, one Web Locks namespace, one
OPFS, and one network state — `context.setOffline(true)` takes the observer offline together with
the device it is supposed to be observing independently. On Chromium each gets a fresh context. That
is what "the same test fails two different ways on two engines" comes to, and it is a property of
the harness rather than of the product.

_Established — one row leaving the app query's window failed the whole pull, and that is what
`runtime.ts`'s "converges alternating CRDT edits across independent browser stores and reopen" was
reporting._ It is not a CRDT defect and the direction that fails is not peer-to-peer. A lane run on
2026-09-01 reproduced the recorded symptom exactly — `expected 'abcA' to be 'abcAB'`, `first.title`
`"abcA"` against `second.title` `"abcAB"` — and the authoring replica's whole diagnostic stream
carried one failure:

```
EMBEDDED_REPLICATION: Convex protocol error: embedded:pull failed: Server Error
Uncaught Error: Embedded causal row is no longer authorized by the app query.
    at disclosedCrdtRow (dist/server.mjs:487:12)
```

`durationMs: 7946`, `pullChangesApplied: 0`, `pullDiagnostics: 1`. Its `title` manifest read back
`epoch: 0, acceptedCursor: "000000000000002", tail: 0, pending: 0, rejected: 0` — the create's seed
plus its own `A`, exactly where its push settlement left it — while the peer's read
`"000000000000003"`. So the peer's effect never arrived: it was not refused by the verifier, not
merged and read back stale, and not overwritten. Run alone under a busier window the same test fails
five stages _earlier_, at `expected undefined to be 'abc'`, with the same one error on both
replicas.

A CRDT history transfer is one hosted round trip per field, and each one re-runs the app query to
authorize the row it addresses. `documents:read` with no `prefix` returns the newest 40 rows by
`updatedAt`, the shared deployment held 100 documents on 2026-09-01, and the test's own create
enters that window at rank 1 and evicts rank 40 while the transfer for all 40 rows × 2 fields is
still in flight. `disclosedCrdtRow` then threw for the evicted row, which failed the entire pull —
every other row the page carried included. Probed directly against the workspace deployment: the
same `kind: "causal"` request under `documents:read { limit: 40 }` returns effects for a row inside
that window and throws for a row outside it, deterministically, on the same field.

That is why the failing stage moved. The refusal's probability is set by how full the window is and
by when the run's own inserts land, not by which replica authored what, so at ~40 rows it struck
after the `A` splice and at 100 rows it struck before the first import. It is the same property
behind the "propagates a hosted delete" run that was red once and green either side.

`disclosedCrdtRow` (`packages/embedded/src/server/query.ts`) now answers `stale` for the absent row
as it already did for the undeclared field. The driver has held the recovery all along:
`CausalResult::Stale` becomes `RemoteError::StaleCheckpoint`, which `prepare_pull_result` turns into
a bounded restart that re-reads the live page and re-plans against the membership that now holds.
`tests/server/surface.ts` pins the disposition and fails without the change; `driver.rs`'s
`a_stale_causal_field_restarts_from_the_live_membership` pins the restart for a field with no
checkpoint, which only the checkpoint branch had covered. The fix ships in `dist/server.mjs` and
runs on the deployment, so the browser and webkit lanes measure it only after the workspace
deployment is pushed — a lane tally taken before that push measures the old server.

Two measurement notes. `crdtStorageDiagnostic` in `tests/browser/runtime.ts` asked the devtools
snapshot for `storage.crdtHeads`, which is not a key it has, so the CRDT half of that test's failure
dump was `undefined` on every previous reading; it now reads `crdt.fields`, which is where
`acceptedCursor`, `epoch`, `tail`, and `pending` live. And two Node replicas driven against the same
deployment through `src/node/client` converge on this exact sequence, because `open()` completes the
initial history transfer before the create evicts anything — the browser test issues its create
concurrently with that transfer, which is what puts it inside the race.

_Not established — `pushAccepted` counts fewer settlements than `pushAttempted` dispatched._ Behind
the refusal above, the same test has a second failure that only becomes visible once it converges.
In two of four isolated runs on 2026-09-01 it reached `abcAB01234567` on both replicas and on the
deployment, with `pushRebases` 0, and then failed at `expected 2 to be greater than or equal to 9`.
The tick counters over the whole run read `pushAttempted 10, pushed 2, pushAccepted 2, pushFailed 0,
pushConflicts 0, pushRebases 0` on the authoring replica and a correct `1 / 1` on the peer. The two
count different units in the same direction: `push_attempted` increments once per envelope
dispatched in `dispatch_ready_remote_pushes`, and the burst dispatched eight of them in one tick
(`pending: { inflight: 8, mutations: 8 }`), so the expected reading is eight, not one. Three and a
half seconds later a single tick reports `pushAccepted: 1` with `receiptsPushed: 8` and
`storeJobs: 441`, and the durable queue is empty. So eight envelopes settled and one was counted.
The candidate is a settlement path that drains the durable envelope without reaching the
`PushOutcome::Applied` arm in `complete_remote_push` — `remote_settlement_write` skips a harvested
result outright while `replay_lane.is_discarding()`, and an authoritative pull can settle the same
envelope through `remote_settle_applied_unlocked` — but which one ran here is not established, and
`push_attempted` never repeated, which a re-dispatch would have made it do. Do not pin it.

**Corrected 2026-09-02: that reading did not hold, and both of its candidates are ruled out.**
Commit `6873222` drove the same shape in a test and found that a small accepted count beside eight
flushed receipts and an empty durable queue is the last tick of a burst draining — receipts
accumulate as envelopes settle and leave in one batch — not eight settlements with seven lost. It
rules out both candidates above: `remote_settlement_write` skipping a harvested result while
discarding is ruled out by this entry's own evidence, since a discarded result leaves the envelope
durable and forces the re-dispatch that `push_attempted` would have counted again, and the
authoritative-pull path is ruled out by the test. Read the paragraph above as the observation that
started that investigation, not as a live defect.

Two further reasons not to re-derive anything from the recorded tally. `pushed` changed units in
that same commit — it had been absorbing `apply.projection_deleted`, a pull-side quantity, into a
push-named counter, so the recorded `pushed 2` is not a push count and cannot be compared against
today's — and `received` was narrowed the same way in `28fa560`. Both now carry doc comments in
`crates/remote/src/tick.rs` stating what they do and do not count. Re-measuring means a fresh
browser-lane run reading `pushAttempted` / `pushAccepted` / `pushed` under the current definitions.

_Not established — `webkit`'s "hidden and terminated owners release storage to convergent
followers"._ On Chromium it now fails at "Timed out waiting for promoted follower mutation to reach
Convex": the owner has been hidden, the follower has been promoted, and its title splice never
reaches the deployment. On WebKit the same test fails at
`ConvexEmbeddedClient worker request "route" timed out after 30000ms`. The shared-context fact above
is a candidate for the WebKit half — three pages sharing one Web Locks namespace is a different
handoff than three pages in one dedicated context — but nothing establishes it, and nothing explains
the Chromium half. Do not pin it.

`embedded store instance wedged on … lane`, which the first full run recorded twice and which no
longer appears, is a disposition rather than a cause. `StoreRecovery.onSuspect`
(`src/browser/recovery.ts`) reaches it two ways: a `push`/`pull`/`remote-start` lane whose transport
has also been silent for the idle window gets one retry first, but a lane whose transport is _live_
is declared a wedged store instance on the first suspect. `arm()` takes no generation while
`progress()` and `transportActive()` both do, so a lane armed under one transport generation is
judged against a later generation's liveness — the shape a remote-start wedge arriving twenty
seconds after an offline window would have. That is a reading of the code, not a measurement.

The first webkit run reloaded mid-flight: the project's `optimizeDeps.include` omitted
`@tanstack/devtools`, so Vite optimized it after the run started and Vitest reported "Vite
unexpectedly reloaded a test. This may cause tests to fail, lead to flaky behaviour or duplicated
test runs." The entry has since been added, and the three failures above survived it unchanged.

### The `demo` lane's environmental blocker, and what the lane measures without it — recorded 2026-09-01

The entry above is superseded as a tally: `demo` runs 6 passed, 1 failed today, over three runs.
Its refutations still stand; its "six of seven" does not.

**None of the recorded six-of-seven was the blocker described here.** The blocker needs 65 live
documents to exist at all, and the deployment did not hold that many until 2026-09-01. Counted by
`_creationTime` over the surviving rows of `documents` on the workspace deployment: 29 by
2026-08-28, 41 by 2026-08-30, 60 by 2026-08-31, 139 by 2026-09-01. The 08-31 entry was recorded
against at most 60 rows, where the harness's `limit: 256` was served. Its own shape says the same
thing independently: it reports one test green and two different symptoms across the six red, and
under this blocker all seven die identically in `createDemoDocument` before any test logic runs.

**What the blocker was.** `DemoDeployment.listDocuments` asked `documents:read` for `limit: 256`.
`documents` declares two CRDT fields, `QueryCapture` hydrates every declared field of every row the
handler read, and `MAX_MATERIALIZE_FIELDS` is 128 counted per row, so the query is bounded at 64
rows however high `documents:read` lets `limit` go. Probed directly against the workspace
deployment on 2026-09-01 at 139 documents: `limit: 64` returns 64 rows, `limit: 65` and `limit: 128`
throw `CRDT materialization exceeds its field bound`, and `limit: 129` and above throw
`CRDT materialization exceeds its row bound` — the row check runs first, which is why the symptom
changed wording as the deployment grew rather than because a different thing broke. Every test
called `createDemoDocument` first, so the lane reported seven failures in thirteen seconds.

**The protocol harness's `prefix: runId` fix does not transfer.** `prefix` ranges over `slug`, and
the demo app creates through `client.mutation(documents:write, {})`, which leaves `slug` at
`"untitled"` for every document the demo has ever made; the title is a CRDT string and indexes
nothing. The harness also cannot slug the row before it has resolved its id, and the id has to come
from the deployment rather than from the page — `create` asserts `toBeHostedId` on it, which is the
only check standing between a replicated read leaking a local id across the boundary and nobody
noticing. So the read is bounded by ordering instead of by scope: `listDocuments` now asks for 40,
which is the window the demo page itself watches through `documents:read {}`. Nothing the lane
observes narrows. The lane only ever resolves a document it has just created, and both the create
and every title splice stamp the `updatedAt` that window is ordered by, so the row is at rank 1
while the harness is looking for it; a row outside that window is a row the page's own sidebar does
not hold either, which the very next `selectDemoDocument` would fail on regardless.

**The lane, run to completion three times on 2026-09-01 against a freshly built demo**, at 363s,
246s, and 238s. `keeps a body typed right up to a reload`, `lands every keystroke of a
multi-character title`, `accepts a second structural body write`, `settles every push applied and
archives nothing`, and `keeps a fully deleted title empty` passed in all three. `keeps writing after
a runtime restart takes over the store` failed in all three. `converges two clients on title and
body` failed in the first run only, and that run was the slowest of the three by two minutes; by
this section's own rule about a single red replication run, it is unreplicated. Its one failure was
a `selectDemoDocument` timeout on the reader — `button.documentRowSelect[title="… converge"]` never
became visible, so the row the writer created and the deployment stored had not reached the second
page's list within 60s.

**The one replicated failure is a same-store handoff losing a body, three times identically.**
`keeps writing after a runtime restart` opens a leader and a successor in one browser context, so
they share one origin and one local store. The leader types `Typed before the restart.` and closes;
the successor then selects the document — `selectDemoDocument` succeeds, so the row and its CRDT
`title` both reached it — and `readDemoBodyText` returns `''`. So the row crossed the handoff and
`documents.body` did not. That is the "a body that does not materialize for a client that did not
author it" symptom the 08-31 entry recorded, narrowed: it reproduces without a second client and
without a second store, and it is characters a user typed not being there afterwards, which is the
class this lane exists to catch. The deployment logged no failed execution across any of the three
runs, so it is not a server-side refusal. The `EMBEDDED_DESYNC` symptom the 08-31 entry also
recorded did not appear: every probe in `tests/browser/.out/demo.jsonl` reads `errors: []`,
`local: ["ready"]`, `replication: ["starting", "online"]`, `clients: 1`, and every settlement
`applied` with nothing retained. No cause is established here; do not pin one.

Neither failing test wrote a probe record, because `expectNoLoss` is the only witness site and both
failed before reaching it — so `onTestFailed` prints a witness that says nothing about the page that
failed. That is a gap in the lane's diagnostics rather than a finding about the product.

**The three bounds.** `MAX_MATERIALIZE_ROWS` and `MAX_MATERIALIZE_FIELDS` are not inconsistent with
each other; they bound different costs. A row costs one `crdtFields` index query whatever it
declares, and the row bound is what keeps a request for ten thousand rows of a table with no CRDT
fields from issuing ten thousand of them. A field costs a checkpoint read and an effect scan, which
is what the field bound counts, per row. So a table declaring F CRDT fields is bounded at 128/F
rows, the row bound is reachable only at F of one or zero, and neither number should move: they
guard a hosted function's execution budget and raising one to make a lane pass is how a deployment
starts timing out under real load. The dishonest number was the advertised one. `MAX_DOCUMENTS` in
`convex/documents.ts` read 1_024 — sixteen times what the component can serve for that table, and
not a limit any call could ever reach. It now reads 64, derived in a comment from the field bound
and the table's two declared fields. `documentLimit` clamps as it always did, so the change turns a
whole-query refusal into the truncation a `limit` cap already promised. **It is a source change
only; the owner deploys.**

**The refusal is still silent to the page, and is recorded rather than fixed.** Against a direct
HTTP call the refusal is loud — the harness read `documents:read failed …: Server Error` with the
bound named. It is the watch path that swallows it: a watch's arguments are the pull scope the
deployment re-runs, and a pull whose app query throws delivers nothing while the page's diagnostic
shows empty rows with `errors: []` and no `status: "error"`, which is indistinguishable from a
deployment with nothing to send. That swallowing is in the pull driver, not in the component, so
nothing in `src/component/protocol.ts` can close it. What the component can cheaply do it now does:
the field-bound message ends `; fields count per row`, and `MAX_MATERIALIZE_FIELDS` carries the
ceiling formula as a trailing comment on its declaration, so the one fact that made 1_024 look
reachable is stated at both places a reader arrives. Both are line-for-line replacements —
`scripts/style.ts` holds `src/component/protocol.ts` to 2223 lines and its ratchet only shrinks, so
a richer message naming the counts and the derived row ceiling could not be paid for there. Making the pull surface
the refusal to the application is unstarted.

Two neighbouring reads are still asking for more than the deployment can serve, and will start
refusing the moment they run against a table over the ceiling:
`tests/browser/harness/page.ts` watches and queries `documents:read` with `limit: queryLimit`
(100 and up) and no `prefix` at lines 1183, 1373, and 1380. They belong to the browser lane and were
left alone here.

### Which fence in `emitWorkerRemoteEvent` can actually lose a counter — recorded 2026-09-01

A diagnosis in circulation on 2026-09-01 held that `emitWorkerRemoteEvent`
(`packages/embedded/src/browser/runtime.ts`) drops whole ticks unconditionally in two places — a
generation fence and a network filter — that a dropped tick loses its counters permanently, and
that this is what made a burst which settled eight envelopes read as one. **Neither fence can
refuse an event that carries counters.** What follows is the reading and the probe that establish
that, and it displaces nothing in the entry above about `pushAccepted`.

**The network filter's three statuses are unreachable under its own condition.**
`state.remoteNetworkOnline` is assigned in exactly one place, `writeWorkerRemoteNetwork`, whose
`false` branch sets `state.remoteConnected = false` with it; `state.remoteConnected` is assigned
`true` in exactly one place, `writeWorkerRemoteConnection`, which returns before that assignment
while the network is off. So `remoteNetworkOnline === false` implies `remoteConnected !== true`,
and every producer of the three refused statuses reads one of those flags first: `workerRemoteIsIdle`
requires `remoteNetworkOnline !== false`, so `workerRemoteTickStatus` answers `starting` and can
answer neither `tick` nor `idle`; `workerRemoteLoopStatus` answers `offline` before it can answer
`connected`; the local-commit emit in `startWorkerRemoteLoop` picks `starting` on the same test; and
`writeWorkerRemoteConnection` never reaches its `connected` emit. A probe agreed: a `console.error`
on each of the two `return`s, run over the whole node suite (unit, storage, runtime, server,
surface — 77 files), printed nothing.

**The generation fence is a second copy of a fence its callers already apply.** Every caller that
passes a tick has fenced on generation before calling — `observeWorkerRemoteTick` on its first line,
and `startRemoteLoop`'s `stale()` (`src/runtime/replicate.ts`) before `consumeRemoteTick` and before
every `emit`, with no `await` in between. It is not dead code: the retirement path awaits
`rotateRetiredClient()`, which bumps the generation, and the failure emitted after that await is
refused here. That event carries no tick.

**A drop is not what separates `pushAttempted` from `pushAccepted`.** The two do arrive on different
ticks by different routes — `pushAttempted` on the dispatch tick the loop receives as the `pull`
return, `pushAccepted` seconds later on an actor `notify` — so a `notify` route that dropped ticks
would be a coherent shape for that asymmetry. It is not what happened in the recorded run: the
accepting tick was observed, reporting `pushAccepted: 1` alongside `receiptsPushed: 8`, and nothing
in that run bumped the event generation. The candidate the entry above names, in
`complete_remote_push`, still stands unpinned.

**Corrected 2026-09-02: that last sentence contradicts `6873222`, which landed before this entry
was written and ruled the candidate out.** Both this entry and that commit reach the same place from
opposite ends — the commit rules out the settlement paths and points at a browser event fence, and
this entry rules out the browser event fence — which together leave _no_ established mechanism and,
more usefully, no established loss. The commit's account is that there was nothing to lose: the
recorded tick was the tail of a draining burst. That is the reading to carry. Nothing here is
pinned either way, and settling it means a fresh browser-lane run under the counter definitions
`crates/remote/src/tick.rs` now documents.

**The refusal now narrows to the claim.** A tick carries a status claim and an accounting record and
the two have different lifetimes: offline, the claim is wrong, while the counters describe a turn
that already ran. `emitWorkerRemoteEvent` therefore reports a refused status as `offline` when the
event carries a tick, and still drops it outright when it carries none — a status claim with nothing
beside it has nothing to salvage. The refused status itself is never emitted, so no stale
`connected`/`tick`/`idle` becomes reachable, and because the filter is unreachable today the change
moves no observable behaviour: it closes a latent loss rather than repairing an observed one. The
generation fence is deliberately left as it is. A superseded incarnation's tick is refused whole and
before it is applied, by `observeWorkerRemoteTick` rather than here — `tests/unit/remote.ts` pins
that as "reaches neither the projection nor the event stream" — so from the fresh runtime's side
there is no turn that happened and no counter to keep.

Two tests in `tests/unit/events.ts` pin the surviving counters, one on the emitted event and one on
`ReplicationLog`'s totals, which is the sum the devtools Replication tab renders; both fail without
the change and report exactly the loss shape, `0` counters over `0` ticks. They reach the refusal by
setting `remoteConnected: true` beside `remoteNetworkOnline: false` on a `WorkerState` double, which
is a pairing the product cannot produce — `workerState` in `tests/unit/remote.ts` defaults
`remoteConnected` to `true` and lets any test set the network flag alone, so the impossible pairing
is one line away there too, and a test written on it certifies behaviour no client can reach.

### The `browser` and `webkit` lanes cannot run at all today — recorded 2026-09-02

Neither lane executed a test. `packages/embedded/scripts/browser.ts` calls `verifyDeployment()`
before its first step, and the workspace deployment `harmless-gnat-134` answers the identity request
with `EMBEDDED_PROTOCOL_MISMATCH`: it serves wire contract
`sha256:30bebc0e…`, the value `src/contract/generated.ts` carried from `331c65c` through `454b91c`,
while the client at `77240a8` offers only `sha256:27f06c74…`. `6628c88` moved the contract when it
added `WIRE_CHECKPOINT_MAX_BYTES` to the hashed descriptor, and nothing has pushed the component
since. So no tally taken after `6628c88` exists, and the last recorded one measures a client two
commits older than the tree.

Three things were checked so the next reader does not repeat them. `node scripts/contract.ts --check`
exits 0, so the generated file matches the tree and the drift is the deployment's, not the
checkout's. A `vp pack` at 16:54Z rewrote `dist/component` in full, and the deployment still answered
the old contract twelve probes later over three minutes, so the running `convex dev` does not
re-push this component on a `dist` change. And the top-level `.js` bundles in `dist` —
`server.js`, `browser.js`, `expo/index.js` and their chunks — are orphans from the pre-`.mjs`
naming, dated 2026-08-31 and still carrying `30bebc0e…`; `vp pack` does not clean `dist`, and only
`dist/component/convex.config.js` is on an export path, so they mislead a reader grepping for a
contract hash but are not what the deployment serves. Clearing the block needs a push of the
component at this revision, which the owner does.

**Established while the lanes were down — a hosted poll keyed on `title` through an argument that
ranges over `slug`.** `documents:read`'s `prefix` walks `by_slug`, and its own doc comment says so:
`title` is a CRDT string and cannot back an index. `MetalDeviceState.create(title)` sends
`{ slug: title, title }`, so a row's slug is fixed at its first title, and `writeDraft` sends a
`title` splice alone and never touches `slug`. Three hosted polls in
`tests/browser/harness/commands.ts` asked for a row by a `prefix` equal to its _new_ title, which
the slug can no longer match, so each was unsatisfiable by construction whatever the product did:
`prefix: handoffTitle` and `prefix: terminatedTitle` in `embeddedOwnerHandoff`, and
`prefix: authoritativeTitle` in `embeddedOfflineConflictReconnect`. The first is
`Timed out waiting for promoted follower mutation to reach Convex`, the Chromium symptom this file
already recorded for "hidden and terminated owners release storage to convergent followers" and did
not explain. Probed against the deployment on 2026-09-02: of 64 rows every one had `slug !== title`,
and for a sampled row `prefix: <its title>` returned 0 hits while `prefix: <its slug>` returned 1.
All three now address the row by `id`, which `documents:read` serves exactly. This is a harness
defect; it is unverified against a lane run, because no lane run is possible.

The two remaining protocol failures are not addressed by that. "reconnects an offline mutation…"
still has no hosted route to its premise, as this file records: the conflicting authoritative edit
has to come from a second Embedded client, and the observer page is the only candidate, but
`context.setOffline(true)` takes the observer offline with the device wherever they share a context
— which on WebKit is always, because a persistent context has no second context to give. A
per-page block, rather than a per-context one, is the shape that would let the observer stay online;
it is a redesign of a delicate test and was not attempted without a lane to measure it against.
The WebKit `worker request "route" timed out after 30000ms` half remains unestablished.

### `converges alternating CRDT edits` was three failures stacked — recorded 2026-09-03

**The `disclosedCrdtRow` fix is deployed and it works; that entry is history, not the current
failure.** `harmless-gnat-134` answers the identity request with `sha256:27f06c74…`, the contract
this tree carries, so the lanes measure the current server. Across six browser-lane runs today the
string `Embedded causal row is no longer authorized by the app query` appears nowhere, every
replica's whole diagnostic stream reads `pullDiagnostics: 0` and `errors: []`, and both replicas
reach `abcAB01234567`. `checkpoint manifest kept changing during bounded restart` did not appear
either, so the four-restart budget was never exhausted. Read the "one row leaving the app query's
window" entry above as a fixed defect.

**What it was hiding is the entry below it, and that entry's 2026-09-02 correction is wrong.**
`pushAccepted` really does count fewer settlements than were dispatched, and it is not a draining
burst read at its tail. A browser-lane run on 2026-09-03 reported
`expected 2 to be greater than or equal to 9` with the document converged on both replicas and on
the deployment; the authoring replica's whole run summed `pushAttempted 10, receiptsPushed 10,
pushFailed 0, pushConflicts 0, pushRebases 0` — and `pushAccepted 2`. A whole-run receipt total
equal to the whole-run dispatch total cannot be explained by receipts batching.

**Reproduced outside the browser, so it is not the browser event bridge.** Two node replicas driven
through `src/node/client` against the same deployment — create, one splice, then the eight-splice
burst — reported `pushAttempted 10, pushAccepted 4, receiptsPushed 1` with
`pending.settlements: 9`, i.e. ten durable settlements and four counted. `emitWorkerRemoteEvent`'s
fences are therefore exonerated a second time, and the entry two sections down that ruled them out
was right about them and wrong to conclude there was nothing to lose.

**Established by probe — two driver calls dropped the tick they had already filled.** `eprintln!`
instrumentation in `crates/remote/src/driver.rs`, rebuilt into the node artifact, printed
`complete_remote_push outcome=Applied` ten times and `remote_settlement_write tick accepted=…`
summing to ten, while only two of those ticks reached `observe`. Tagging every
`remote_settlement_write()` call site showed the lost ones arriving through `receive_once` and
`actor_io`. Both trace back to a turn that pumps the socket while waiting for a hosted result and
then discards what the pump produced: `drive_crdt_window` called
`self.receive_once_before(deadline, "query").await?` for its value's side effect only, and
`wait_for_query_result` ended `.map(|(result, _)| result)`. A mutation response harvested there is
settled by `receive_once_with_timeout`'s own `remote_settlement_write`, so the discarded tick was
carrying committed work: `settlements` — the terminal verdicts `subscribeToMutationSettlements`
publishes — plus `changed_tables`, `rows_applied`, `retained_revisions`, `received`, and the push
counters. Nothing re-derives a settlement that already committed, so the loss was permanent.

The driver now holds that work in `carried_tick` and merges it, ahead of its own, into the next tick
that leaves through `tick_release` — the one funnel every returned tick already passed through as
`pending_write`. `driver.rs`'s
`a_settlement_taken_while_the_prefetch_window_waits_is_carried_to_the_next_tick` pins it and fails
without the change. The same node probe after the change reports `pushAttempted 10,
pushAccepted 10`, and `received` rose from 2 to 70 — the transport frames those turns consumed were
being dropped with everything else.

**Measured, and it is why the lane's 15s propagation budgets keep expiring — a fresh replica's
first page costs 12.9s.** A node replica opened against the workspace deployment on 2026-09-03 with
one `documents:read { limit: 40 }` watch emitted its first and only page tick at 12785ms:
`rows=40, snap=1`, nothing before it. A page's CRDT history is one hosted round trip per field per
row, 40 rows × 2 declared fields, and the actor emits no tick at all while `prepare_page_crdt` runs.
Every browser run adds rows to that window, so this grows. Three `runtime.ts` tests waited on
cross-replica propagation inside 15s while paying it; they now scope their watch and their read to
`prefix: <their own runId>`, which both already filtered to client-side, the same fix
`installMetalDevicePage` took. The cost itself is unchanged and the `demo` lane still crosses the
whole window.

**Not established — after a close and reopen, a browser peer never receives the row's deletion.**
With the scope fix in, `converges alternating CRDT edits` fails at exactly one place in five of five
runs: `expected { …(5) } to be undefined` on the peer, after the authoring replica's delete. The
authoring replica reopens, pushes the delete at 811ms, settles it at 1300ms with
`rows: 1, pullSnapshots: 2, changedTables: ["documents"]`, and reads back `undefined`; the peer
reopens, takes its two snapshots at 1226ms, and then emits nothing at all for the remaining 15s
while its local read keeps returning the row. The row is gone from the deployment — probed
directly, `documents:read { slug }` returns `[]`. Two node replicas do not reproduce it: the same
shape converges in 403ms without a reopen and 1011ms with one, so whatever this is lives in the
browser host rather than in the shared driver. No cause is established; do not pin one.

### Three of the browser lane's five failures are lane contention, not defects — recorded 2026-09-05

After the artifact fell 7,878,270 to 5,301,915 bytes — eleven more gated turso subsystems, MVCC and
its vendored skiplist deleted outright, `build-std` with `optimize_for_size`, and the napi binding's
generic instantiations erased — the browser gate lanes were run to confirm the wasm path still
works. Only the browser lanes exercise it: the 445 Rust and 1132 vitest tests all drive the _native_
addon, which the binding macro compiles on a different `cfg` with `asyncness: [async]` and a storage
thread, so a wasm-only break would pass every one of them.

The lane reported browser 5 failed of 37 and webkit 2 of 5. **Three of the five reproduce nowhere
but under the full lane.** Re-run individually against the same deployment and the same artifact,
minutes later: `routes actions to the configured Convex deployment` passes in 2.50s against the 30s
budget it had exhausted; `pushes root documents to the configured Convex deployment from browser
remote` passes in 6.13s after failing with `worker request "mutation" timed out after 30000ms.
Worker was terminated`; `propagates a hosted delete across independent browser stores` passes in
22.84s. Two remain genuinely red and both are already recorded above: `reconnects an offline
mutation…` on both engines, which has no hosted route to its premise, and `hidden and terminated
owners release storage to convergent followers`.

So the engine cuts are cleared — nothing in the artifact broke. What the run measures instead is the
lane oversubscribing one shared deployment: several browser replicas opening at once, each paying
the first-page cost this file records at 12.9s, against 30s test budgets. The `Worker was
terminated` string is the harness reclaiming a worker after its own timeout, not a crash; the log
carries no panic, no `RuntimeError`, no unreachable, and no out-of-bounds across the whole run.

`law:durability-lanes` forbids retrying these into green, and that is right — a retry would mask the
data-loss class the lane exists to catch. But a red count that includes three tests which pass alone
is not a defect count, and reading it as one sends the next person after phantoms. Establishing
which of the five are real means re-running each failure individually, as was done here. Nothing
about the two surviving failures is changed by this entry.

<!-- convex-ai-start -->

This project uses [Convex](https://convex.dev) as its backend.

When working on Convex code, **always read
`convex/_generated/ai/guidelines.md` first** for important guidelines on
how to correctly use Convex APIs and patterns. The file contains rules that
override what you may have learned about Convex from training data.

Convex agent skills for common tasks can be installed by running
`npx convex ai-files install`.

<!-- convex-ai-end -->
