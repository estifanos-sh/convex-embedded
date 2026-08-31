# Production implementation gate

The production Rust and TypeScript merge engines must not begin merely because the protocol types
compile. This gate records what the independent review requires from the semantic suite.

## Complete in this change

- [x] Separate `convex-crdt-spec` jj workspace; the caller's working copy is untouched.
- [x] Rust crate and publishable TypeScript package contain protocol code only.
- [x] The authoritative lexicon and [`PRIMITIVES.md`](./PRIMITIVES.md) fix the custom engine's
      low-level public mutation vocabulary, identity nouns, normative signatures, identity returns,
      synchronous field-and-epoch-scoped `group.create` boundary, one schema-typed root, typed
      dynamic refs, separate `group.actor-scoped-visibility` control, and explicit exclusions. No
      handle is exported yet. The text-mark boundary-affinity matrix and the separately reviewed v4
      binding/read/recovery design contract are complete test-oracle contracts but still lack
      production adapters.
- [x] [`BINDING.md`](./BINDING.md) and the package-private TypeScript and Rust subjects fix the
      normative v1 contract for bounded async reads, stable-position capture/location, local
      materialized changes, durability lifecycle, and refusal recovery. Compile/runtime tests reject
      cross-field scopes, same-kind cross-container identities, wrong kinds, forged refs,
      duplicate/missing owner publication, async/thenable author callbacks, caught/ignored staged
      refusals, stale/cross-read cursors, use after close, and high-level/raw escape hatches. The
      shape subject fixes a 64-item page maximum, listener isolation, orthogonal status shape, and
      deterministic reverse-causal refusal order. The corrected root-only contract separates the
      exact seven-code
      `GroupRejectionCode` from bounded diagnostic `Cause.code`, proves refusal removal as the sole
      authoring-unblock affordance, and makes close detach and become closed even when its local
      durability fence rejects. The binding delegates value bytes to `PRODUCTION-BODY-CODEC` and
      explicitly augments, rather than replaces, the authoring interfaces in `PRIMITIVES.md`. These
      have passed independent surface-contract review; this is not production semantic acceptance,
      and no package export changed.
- [x] Every law registered in `manifest.json` is named by an executable fixture; this is a
      bookkeeping invariant, not a claim that each law's full state space is exhausted.
- [x] Independent strict Rust and TypeScript decoders reject unknown fields.
- [x] Independent slow TypeScript and Rust semantic oracles cover register, exact count, implicit
      author-cut retraction coverage for set/map, stable sequence and text positions, text marks,
      tree position/cycle fallback, dynamic-container composition, and actor-scoped group
      visibility.
      Rust evaluates every logical case and every complete delivery order.
- [x] Stateful subject boundary distinguishes pending, applied, duplicate, identity conflict,
      stale-epoch rejection, observation, and fresh-instance reopen from cloned durable state.
- [x] A test-only canonical group-byte contract has exact valid and typed-invalid vectors, a
      browser-safe independent TypeScript codec, and a `Uint8Array` delivery boundary. Malformed
      bytes are rejected before mutation and the atomic rollback survives fresh-instance reopen.
- [x] The production framing, body, bundle, and workload fixtures ratify the complete `CGRP/v1`
      byte contract in independent Rust, Node, and Chromium subjects. The prelude is exactly 75
      bytes; one raw `authorContextRoot[32]` replaces caller-selected dependency arrays; declared
      lengths use `u32`; each schema-typed field has the single-byte root address `00`; dynamic
      addresses use their creating `OperationIdV1`; and one group contains at most 256 operations.
      Strict decoders derive the raw-group, raw-push, distinct-container, referenced-identity,
      scalar, owner-path, and merge-work meters from canonical bytes rather than caller claims. The
      262,144-byte raw-group ceiling, aggregate push ceilings, exact first-failure precedence, and
      `CBND/v1` member framing are ratified. These remain package-private reference codecs until the
      production hosted and client engines pass the adapter gates below.
- [x] The manifest-listed normalized-capsule codec-one fixture fixes the domain, scope, all three
      delta forms, every `0x80..0x91` record, frame exhaustion, owner publication, frozen identity
      order, mark affinity/boundaries, complete `NodeRefV1`, and invalid precedence in independent
      TypeScript and Rust subjects. A real-segment construction accepts exactly 65,536 aggregate
      owner-path bytes and rejects the next byte; a bounded encoder rejects canonical capsule byte
      589,825 before hashing or retaining a row. The 576 KiB ceiling exceeds the conservative
      564,909-byte derivation from the earlier meters and remains below Convex's 1 MiB document
      limit. This closes the normalized-capsule byte gate without exporting a production engine.
- [x] Test-only TypeScript and Rust codecs consume the shared `limits.json`: they reject
      `rawGroupBytes` before magic parsing, hostile declared cardinalities before allocation, and
      decoded group aggregate overruns. Stateful reference subjects durably settle pending-count
      and tree-cycle-work overruns as `limitExceeded`; the TypeScript proofs also run in Chromium.
      The executable dependency-activation meter remains only a legacy-oracle record; root-only
      production admission has no hosted waiting state. The production workload fixture now derives
      every ratified push aggregate from decoded members, while the hosted durability/order fixture
      resolves each admitted `authorContextRoot` through the registered sparse-context publication
      and derives `causalHeight = maximumHeight + 1`. Production adapters still must connect those
      accepted reference contracts to real Convex transactions and the client merge engine; the
      byte, aggregation, and causal-height semantics themselves are no longer open design items.
- [x] The independent Rust test codec matches every valid byte vector and every typed invalid
      rejection; neither language lane imports the other's implementation.
- [x] The Rust stateful reference subject executes the shared transition from canonical bytes and
      proves that a malformed later operation creates no durable settlement. Both languages prove
      unchanged observation across fresh-instance reopen.
- [x] `manifest.json` lists the exact binding/case/transition/codec/invalid file set with sorted SHA-256
      records; tests verify both membership and digest without auto-updating either.
- [x] Cross-operation TypeScript validation rejects noncausal, wrong-kind, wrong-container, and
      invalid-scalar references. Set/map retractions carry no contribution references to validate.
- [x] Tree ordering traverses every historical position token; a losing-position fixture
      prevents an implementation from traversing winners only.
- [x] Tree authoring rejects known self/descendant moves, while concurrent two-node, three-node,
      and disjoint cycles execute deterministic fallback including suppressed-position references.
- [x] The actor counter contract uses one counter per group, ordinal operation ids, causal chaining,
      and durable counter gaps. Corpus audits cover every operation and canonical-value variant,
      including concurrent mark visibility changes and tree descendant escape.
- [x] Set and map retractions carry only value/key. Independent oracles derive and freeze every active
      matching contribution at the complete dependency closure plus prior same-group ordinals;
      selective tag retraction is impossible. Fixtures distinguish causal from concurrent work,
      active losers from only the displayed map winner, hidden/retracted contributions, visibility
      changes,
      dynamic-owner liveness, and old-frontier delivery. Global, all-causal, current-state,
      winner-only, direct-dependency, and ordinal mutants are killed.
- [x] Test/reference priority uses exact integer causal height and counters in TypeScript rather than
      JavaScript `number`; the ratified production ceiling is the unsigned 64-bit limit in
      `limits.json`.
- [x] Deliberate mutants are killed for arrival priority, duplicate application, global retraction,
      ignored positions/marks, UTF-16 offsets, cycle dropping, broad visibility, silent stale epoch,
      and partial group application.
- [x] Fixed-seed generated fixture programs use at most four groups, 24 topological orders, and an
      explicit aggregate schedule/event budget. Every order runs once, duplicate, reopen, and
      duplicate-plus-reopen modes; reverse arrival exercises pending activation. A separate
      dependency/settlement ledger asserts every delivery and activated outcome. The programs
      syntactically inventory all operation variants, but this state-machine scheduling proof is not
      independent merge-algebra coverage for every primitive. Failures greedily remove optional
      events, always embed reproducible JSON, and persist it only when `CRDT_REGRESSION_DIR` is set.
- [x] Separate fixed-seed TypeScript fast-check and Rust proptest lanes now generate sequence
      operation content rather than only schedules: two concurrent moves of one generated element,
      independently generated anchors and actor priority, a later insertion anchored to the losing
      placement, a concurrent retract, generated values, and generated complete-arrival order. Each
      language runs 512 shrinkable cases and compares its full slow reference evaluator with a
      deliberately small placement-forest model written in that language. The recorded seed is
      `0x51e02026`; fast-check reports the replay path and proptest persists a minimized regression
      on failure. This is independent specialized-model pressure on the two reference evaluators,
      not a production-engine differential proof and not randomized mixed-container coverage.
- [x] Accepted and formerly-pending prefixes are relationally equivalent for the same future suffix
      across every generated fixture program, including outcomes, observations, duplicate delivery,
      and fresh-instance reopen.
- [x] Accepted, formerly-pending, and test-oracle folded-prefix states produce identical
      future-suffix outcomes, observations, settled duplicates, and identity conflicts after fresh
      reopen. This folds complete causal groups into a base map; it is not a compact-checkpoint proof.
- [x] The manifest-hashed maintenance transitions execute strict checkpoint, retention-root,
      permanent visibility-fact retention, revision restore/removal, stale-epoch, settlement, and closed idempotency
      semantics through the test-only stateful subject.
- [x] One shared semantic-invalid corpus gives Rust and TypeScript the same closed code for 21
      cross-reference/authoring failures and proves rollback, retry, codec separation, and reopen.
- [x] A separate shared readable-`CCRD` structural-batch-invalid corpus assigns exact typed
      `SemanticProtocolError` codes to empty groups, mixed visibility/authored groups,
      self-dependencies, and dependency cycles. Both language
      subjects decode canonical bytes, validate the complete candidate batch, and prove that an
      invalid batch publishes no applied group or settlement and preserves the accepted prefix across
      reopen and exact retry. A corrected adversarial candidate may therefore reuse the same group ids
      to prove that the invalid bytes established no hosted identity; this is not permission for an
      honest author to reuse a spent counter. The
      built-package Chromium lane executes the same boundary. This is a test-only readable batch
      oracle: root-only `CGRP/v1` has no dependency array and no hosted `dependencyCycle`
      disposition.
- [x] The built package runs the complete logical, stateful, maintenance, valid-codec, raw-invalid,
      and semantic-invalid corpus in real Chromium without a Node `Buffer` shim.
- [x] Dedicated root and CI `test:crdt` lane runs package checks, Node tests, the built-package
      Chromium suite, and locked Rust tests; strict Rust clippy is a separately executed gate.

## Required before a merge engine is registered

- [ ] Run operation-content differential generation against each production TypeScript and Rust
      merge engine, using the independent slow oracle as the expected result and retaining recorded
      seeds plus minimized replay cases. The current sequence lane compares test oracles with small
      specialized models; it cannot detect a defect shared by an eventual engine and the oracle.
      At least one generated lane must serialize each program to the same canonical group bytes and
      feed those exact bytes to both production engines, then compare TypeScript, Rust, and the
      independent expected result. Language-native generators may add coverage but do not satisfy
      this cross-language agreement requirement because their PRNGs and shrink paths generate
      different programs even when configured with the same numeric seed.
      Extend the lane to generated dynamic-container programs that compose map/set/text/tree
      operations once a production subject exposes that boundary. Delivery-only `generatedHistories`
      coverage does not close this item.

- [x] Replace the remaining observation-only cases with transition traces where rejection and atomic
      rollback are observable. The raw corpus includes a later-operation truncation after a complete
      earlier operation and proves no state leaks across fresh reopen; the stateful semantic-invalid
      corpus does the same for its 21 cross-reference/authoring codes; and the four structural-batch
      codes now prove accepted-prefix preservation, no settlement leak, reopen, exact invalid retry,
      and corrected adversarial same-group-id classification. Legacy pending/activation behavior remains isolated to
      the current oracle and is not a hosted buffering contract.
- [ ] Connect canonical byte decoding to the future production Rust and TypeScript merge subjects.
      The current codecs and stateful subjects are test oracles; neither codec is a production
      package export or evidence about the eventual storage representation.
- [x] Ratify and fixture the production identity core in [`IDENTITY.md`](./IDENTITY.md): nonzero
      random 128-bit actor/session, big-endian `u64` group counter, `u8`
      operation ordinal, `u16` text-scalar offset, fixed diagnostic/index spellings, distinct nominal
      identity types, and versioned SHA-256-plus-length retry equality. Shared Rust, Node, and
      Chromium vectors cover widths, unsigned ordering, diagnostics, scalar bounds, fingerprints,
      outer-aware duplicate/conflict classification, and identity-before-epoch. Focused lifecycle
      tests cover bounded all-zero entropy failure and pure maximum-counter exhaustion arithmetic;
      they do not yet prove a durable allocator. Runtime codec helpers remain internal/test-only and no merge engine is
      registered. Readable UTF-8 semantic actors remain test labels and are not durable ids.
- [ ] Implement and prove the production local durable-writer boundary. The manifest-hashed
      `binding/writer-identity.json` v3 fixture now gives cross-language test-only TypeScript and Rust
      reference evidence for the intended store law: counter zero, exclusive opaque-handle leasing,
      same-actor reopen, concurrent-actor isolation, actor-scoped visibility, bounded entropy
      failure, terminal `u64` exhaustion, reserve-before-observable gaps, atomic group-plus-envelope
      publication at every crash boundary, exact unresolved-envelope reopen, copied-state
      duplicate/conflict disposition, fresh identity after complete eviction, and fail-closed partial
      corruption, checksummed raw-record decoding, durable exhaustion, new-epoch restore,
      multi-record reacquisition, occupied-identity refusal, and equal/future visibility refusal.
      The fixture exposes no actor or writer-slot setter/getter and grants no production
      storage or binding acceptance credit. Production still must connect these cases to the actual
      EmbeddedStore transaction, origin-ledger, lease/fence, and push-envelope abstractions and run
      crash/reopen fault injection against that adapter; until then this gate remains open.
- [ ] Prove the hosted identity integration required by that contract: versioned server-derived
      `IdentityKeyV1` from current `ctx.auth` with no caller-supplied write-path key, then
      `OuterOwnerV1` from it and stable authored `replayId`. Prove through real Convex transactions
      that the full outer settlement is the sole whole-mutation idempotency record, is removed only
      after a durable fingerprint-bound acknowledgement intent has atomically retired the local
      envelope from reoffer, and has no permanent skeleton. Persistent group rows retain only outer-owner classification, and
      any manual replay after removal is a new execution rather than a recovered result. Prove the
      mixed case: exact applied members are CRDT no-ops, exact rejected members reproduce their code,
      ordinary effects execute anew, and no old result or insert allocation is reconstructed. While
      the full settlement remains, a changed fingerprint under its owner is an outer replay conflict.
      Prove lazy actor binding is exactly `(lineage, ActorId) -> IdentityKeyV1`, with no hosted
      authoring session; durable reserve-before-observable counters, entropy failure, gaps, exclusive
      writer recovery, and actor-state copying remain local binding obligations.
      Implement the immutable hosted-lineage sum `final-addressed | retained pf1 alias`: actor/group
      ledgers keep that key forever, success writes only alias-to-`crdtFields._id`, no promotion
      occurs, semantic-invalid alias groups may coexist with a later mapping only when a matching
      insert resolves the same authenticated still-unbound alias, CRDT-only attempts cannot mint the
      first mapping, refusal writes no rows, and
      a mapping race rolls the complete outer transaction back. The derivation vectors have landed;
      the transactional mapping has not.
      Prove current-detached removal installs one tombstone on its first page, bounded later pages
      delete canonical rows before field/mapping removal, and exact retry at every crash boundary is
      idempotent. Cached full settlement classifies first; without it, current authorization plus
      nonpersisted `staleEpoch`/`bundleRejected` creates no outer/group/actor/mapping growth, including
      under different owners and many attempted group ids. Superseded-epoch removal additionally
      requires executable proof that the active restore source is self-contained.
      The shared `hosted/transaction.json` reference-contract fixture now gives strict,
      cross-language test-only evidence for identity/owner derivation, lazy actor binding,
      whole-settlement replay and fingerprint-guarded `{ deleted }` deletion,
      post-settlement-removal-horizon mixed execution,
      sequential member-reach classification, terminal member phases, immutable provisional
      mapping with outer-only `identityConflict` on a losing remap, and tombstone-first bounded
      deletion. Its private/bare branches are reference outcomes only, not evidence for nonce
      provenance, error serialization, or crash rollback. Mutants cover unauthenticated, forged-private, bare-error, rejected-dependency,
      application-refusal, omission/reorder, CRDT-only alias, prior alias `invalidGroup`, and exact
      rejected post-settlement-removal-horizon paths. The fixture is manifest-hashed reference evidence and explicitly
      supplies no `convex-test` or real-backend credit; this checkbox remains open until an app
      wrapper reads current `ctx.auth`, validates row/field authorization, derives `IdentityKeyV1`,
      passes it through package-controlled component arguments, and actual component tables/functions
      run the same cases under serialized subtransactions, OCC, schedules, and enforced resource
      limits. A direct caller-supplied identity mutant must fail; components do not inherit `ctx.auth`.
- [ ] Connect all ratified v1 meters to production TypeScript/Rust merge subjects and Convex raw-
      push admission. The codec-one 262,144-byte
      per-group raw ceiling is ratified and its exact/one-over `CBND/v1` members execute in both
      reference languages. `rawPushCrdtBytes` and `groupsPerPush` now have
      manifest-listed reference decoders over actual complete member bytes and structured field lineages,
      but no production adapter; production must preserve that byte-derived accounting rather than
      JSON length. Derive and bound `causalHeight` from the resolved author-context maximum height rather
      than only testing its scalar limit helper, and fuzz both production decoders for rejection
      before proportional allocation. The structural `CGRP/v1` prelude deliberately admits 262,145
      declared bytes and arbitrary 32-byte author-context digests; complete codec-one admission
      rejects that member under the separately ratified ceiling, while neither fixture proves
      known-root admission or production wiring. Carry the fixture-proved decoded bundle-wide
      distinct-container meter into both production adapters and preserve its recursive nested-value walk; the ratified per-group
      64-container workload limit may not multiply by `groupsPerPush`. No production decoder or
      hosted adapter may revive the retired 44-byte dependency-count draft.
- [x] Resolve active-epoch collection by forbidding destructive causal collection in v1. The
      native host stores no duplicate canonical group-body table, normalized packing preserves all
      causal meaning, and the derived local change journal may trim only its replaceable cache.
      Settlement membership, actor clocks, visibility controls, and historical position/scalar
      anchors remain until an explicit superseded-epoch or detached-field removal makes them
      unreachable under the registered tombstone rules. No public `collect`, `checkpoint`, lease,
      position-retention, or maintenance-job API exists; no timer, threshold, cron, scheduler,
      acknowledgement, or checkpoint infers retirement.
- [x] Independent logical TypeScript and Rust v3 normalized-checkpoint subjects reopen after source
      group bodies and operation arrays are absent, preserve frozen hidden/concurrent coverage and
      stable topology, and match future suffixes. Both subjects embed lineage/epoch-bound sparse
      contexts and normalized revision/restore roots, encode causal heights as exact canonical u64
      decimals, and match canonical checkpoint bytes. This is test-only semantic proof, not a
      production binary page/chunk, source-deletion, or storage-integration proof; the maintenance
      oracle's `baseGroups` fold receives no credit.
- [x] The v1 design fixes and executes the stable-token lower bound: exact sequence/tree position
      ids and text scalar ids cannot be removed or translated under current future-reference
      semantics. Losing sequence, retracted text, and tree fallback tokens survive source-free
      reopen in both languages.
- [x] The v1 contract rejects implicit coverage above 4,096 ids per operation and accepts exactly
      4,096. TypeScript executes real contribution groups, selector/context/visibility filtering,
      earlier same-group ordinals, 8,192/8,193 group admission, 16,384/16,385 push admission, and
      rollback. Rust independently executes the same real 4,096/4,097, same-group ordinal,
      8,192/8,193 group, and 16,384/16,385 push cases. Both languages preserve hidden/concurrent frozen
      coverage after source-free reopen. Production byte/row/write meters and adapters remain open
      in the aggregate-limit item above; no lazy/pending materializer is permitted.
- [x] The consolidated native component fixture independently executes codec-one value and primary
      family bytes in TypeScript and Rust. It proves all fifteen NodeFamily tags; value inline/
      manifest/three-chunk boundaries through 196,608 bytes; minimal `vu32`; source-free lazy reads;
      StateScope restore reuse and cross-lineage separation; exact-count 57/58-byte bounds; all nine
      merge-family semantic keys/payloads; deterministic 32,768-scalar text fragmentation and
      4,096-id frozen-coverage chunking; recursively verified cold-reference reachability; unique
      container creation; and absence of a tag-14 value history family. History pages use the
      520-bit `SemanticRouteV1 || ~PriorityKeyV1` partition and root-bound summaries; a 4,096-
      candidate same-key case with 4,095 hidden leaders selects the fallback by bounded path reads.
      Page-kind-three aggregates retain exact active retractor identities and execute two-retractor
      hide-one/hide-both revival for set, map, sequence, text, and tree. Mutants kill source bytes,
      giant facts, whole-page/history scans, absent summaries/fragments, orphan cold nodes, stale
      root pairing, per-fact/per-scalar rows, dropped losing/topology/coverage facts, partial writes,
      and restore rewrites. This closes the local byte/reference model, not the production engine,
      actual Convex transaction metrics, or the separately paired order/mark accelerator.
- [x] A lineage/epoch-bound canonical sparse actor-clock context root executes independently in
      TypeScript and Rust v3 normalized subjects. Both incrementally derive 65 settled actor leaves
      (including present counter zero), accept only internally retained roots, execute
      actor-chain/sealed-gap precedence, and match exact roots above `u32` and JavaScript's safe
      integer range. A fresh unknown large join remains
      unavailable and creates no hosted pending group. Production wire/storage integration remains
      unimplemented.
- [x] The manifest-listed `hosted/durability.json` cross-layer model executes same-actor counters
      five and six in both offer orders, plus a cross-actor causal edge whose child becomes
      pipeline-eligible after the parent is durably submitted rather than terminally received.
      Reordered host arrival private-aborts the child with zero hosted state, parks it after one
      attempt, survives lost parent response and reopen, then resumes after receipt installation.
      Submission, settlement, and receipt states are asserted separately. The model also proves
      known-root admission before actor-chain classification, ahead/unknown private abort with zero settlement, terminal behind-host fork,
      exact retry, counter gaps, and independent-actor eligibility. Members are actual
      canonical `CGRP/v1` bytes; both subjects derive actor, counter, epoch, the raw author-context
      root, length, and touched containers rather than accepting logical member metadata. Both lanes
      derive the exact sparse root from structured lineage-registry rows and actor clocks; labels
      select registry rows only and are never root authority or a lineage delimiter convention.
      Real local-store scheduling and component admission remain in the production integration item.
- [x] The manifest-listed normalized restore-origin rule is exact
      `settlement == applied && counter <= actor clock` under linear actor chains and permanently
      sealed gaps. TypeScript and Rust v3 both execute settlement-before-clock precedence,
      normalized restore roots, stale settlement reproduction, and source-free reopen.
- [ ] Integrate the proven v3 normalized checkpoint, sparse-context, and restore-origin model into
      production canonical-tail/normalized-fact wire and storage paths. The logical subjects and
      canonical fixtures provide no production integration credit. The production manifest must
      split merge `stateRoot` / `pageDirectoryRoot` from `settlementRoot` and the full checkpoint
      `semanticRoot`; the v3 settlement-inclusive `familyDirectoryRoot` and cursor-inclusive
      `semanticRoot` may be used as full-checkpoint oracles but not copied into a feed-prefix root.
      Prove the split recomposes to the same source-free future semantics, including a rejected/no-op
      entry that changes settlement/full-checkpoint identity while preserving merge-state roots.
      The consolidated `hosted/native-component.json#fullFoldBase` section now independently executes
      exact TypeScript/Rust wrapper, context, settlement, retention, and semantic-root preimages for
      split-root continuation across applied/rejected/no-op members. Its fixture-supplied equal root
      records are not credited as a restore transition. The separate native instrumented store/root-
      pin lane executes source-free reopen with pre-base feeds and hosted source bodies absent;
      receipt crashes before and after publication plus lost-response retry; restore of a nonempty
      captured base into a count-zero new epoch; byte-identical reuse of the source clock/state/page/
      order roots and retention of the source settlement root with a distinct new-epoch context
      digest; bounded copy-on-write on the first
      post-restore edit; direct nested restore with no overlay chain; mutable replica/revision/anchor owner churn that does
      not change semantic roots; and equal-cut mismatches in clock, settlement, retention, or full
      roots that write nothing. It kills feed-prefix-only continuation, settlement folded
      into merge state, ignored equal-cut settlement, pre-base source lookup, empty genesis after
      restore, unscoped restored context, restore dependent on the revision owner, mutable pins inside
      the semantic root, publish-before-nodes, partial replica publication, retry rewrite, and a
      shared retention head on ordinary pushes. Production integration must now reproduce those
      manifested outcomes using the exact binary node/page codecs rather than the fixture's symbolic
      fact vocabulary. The fixture proves the active epoch's independent
      restore-origin owner survives revision removal and that an old-epoch `staleEpoch` settlement
      advances only its authored epoch's feed/settlement root.
- [x] The native schema reference closes the exact 15-table/26-index validator
      shape in independent TypeScript and Rust: actor admission guards are keyed by
      `(lineageKey, epoch:u64Hex16, actor)` while immutable clock nodes remain reusable;
      checkpoints admit only `genesis | confirmed | restored` base kinds and optional commit cuts;
      root-pin ownership is exactly revision or active origin, and each pin carries its physical
      owner epoch and exact source commit cut behind bounded owner/cut indexes; active-origin
      ownership survives source revision removal; and group/feed rows carry no permanent physical
      correlation ids. Twenty-one
      schema mutants cover int64 narrowing, unique node hashes, creation-time/cursor watermarks,
      hosted source bodies, shared heads, missing tombstones/outer owners, caller authority,
      physical canonical refs, cross-epoch actor guards, skipped package admission refinements,
      missing lineage preimages, a conflated structural/admission group-length cap, obsolete
      correlation/state pins, ownerless node versions, missing retention cuts, and forbidden
      intermediate-member versions, missing removal lifecycle, and cross-lineage content lookup as
      lifetime ownership. Seven restore mutants kill a missing restored base,
      revision-dependent selection, a semantic digest used as a fake node pin, an incomplete
      active-origin root set, a missing source-settlement pin, a duplicated root-role pin, and a pin
      without its exact source cut.
      The fixture separately hashes actual Convex storage-validator projection and the stricter
      canonical admission contract: refined hex/u64/string values use `v.string()` in storage but
      still require package checks. This closes schema design, not deployed
      schema execution, real Convex metrics, authorization serialization, or OCC evidence.
- [x] Register and execute `LogicalNodeKeyV1` and revision/epoch removal traversal. Root keys bind
      exact causal/state scope and one of five root roles; child keys bind the parent plus one of the
      four closed selector grammars. The manifest-listed durability fixture independently executes
      a 4,096-node mixed-arity postorder graph, a 128-child node, the actual 528-frame accepted and
      529-frame rejected cursor boundary, crash/reopen, byte-identical refs at different logical
      keys, and exact `(logicalNodeKey, fromCommitTs)` interval selection across two retained
      versions plus current state for one hot key. Its instrumented store
      derives node-version/current-version/checkpoint-pin/root-pin/cursor reads and exact deletes/
      cursor writes; a global retained-vector scan, visit-count proxy, content-ref deletion, array
      ordinal selector, parent-first traversal, or caller-supplied meter is not evidence. Real
      Convex index/OCC/meter execution remains an integration gate.
- [ ] Implement and benchmark the fixture-proved component-native physical layout in real Convex
      before exporting the merge engine. `DESIGN.md` and `CHECKPOINT.md` now choose immutable terminal feed entries,
      actor-local guards, per-replica accumulators/ahead records, immutable context/state nodes, and
      exact-prefix checkpoints with no ordinary-edit field-head patch. They also ratify the derived
      33-byte `PriorityKeyV1` plus semantic
      `NodeRefV1 { family, codec, canonicalLength, rootHash }`. The primary relationship is now
      selected: canonical facts use immutable packed family pages and eligible-winner/exact-count
      aggregates are immutable, root-bound nodes in that primary content-addressed graph.
      Text/sequence/tree order and visible-length acceleration uses a separate immutable
      StateScope-bound `orderDirectoryRoot`, externally paired with the feed cut and forbidden from
      `StateRoot`/author-context recognition. There is no universal fact-per-row primary and no
      independently mutable winner, order, page-directory, or field-head projection. One unified
      `crdtNodes` table serves sparse-clock, state, directory, aggregate, capsule, settlement, and
      value nodes through the nonunique complete-`NodeRefV1` tuple index. Codec one now fixes the
      split scope currencies: epoch-bound `CausalScopeV1` for groups/capsules/feed/context/
      settlement/full-fold and lineage-bound `StateScopeV1` for facts/pages/state/page/order/value.
      Its order `TransitionDigestV1` binds the canonical group fingerprint; all births from one
      admitted group share one group-wide split-ordinal stream. `PageIdV1` binds that digest, state scope, index key, stable left page,
      and `u16` split ordinal. Restore creates no page identity and reuses source state roots. Codec
      one order vectors also resolve retained sparse author-context publications, derive priority
      height as verified maximum plus one, reject caller height and unreachable positive-counter/
      zero-height leaves, and carry a real old-epoch group/publication for terminal `staleEpoch`.
      one also fixes the family-page, state-root, and paired-directory grammar plus 256-bit
      projection/aggregate and 520-bit same-semantic-history partitioning. `PageDirectory` admits
      only page kinds 0/1/3; order pages and immutable locator/version/parent/child-index metadata
      have their own exact root grammar. The
      manifest-listed native vector independently reproduces exact TypeScript/Rust history, projection,
      state, and directory bytes; retains a hidden highest-priority candidate while selecting the
      lower eligible winner through one projection record; binds history and every derived page in
      the paired directory; exercises exact 16/32/64/128-KiB normalized pages and one-byte-over
      boundaries; and kills first-priority, whole-history-decode, stale-pair, and arrival-split
      mutants. Its `textMarkIndex` section additionally fixes exact lineage-scoped mark root/page/
      tree bytes; history, projection, and expanding-boundary payloads; independent boundary
      affinity with transitive expansion; bounded source-free viewport reads; owner-inactivity
      gating; restore reuse with zero mark writes; and access-derived incremental fold meters.
      Independent TypeScript and Rust subjects kill per-scalar expansion, full scan, stale rank-end
      summary, missing boundary affinity, hidden-winner retention, caller metrics, partial writes,
      whole-index rebuild, and descendant activity rewrite. Real Convex measurements remain
      external. The same section now executes a StateScope-bound lazy mark overlay over one million
      scalars derived from a legal 4,096-scalar seed plus 31 bounded insertions: raw-UTF-8
      `MarkKeyV1` pagination, a 64-key source-free point page, seven aligned and 30 adversarial
      canonical dyadic cover nodes under a 40-node bound, three-document visibility COW with zero cover rewrites, bounded interior
      insertion, and restore root reuse with the owner-pin write kept explicit. Its independent
      subjects kill per-scalar span rewrites, full overlay scans, stale summaries, and restore
      rebuilds. The order-topology section independently proves parent-scoped direct-child indexes,
      visibility/retraction fallback, bounded cycle work, same-base/same-prefix root equality across
      receipt grouping and reopen, alternate-commit-order primary-state convergence, and rejects an
      order-root input to `StateRoot`, whole-tree, or ancestor-count rewrites. The selected physical
      contract uses an Euler open/close-marker rope plus immutable per-anchor child indexes for
      sequence/tree and packed immutable UTF-8 fragment slices for text; it does not materialize one
      scalar or ancestor-subtree record per edit. The top order directory is an immutable binary
      Patricia tree rather than a flat lifetime-container list: its manifest-hashed 65-index case
      crosses the 64-entry leaf cap, reproduces the complete root and four node bytes in both
      languages, finds a middle index in three root/tree reads, and kills an overfull flat-directory
      mutant. The 64-entry leaf cap bounds a postorder removal-cursor frame to at most 64 child
      slots (two for a branch and one for the root). Its order measures encode five `u64` components and independently execute zero,
      `u64::MAX`, and checked max-plus-one `limitExceeded` with zero partial writes. The fixture does
      prove every registered codec-one family payload in independent TypeScript and Rust reference
      subjects; it does not prove actual Convex documents/bytes. Physical component ids must not enter semantic roots, edges, or
      pins. Prove non-unique complete-`NodeRefV1` lookup,
      canonical-byte verification, equal-hash/unequal-byte invariant failure, and the single-record
      in-push fold that can delete one duplicate only after verifying another surviving copy. At
      least one case must start from a source-free retained base whose pre-base feed entries and
      source group bodies are absent, then fold a future suffix and answer a selector using only
      retained clock/state/directory/settlement nodes.
      Physical schema fixtures must also prove the fixed 16-hex unsigned spelling for epoch, actor
      counter, causal height, and entry count at zero, JavaScript-safe overflow, signed-int64
      overflow, and `u64::MAX`; no component index may narrow those domains into Convex int64.
      Codec one fixes 16/32 KiB target/maximum hot pages, 4/8 KiB directory pages, and 64/128 KiB
      target/maximum cold value chunks; changing those root-shaping constants is codec two. The
      existing `getDocumentSize` and exact normalized-page matrices explain the 16-KiB choice, while
      real transaction metrics and OCC retries on Convex 1.45 remain an external gate that may only
      reduce work bounds. The lane must account for the
      platform's 1 MiB value, 16 MiB read/write, 32,000 documents scanned, 16,000 documents written,
      4,096 index ranges, and one-second query/mutation user-code ceilings rather than citing only
      the document limit.
      Workloads include 1/64/4,096/many-page priority histories; hidden/retracted/owner-inactive/
      cycle-suppressed leaders; 10K/100K/1M text with 64/256/2,048-scalar viewports, single typing,
      sustained typing, and a 32,768-scalar insertion; wide/deep sequence and tree moves, fallback
      anchors, cycles, parent-scoped child pages, and direct-child views; 1/64/256-operation visibility targets;
      4,096/4,097 frozen coverage; every page-boundary split under delivery permutations; and
      source-free suffixes of 0/1/bound/bound+1 containing rejected, applied no-op, and applied value
      entries. Exact results, roots, ordered accesses, write keys, and derived meters are required.
      Mutants must cover fact/scalar-per-row storage, first-priority false winners, whole-page decode,
      128 KiB hot-leaf copying, arrival-dependent splits, stale aggregate pairing, mutable winner/
      order/root rows, partial visibility updates, recomputed coverage, dropped fallback topology,
      whole-tree rebuilds, physical-id roots, unique-write deduplication, duplicate-count failure,
      source/pre-base reads, and truncated materialization instead of catch-up. Preserve the
      settlement, split-root, and full-checkpoint blockers below. The normalized-capsule grammar and
      physical byte ceilings are independently closed above; this layout decision supplies none of
      the remaining roots or checkpoint grammar.
- [ ] Prove the specified hosted OCC/write-set design. One consolidated
      `hosted/native-component.json` fixture must derive exact logical table/index reads, writes,
      hashes, decoded bytes, normalized facts, and conflict intersections for the per-replica feed
      protocol. Add `hosted/native-component.json` to the existing strict `hosted` manifest section
      beside `hosted/transaction.json`; an unlisted hosted fixture receives no evidence credit.
      The correct logical subject must operate through a private instrumented store exposing only
      point lookup, bounded indexed range, complete-`NodeRefV1` lookup, actor-path update, and bounded
      directory/page search. Its exact meter is
      `{ pointLookups, indexedRangeLookups, documentsRead, bytesRead,
canonicalBytesDecoded, recordsDecoded, immutableNodesRead, immutableNodesWritten,
hashesComputed, documentsWritten, documentsDeleted }` plus ordered range records, read keys,
      and write keys, all derived from actual accesses. Caller- or fixture-supplied metrics and
      correct-subject collection enumeration are forbidden.
      The fixture separates logical OCC conflict keys from physical immutable clock-node writes,
      starts from literal actor/counter/height leaves, and derives canonical old/new sparse-clock
      node diffs. `129 * applied members` is a work ceiling only; a subject that reports it as exact
      physical writes must fail.
      Mutants patching a shared field head/append counter, ordering by
      `_creationTime`, persisting a native pagination cursor, mutating a shared sparse-trie spine,
      reading every actor, trusting a root, scanning row-per-candidate state, scanning all replicas,
      or rebuilding pre-base history must fail through unavailable history or deterministic access
      bounds.
      Real component transactions must execute independent actors on different containers, the
      same text, intentional same-actor and same-replica serialization, multi-field atomic pushes,
      restore races, replica-ahead receipt, root registration, and checkpoint publication. They
      must also prove: pure CRDT writes publish no app-row after-image; plain-plus-CRDT writes remain
      atomic; auth/deletion races invalidate the parent-row authorization read; app-owned projection
      writes serialize only when explicitly requested; an early-start/late-commit entry is consumed
      exactly once in `committedAt` order; one outer bundle creates exactly one feed entry per field
      containing at least one newly terminal member, zero for an all-existing retry/private abort,
      and never more than one;
      a fixed receipt upper commit timestamp excludes later appends; replica-ahead roots and ordinary
      context publications are never read bases; feed append reactively invalidates a bounded
      read without a head row; same-transaction write-then-read uses only the private overlay; and a
      native growing field cannot enter the legacy eager whole-row materializer. The feed lane must
      also distinguish equal context/state roots at different delivery cuts, advance the prefix over
      rejected/no-op entries, reject skip/reorder/count/digest/capsule tampering with zero writes,
      reproduce duplicate receipt, prevent stale regression, redeliver after pull loss/reopen, keep
      two ahead groups out of earlier confirmed prefixes, forbid checkpoint publication while ahead,
      and return catch-up rather than a truncated value when a hosted read cannot reach its captured
      upper commit timestamp within the bound.
      Hosted read selection must issue one descending indexed `take(1)` each for latest feed,
      checkpoint, and confirmed-prefix discovery, choose the greater prefix timestamp as `B`, and
      define `U = max(latestFeed, B)`. It rejects an unequal complete-prefix tie as an invariant
      failure and uses genesis only when both prefix sources are absent. A retained base newer than
      every remaining feed row must still be selected; prefix feed removal without such a base is
      invalid.
      It must then query `(B, U]` with `take(bound + 1)`; the extra row returns catch-up with no
      materialized result. Fixture both directions of checkpoint-versus-replica selection and prove
      that working/ahead roots, context publications, wrong epochs, and bases after `U` never win.
      Receipt must execute the exact
      `{ upperCommitTs, pageEntryCount, entries: [{ entryDigest, capsuleDigests }], result }` claim,
      re-query with `take(receiptBound + 1)`, and independently match every ordered entry, capsule,
      and derived result field before any write.
      A real app mutation must call the package path twice for one field and once for another: prove
      same-field calls coalesce into one row, the other field gets one row, both resolve to the outer
      transaction commit timestamp, cross-call official member order is preserved, no code compares,
      serializes, hashes, returns, or uses the unresolved placeholder as an index bound, and outer
      rollback writes none. Feed rows store no same-transaction `EntryDigest`; that digest is derived
      only after the commit timestamp resolves on a later read. The pending real-deployment witness
      for `law:convex-commit-ts-total-order-v1` must use root-app and packaged-component probe
      tables with `committedAt: v.commitTs()`, not `convex-test`: run two waves of hundreds of
      concurrent top-level write transactions split across both namespaces. Every transaction must
      read and patch one deployment-owned baton and insert its stable call id, the baton's prior
      resolved timestamp as `predecessor`, and its own unresolved `committedAt`; OCC retries establish
      the witnessed commit chain. After settlement, assert that every timestamp is a resolved bigint,
      timestamps are pairwise distinct across both namespaces, and every row satisfies
      `committedAt > predecessor`. A separate outer transaction must write two root rows and one
      nested component row and prove all three resolve to the same timestamp. Retain the greatest
      timestamp after wave one as `cut`; after wave two, an explicit indexed `gt(cut)` scan must
      return every known wave-two call id. The witness must use neither `_creationTime`, response
      arrival order, nor wall-clock time. Equality must fail the uniqueness, predecessor, or cut
      assertion; regression must fail the predecessor or cut assertion. Keep this gate pending until
      that test runs against a real deployment; do not represent it with an unexecuted fixture.
      Component feed scans must use explicit indexed
      `gt/lte` plus bounded `take`, or a reviewed component-compatible helper, never built-in
      `.paginate()`.
- [x] The manifest-listed sparse-context and durability fixtures execute canonical parity at 4,096
      actor leaves, fix all 129 independent empty-depth hashes, and derive the exact compressed
      `ClockPatriciaNodeV1` representation in independent TypeScript and Rust subjects. One actor is
      one physical node; 4,096 actors are 8,191 nodes with maximum path 17; the 64-actor receipt
      reads and writes 136 distinct physical nodes with a separate 8,256 semantic-hash ceiling.
      Corrupt-node, fake-summary, and full-129-physical-row mutants fail. The same fixture derives
      `causalHeight = authorContextMaximumHeight + 1`, rejects a caller-supplied height, and settles
      an exact `u64::MAX` predecessor as `limitExceeded` with zero writes. Real component
      document reads/writes remain part of the physical-layout integration gate; a wall-clock
      threshold receives no evidence credit.
- [ ] Replace the descendant-activation closure with reviewed mutation-level replay-bundle
      admission. The current oracle can reject a valid root because preauthored descendants exhaust
      its work meter, and the hosted per-group remedy in [`READINESS.md`](./READINESS.md) is
      adversarially rejected. [`REPLAY-BUNDLE.md`](./REPLAY-BUNDLE.md) instead permits the local
      outbox to pipeline a dependent after its local prerequisites were durably submitted earlier
      in topological order; a reordered child OCC-retries or private-aborts without identity/state,
      parks after one abort until prerequisite progress, and never creates hosted waiting state.
      Operation-referenced remote contributors must originate in terminal
      hosted pulls, and Convex to store no pending causal state. An absent author context or
      operation-referenced contributor aborts the whole outer push and remains nonterminal on every retry; bounded
      pull/reprocess recovery is local bookkeeping, not a CRDT settlement. Keep `replayWrite` context-free. At each official handler-
      authorized CRDT apply, prove lazy authenticated actor binding and sensitive admission for only
      the next member in canonical official order before its speculative delta. Reaching one field's apply
      must not authorize sibling fields. Final commit requires complete member consumption and
      rechecks canonical-tail or normalized-fact provenance for the whole bundle; a later failure
      must roll back every earlier speculative delta. Prove a fresh secret attempt nonce plus full
      fingerprint through real Convex serialization: the application sees only a sanitized error,
      the captured handler is poisoned even if user code catches and continues, the generated
      wrapper rethrows, only the outer lexical catch recognizes and authenticates the private signal, forgery
      fails, the nonce appears in no argument/result/log/settlement, and missing-context or
      missing-contributor abort
      rolls back the complete outer transaction.
      Replace bare-error terminalization and prove that only application `ConvexError` or a terminal
      settlement is a verdict. Application refusal creates outer-attempt claims only; honest local
      counters remain spent, a different outer is hosted-unseen and reauthorizes, and established
      hosted equality includes outer owner. Register `invalidGroup` for every remaining exact
      semantic failure with a bounded nonpersisted cause. Implement and prove the ratified
      hosted-lineage sum, use a bounded authored-context-aware eligible scan that can skip blocked descendants for
      independent later work, and define notification/recovery for non-`DocHandle` primitives rather
      than widening `discarded`. Prove the member phases in the real component path: only reached,
      authorized, identity-admitted members create actor/new-group state; actor and existing-group
      conflicts remain outer-only; a semantic failure settles prior newly admitted siblings as
      `bundleRejected`, the newly admitted failing member with its exact code, and later members
      outer-only; existing applied/rejected rows are reproduced and never rewritten; application
      `ConvexError` or handler omission/reorder/mismatch rolls every
      speculative row back and leaves every claim outer-only. Ratify one aggregate budget covering input, normalized state,
      terminal-ledger retention, concurrent I/O, pull receipts, distinct containers, and the outer
      application settlement before adding fixtures, a subject, a Rust case, or a manifest entry. No
      public hosted queue, request status, watch, maintenance API, scheduler, polling loop, hosted pending graph, or
      durable authorization shortcut may be introduced. The exact repository-law delta is
      registered in the authoritative `AGENTS.md` lexicon; [`LAW-AMENDMENTS.md`](./LAW-AMENDMENTS.md)
      is its explanatory note, not a proposal. The manifest-listed transaction and durability
      fixtures close the language-neutral design contract. The quarantined replay-bundle research
      model gives no implementation-gate credit. Production still must execute phase rollback,
      nonce provenance and poison under catch/continue, mapping/tombstone races, authenticated actor
      binding, acknowledgement, and removal against the real local store and Convex component.
- [x] Replace the acknowledgement/deletion research shape with a manifest-listed crash-complete
      state-machine fixture. `hosted/durability.json` proves one local atomic transition installs
      `TerminalOutcome` and the complete fingerprint-bound `AcknowledgementIntent` while removing
      `Envelope`; faults after each apparent write restore the pre-transaction envelope. Its hosted
      compare-delete derives SHA-256-plus-length fingerprints and authenticated outer owners and
      distinguishes `deleted`, proven `absent`, `fingerprintConflict`, `ownerConflict`, and
      nonterminal `unauthenticated`; transport/malformed results and local retirement crashes retain
      the intent. Reordered batches join by complete intent identity. Applied and refused terminal
      outcomes take the same path.
- [ ] Execute that acknowledgement state machine through the actual local durable transaction and
      real Convex component mutation. Fault before/after local commit, hosted delete, response, and
      retirement, and prove exactly-once ordinary writes, schedules, uploads, insert allocation,
      results, and unseen CRDT members. A passing in-memory subject is not transaction evidence.
- [x] Register the only active-feed packing transition: one successful push-time fold may choose
      one feed entry at or before a retained self-contained `FullFoldBaseV1`, mutually exclusively
      with one superseded-checkpoint or duplicate-node removal. `hosted/durability.json` proves
      atomic base publication/deletion, crash-before rollback, lost-response visibility, exact-retry
      no-op, the exact candidate feed-row read, one `feedEntry` removal kind and no second removal
      target, separate settlement survival, lagging-base install, pinned revision restore, and
      beyond-base refusal in independent TypeScript and Rust models. Real component transaction
      execution remains part of the hosted integration gate above.
- [x] Register bounded active-epoch physical representation reclamation independently from semantic
      causal GC. `hosted/durability.json` executes 4,096 alternating lineage-owned logical-node COW
      versions, 4,096 one-time existing-key replacements, affected-key direct reclamation,
      revision-pin release, an enduring active-origin pin, pin-insertion OCC, crash rollback/retry,
      bounded steady-state storage, zero source reads, and no shared refcount/head in independent
      TypeScript and Rust subjects. Every direct deletion range-proves the absence of a checkpoint
      or pin cut at or after the old version's `fromCommitTs` without comparing the unresolved
      current commit timestamp. Retained revisions/checkpoints/origins name only complete
      transaction-boundary feed prefixes, so no member ordinal is stored. Ignored-pin,
      no-reclamation, placeholder-comparison, intermediate-member-version, source-lookup,
      partial-crash, and shared-head mutants fail.
      This closes the design/state-machine rule and exact reference-schema indexes, not real Convex
      OCC interaction or measured access bounds.
- [x] Ratify SHA-256-plus-`u32`-length equality in `IDENTITY.md` as the versioned cryptographic
      assumption that permits canonical source-body removal. Equality is normative rather than a
      mathematical proof; changing the algorithm or domain requires a new fingerprint version.
- [x] Close replica/session retirement for version one by defining that it does not exist. Handle
      close and active-writer lease expiry release local concurrency only; actor bindings, terminal
      identities, sparse-clock membership, visibility facts, and historical position/scalar anchors
      remain mergeable for the retained lineage. Normalized representation folding may remove only
      source bytes proven redundant by source-free continuation. It cannot infer retirement from
      time, inactivity, acknowledgement, checkpoint publication, or replica eviction. Destructive
      causal collapse is therefore forbidden; superseded-epoch and detached-field removal remain
      explicit application-owned operations with tombstone protection.
- [x] Fixture the test authoring model itself: dependency/frontier capture, cursor choice, frozen
      implicit-retraction coverage, actor/group counters, internal transaction boundaries, and
      device-local test undo/redo stacks. `AUTHORING.md` and the test-only TypeScript subject execute
      that model; production bindings must not expose the helper vocabulary or a high-level editor
      API.
- [x] Prove the now-specified text-mark boundary affinity before calling the mutation algebra
      complete. `assign` and `retract` carry independent `fixed | expand` start/end affinity with no
      implicit key policy; fixtures must cover local and concurrent inserts at both edges, transitive
      expansion, interior insertion, noncontiguous/duplicate/empty refusal, mark retraction,
      visibility undo/redo composition, reopen, and normalized checkpoint parity. Canonical packing
      uses source-stable scalar runs and must not capture later/concurrent scalars through visible
      index intervals. The shared text semantic cases, production operation-codec vectors,
      normalized-capsule vectors, binding v4 materialized-change case, and native text-mark physical
      index execute those semantics independently in TypeScript and Rust. This accepts the test
      contract only; the production adapters remain gated.
- [x] Prove the now-specified opaque stable-position token in the binding v4 fixture. Capture must
      require left/right affinity, distinguish absolute start/end, seal field/epoch/container/kind
      and tree parent in copy-owned canonical bytes, locate retained historical anchors, and resolve
      authoring against the ordinal-extended frozen view without adding affinity to operation bytes.
      Execute empty and every nonempty gap, prepend/append, concurrent same-gap insertion, hidden and
      retracted anchors, losing/moved/cycle-suppressed placements, Unicode, checkpoint/future suffix,
      byte round-trip/reopen, same-token-twice authoring, and every malformed/cross-scope case. A
      local authoring result must settle with its GroupId before the matching change callback.
- [x] Fixture the now-specified bounded `field.change` channel before exporting runtime handles.
      Extend `binding/behavior.json` to v4 rather than creating a parallel binding fixture. Prove its
      stable-key baseline plus retained-version convergence under continuous writes, repeated-cursor
      idempotence, coalescing, suspension, 256-item/256-KiB scoped reset, retention-floor restart,
      reopen, visibility, refusal recomputation, restore, all origins, every per-kind after-image,
      dynamic-container owner propagation and exact owner-depth 64/65 outcomes. It exposes no raw
      operations, causal bytes, or editor-specific command API. The baseline oracle retains bounded
      immutable materialized key versions, including live and tombstone floor after-images, so it
      proves byte-identical replay without a cursor-owned snapshot.
- [x] Independently re-review the normative `BINDING.md` contract's corrected,
      manifest-hashed `binding/behavior.json` v4 fixture and its independently structured
      package-private TypeScript and Rust subjects. The first review rejected v1 because reduced
      string/id pages did not prove exact return shapes, hidden groups were discarded from anchor
      history, status used boolean substitutes and lost errors across reopen, current subscription
      and close/flush behavior were absent, refusal removal did not recompute a materialized view,
      unknown tree parents passed, and the strict decoders were asymmetric. V2 must keep mutants for
      each old false green while executing every read family, exact provenance-bearing results,
      prefix-hidden/retracted/losing positions, dynamic-container state, cursor continuation and
      scope, current/detached listeners, durable orthogonal status, exact reoffer, refusal get/list,
      cascade, retained local materialization, and reverse-causal recomputation. A later external
      audit rejected v2 because refusal records omitted the closed group disposition, authoring
      recovery was not explicitly tied to generic refusal removal, and a failed close leaked an
      open lifecycle. V3 added the then-closed rejection vocabulary; the corrected root-only
      production contract removes unreachable `dependencyCycle`, leaving the exact seven-code
      `GroupRejectionCode`. It stays distinct from the
      bounded diagnostic cause, proves `limitExceeded` / `invalidGroup` / `staleEpoch`, and closes
      and detaches after a failed durability fence while retaining recovery. V4 retains those
      corrections and adds the stable-position, sealed-cursor, bounded-MVCC baseline, derived
      retention/reset, owner-path, origin, per-kind change, exact identity-token, encoded-page-byte,
      stable-position pagination, bigint-rank, and deterministic unordered-list matrices above.
      Independent review validated the combined fixture and retained mutants. The subjects remain
      test oracles, not production code. The one-root corpus rewrite also passed review.
      The production value body codec and environment-specific Convex/client authorization adapters
      remain separate blockers. The behavior contract is reviewed, but the package root must remain
      free of runtime handles until those production gates pass.

The gate is intentionally strict. A compact implementation that passes an incomplete suite is more
dangerous than retaining Loro while the missing semantics are made executable.

Fixture growth is deliberately consolidated. The normalized capsule has one dedicated maintenance
fixture because its same bytes and `NodeRefV1` are consumed by admission, folding, and receipts;
splitting those vectors among hosted fixtures would create competing codec authorities.
`hosted/durability.json` now owns acknowledgement plus opaque-root actor ordering;
`hosted/native-component.json` owns physical layout plus replica-context/OCC workloads. It extends
the existing binding behavior and text-mark semantic fixtures in place, and extends the existing
production-codec workload for page/priority/lazy-decode vectors. Splitting each bullet above into a
new fixture file would make review boundaries weaker, not stronger.
