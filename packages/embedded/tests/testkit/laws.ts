/**
 * Every law anchored in `AGENTS.md`, bound to whatever refuses a violation of it today.
 *
 * @remarks
 * Five data-loss bugs shipped from code written to fix data loss, and nearly every one violated a
 * law this document already stated. The specification predicted the bugs; nothing compared the code
 * to the specification. This registry is that comparison's index: `scripts/style.ts` asserts that
 * every `law:` anchor has an entry here, that every entry has an anchor, that every tag an entry
 * lists still occurs somewhere in the tree, and that no `law:` tag in the tree names a law nobody
 * registered.
 *
 * The mechanism verifies linkage and existence only. It never runs a check and never judges
 * behaviour — a linkage audit that graded behaviour could certify a bug the way the fake socket and
 * the fixture ids did. What it buys is that a law with no checker is a reviewed `unchecked` entry
 * carrying a reason, visible in a diff, instead of silence.
 *
 * `class` is the strongest checker that refuses *every* violation of the law as written. A checker
 * that covers only part of a law leaves it `unchecked`, and the `reason` names both what is covered
 * and what is not; that keeps the `unchecked` list usable as a work queue rather than as a
 * half-truth. `prod` means production code raises on the violation. `oracle` means a gate-lane test
 * asserts the law against real behaviour. `surface` means the `surface` lane pins it. `lint` means a
 * static audit refuses it. `property` means a randomized test explores it. `prose` means the
 * statement is definitional, advisory, or a rule about editing this document, so there is nothing
 * mechanical to check; those entries exist so the completeness check can be total.
 *
 * `checks` are literal tags that must each occur at least once under `src`, `tests`, `scripts`, or
 * `crates` — a production symbol, the text a refusal emits, a test title, or a `law:<id>` marker
 * comment placed at an enforcement site. This file is excluded from that search, so an entry can
 * never satisfy itself. `unchecked` and `prose` entries carry no tags and must carry a `reason`.
 *
 * This module deliberately imports nothing, so the plain-Node style script and the Vite-resolved
 * test graph can both read it.
 *
 * @internal
 */

type LawClass = "prod" | "oracle" | "property" | "lint" | "surface" | "unchecked" | "prose";

interface Law {
  /** The `law:<id>` anchor this entry answers to, as written in `AGENTS.md`. */
  readonly id: string;
  readonly class: LawClass;
  readonly checks: readonly string[];
  /** Required when nothing checks the law: what is missing, and what is covered instead. */
  readonly reason?: string;
}

export const laws: readonly Law[] = [
  {
    id: "lexicon-authority",
    class: "prose",
    checks: [],
    reason: "A rule about editing this document, addressed to authors rather than to code.",
  },
  {
    id: "native-spellings",
    class: "prose",
    checks: [],
    reason:
      "An exemption that narrows the other lexicon laws rather than a rule of its own. The style audit implements slices of it as allowlists (nativePlatformSymbols, toolRequiredFiles, generatedPaths), but there is no violation of this statement to refuse.",
  },
  {
    id: "entity-verbs",
    class: "unchecked",
    checks: [],
    reason:
      "Covered in part by `tests/surface/vocab.ts`, which reads the published component declarations and compares the two public entity namespaces against the verb table: `crdt` and `rev` each read one entity as `get` and many as `list`, and neither names a create with a retired synonym. The rest is a `test.fails` pin — `law:entity-verbs — a public entity operation uses an approved or registered verb` now names `rev.createReplay` and `rev.retain`, whose verbs are in neither the table nor the domain-verb registry — and a pin documents a violation the way an entry here does; it refuses none. `rev.checkpointWrite` was a third and is withdrawn: `protocol.replayWrite` already staged a push's revision captures, so the driver's own staging mutation rewrote rows the component held and naming the capture is the whole of its part. The two that remain are driver-plane rather than application vocabulary, and neither can be withdrawn by declaring it `internalMutation`: a component's internal functions do not appear in its `ComponentApi`, as `rev.createLocal`, `rev.retainLocal`, and `rev.restoreRead` do not, and the hosted driver in `src/server/define.ts` substitutes both for the app's own reference from the app's address space. Three holes remain. The style audit still bans only a subset of the disallowed spellings on exported symbols (find/lookup/collect/put/upsert/update/modify/persist/make), so `insert`, `add`, `save`, `set`, `fetch`, `scan`, `all`, and `getAll` are unrefused outside those two namespaces. No check knows which exports are public entity operations, so the scope is taken from `law:storage-nouns` and the client class and `DefinedEmbedded` — whose members are Convex-native function kinds — go unexamined. And the `update` row's requirement that the payload argument be named `patch` is unexercised, because the published surface declares no public `update`.",
  },
  {
    id: "public-delete",
    class: "surface",
    checks: ["exports its exact declaration surface", "classifies every exported package path"],
    reason:
      "The surface lane pins each entrypoint's exact export list, so a `delete` alias cannot appear on the published surface without failing. Component functions the package does not export are outside that pin.",
  },
  {
    id: "domain-verbs",
    class: "prose",
    checks: [],
    reason: "A rule about registering semantics in this document before exposing them.",
  },
  {
    id: "restore-semantics",
    class: "oracle",
    checks: [
      "revision restore replaces the opaque CRDT head atomically",
      "restore advances the field epoch and removes nothing from the superseded one",
    ],
  },
  {
    id: "compact-not-public",
    class: "oracle",
    checks: ["exposes no compaction entry point to applications"],
  },
  {
    id: "domain-verb-registry",
    class: "prose",
    checks: [],
    reason: "A rule about editing this document before exposing a verb.",
  },
  {
    id: "storage-verbs",
    class: "unchecked",
    checks: [],
    reason:
      "Covered in part by `tests/surface/vocab.ts`, which walks every method the published declarations reach through `RuntimeStorage` and `StorageBackend` — the TypeScript half of the boundary — and holds that none uses a spelling the table absorbs and that the wire transfer is spelled `push`/`pull`. `law:storage-verbs — every storage method is spelled with an approved verb` is a `test.fails` pin over seven: `remote.start` where `law:bare-verbs` names the root verb `open`, `remote.identity`, `commitOneDocWrite`, and the four `*DebugRead` roots that carry the flattened binding form. `remote.identity` is a missing verb rather than a duplicate of `identity.read`: it refreshes auth, queries the deployment for the identity and wire contract it accepts, and writes that answer into the store, which is what the local `identity.read` then returns, so both spellings stay. A pin documents a violation and refuses none. The Rust stores and the napi/wasm bindings are not read at all, so their spellings are compared neither against the table nor against their TS twins, and the style audit still bans only a subset of absorbed spellings on exported TS symbols and public Rust items, leaving `store`, `stage`, `import`, `drop`, `prune`, `truncate`, `serialize`, and `deserialize` unrefused there.",
  },
  {
    id: "bare-verbs",
    class: "prose",
    checks: [],
    reason: "An exemption list for the storage verb table, not a rule with a violation.",
  },
  {
    id: "ffi-flattening",
    class: "unchecked",
    checks: [],
    reason:
      "Covered in part by `tests/surface/tools.ts`, which compares all three spellings the law names as they ship: the TypeScript storage methods reachable through `RuntimeStorage` and `StorageBackend` on the published declarations, the method names the loaded native artifact's `Store` class exports, and the `pub fn` items in `crates/node/src/lib.rs`. Every one of the binding's 79 methods is in the flattened camelCase form and has its snake_case twin in the Rust source, and `every storage method flattens to its binding spelling` now refuses the remaining direction: all 60 published storage methods have a binding method spelled as their flattening, `crdt.checkpoint.read` against `crdtCheckpointRead` and `local.fields.read` against `localFieldsRead` included. Not covered: the law's second sentence, that a public operation's name is not mechanically inherited from the storage method it calls — no published artifact records which primitive a component function calls, so mechanical inheritance is undecidable from the surface; the eight compound public leaves are pinned as the flattened binding form in `tests/surface/vocab.ts` under `law:namespace-grammar`. The four `*DebugRead` roots and `commitOneDocWrite` pinned under `law:storage-verbs` are not a second violation of this law: each has an exact binding twin, so the correspondence is mechanical, and what they carry is the binding's flattened spelling on the TypeScript side where the law's example gives a dotted `rev.read`. Also not covered: the wasm binding, an emnapi build of the same napi declarations that is therefore not enumerated on its own, and the Rust items outside `crates/node/src/lib.rs`, so the store crates' own `rev::read` layer is compared with nothing.",
  },
  {
    id: "convex-native-vocabulary",
    class: "prose",
    checks: [],
    reason: "Names the boundary where the lexicon stops applying; there is no violation to refuse.",
  },
  { id: "noun-crdt", class: "prose", checks: [], reason: "A noun definition." },
  {
    id: "noun-rev",
    class: "unchecked",
    checks: [],
    reason:
      "The prohibition is now checked and holds. `tests/surface/vocab.ts` reads the published component and `ctx.db` namespaces and every identity field `ComponentApi` declares: no namespace is named `history`, `branch`, or `ref`, no identity field is `historyId`, `branchId`, `refId`, or `revisionId`, and `revId` is the spelling in use. What is not covered is the sentence's edge. It constrains public namespaces and identity fields and permits the full word `revision` in internal type names and prose, and says nothing about a public type name or a public data field — both of which carry the full word on the published surface: `EmbeddedRetainedRevision` is exported from the browser entrypoint, and `SettlementBase.revisions` and the push argument `revisionCheckpoints` are public shapes. `law:lexicon-authority` governs return fields, which makes those violations under one reading and not under the other; the check takes the narrow reading and refuses neither. Namespaces outside the component surface and `ctx.db` — the client class, `local` — are not scanned.",
  },
  { id: "noun-doc", class: "prose", checks: [], reason: "A noun definition and its rationale." },
  {
    id: "doc-field",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/surface/vocab.ts` now checks the four spellings together on the published declarations — `e.doc` on the exported `e`, `docField(table, rowId, field, projection)`, `ctx.db.doc.apply` on the public mutation ctx, and `client.loro` returning a `DocHandle` — plus that the handle declares `doc` and `value`, that its status union declares `dirty`, `rebind`, and `error`, and that nothing the handle, its options, its status, its rewind cause, or the capability publishes is named `crdt*`. All of that holds. Not covered: every behavioural clause, above all that Embedded never constructs the `LoroDoc` and that the handle and an editor binding share one Loro runtime instance. Nor is the reverse direction of the `crdt`/`loro` split stated or checked — the published internal `Runner` reads durable field state through `loro.read`, where `crdt` is the maintenance namespace for stored field state. `docField`'s positional arguments are `law:facade-arguments`'s, and that `ctx.db.doc.apply` names the row `id` rather than `rowId` is pinned by `law:id-argument-names`.",
  },
  {
    id: "doc-reoffer",
    class: "oracle",
    checks: [
      "re-offers text typed while the runtime was unreachable once it is readable again",
      "carries every operation when the row traded its id before anything landed",
      "carries what the replacement is missing when part of the session landed",
    ],
  },
  {
    id: "doc-verdict",
    class: "oracle",
    checks: [
      "keeps authored text when a write fails without the store refusing it",
      "keeps authored text when the write and its one re-offer both fail unanswered",
      "rewinds only for a re-offer the store answered, never for one it failed to deliver",
    ],
  },
  {
    id: "doc-discarded",
    class: "oracle",
    checks: ["hands the retiring session to status listeners before a refusal replaces it"],
  },
  { id: "noun-storage", class: "prose", checks: [], reason: "A boundary definition." },
  { id: "storage-nouns", class: "prose", checks: [], reason: "A list of reserved nouns." },
  {
    id: "namespace-grammar",
    class: "unchecked",
    checks: [],
    reason:
      "Covered in part by `tests/surface/vocab.ts`, which reads the component namespaces and the `ctx.db` CRDT field namespaces off the published declarations: every segment is one lowercase word that is not a plural, and no operation nests past `noun.noun.verb`. Two `test.fails` pins carry the rest, and a pin refuses nothing. `a public operation's leaf is one verb` names seven compound leaves — `protocol.causalRead`, `protocol.checkpointRead`, `protocol.replayConsume`, `protocol.replayWrite`, `protocol.settlementRead`, `protocol.witnessRead`, `rev.createReplay` — which is the flattened form `law:ffi-flattening` keeps out of a public operation. `no public namespace exists for one method` names `ctx.db.count` and `ctx.db.text`, nouns this document registers nowhere; `ctx.db.doc` is exempt because `law:doc-field` registers the noun and mandates `ctx.db.doc.apply` by name, and `ctx.db.set` reaches the two operations the law asks for. Not covered: `DefinedEmbedded`'s `replicated`/`remote` builder namespaces, left out as Convex-native function kinds; `LocalMutationCtx`'s `db`, which repeats the same four CRDT namespaces; whether a nested namespace is a true sub-resource, which `remote.client` is assumed to be; and the singular-noun rule itself, enforced only as the spelling proxy 'one lowercase word not ending in s'.",
  },
  {
    id: "maintenance-vocabulary",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/surface/vocab.ts` now compares the canonical eight against the published component declarations. `every canonical maintenance operation is published` holds, and `crdt` matches exactly — it was already pinned by `exposes no compaction entry point to applications`. `the maintenance namespaces publish nothing else` is a `test.fails` pin: `rev` also publishes `rev.createReplay` and `rev.retain`, two public maintenance operations registered nowhere. A pin documents a violation and refuses none. A third, `rev.checkpointWrite`, is withdrawn, and with it the checkpoint `law:blocking-revisions` keeps a private implementation detail: `protocol.replayWrite` stages a push's revision captures under the same `<replayId>:<ordinal>` the driver derives and `protocol.replayConsume` re-reads them, so the driver's staging mutation rewrote rows the component already held and could be deleted rather than merely hidden. The two that remain are driver-plane — a replay envelope and a settlement `origin` are their arguments, only `src/server/define.ts` and `src/runtime/runner.ts` call them, and the revisions guide lists exactly the canonical five as the component surface — but Convex publishes no visibility between the two: an `internalMutation` leaves the `ComponentApi` entirely, and the hosted driver substitutes both for the app's own reference across the component boundary. The unregistered operations are therefore a missing namespace rather than a missing `internal`, and this document names no namespace for the driver plane that `protocol` already is. Not covered: an operation placed under some namespace other than `crdt`/`rev` that is a maintenance operation in fact, which nothing detects; the argument and return shapes, which are `law:id-argument-names`'s and `law:list-filters`'s.",
  },
  {
    id: "crdt-remove-epoch",
    class: "prod",
    checks: [
      "Only the expected detached CRDT epoch can be removed.",
      "rejects active state and removes a detached field",
      "removes an epoch superseded by restore while the field stays active",
    ],
  },
  {
    id: "rev-remove-active",
    class: "prod",
    checks: ["The active revision cannot be removed."],
    reason:
      "The component refuses the removal, so the law itself is enforced. No gate lane exercises the refusal: its only test lives in the quarantined `remote` lane, so a regression would be caught by nothing but review.",
  },
  {
    id: "blocking-revisions",
    class: "unchecked",
    checks: [],
    reason:
      "Nothing refuses a `blocker` namespace or a public read of a checkpoint or payload; the prohibition is honoured only by review. The checkpoint half is now half-honoured and still refused by nothing: `rev.checkpointWrite` was withdrawn once it proved redundant — `protocol.replayWrite` already staged a push's revision captures under the same key — so the maintenance namespace no longer publishes a checkpoint. `protocol.checkpointRead` remains, and it is a read of exactly the representation term `law:domain-verb-registry` says does not become a public operation; nothing refuses it, and no pin names it. The `blocker` half is unreachable from any gate lane: enumerating a blocking revision through `rev.list` needs the hosted component, which no gate lane can drive without a deployment.",
  },
  {
    id: "no-removal-policy",
    class: "unchecked",
    checks: [],
    reason:
      "The no-silent-archival law. Covered on the device by `tests/runtime/keep.ts`: a local-only client that authors 65 operations and 64 KiB into one CRDT field, then closes and reopens the store, still holds every one of those causal effects and every character of the authored text, so no write count, byte threshold, or open-time sweep removed application data there. Three things remain unrefused. Nothing bans `ctx.scheduler` from the component's maintenance modules — the ban is exactly the shape a static check could hold and does not. Nothing exercises a timer: the device check is write- and open-driven, and a sweep on a long clock would pass it. And the hosted half is untouched, because `crdt.remove`, `rev.remove`, and `rev.restore` live in the component and no gate lane can call them.",
  },
  {
    id: "compaction-internal",
    class: "unchecked",
    checks: [],
    reason:
      "`compact-not-public` pins the absence of an entry point, and `tests/runtime/keep.ts` now holds the precondition: a runtime with no deployment writes no CRDT checkpoint at all after a load that authors 65 effects, so nothing folds where there is no push to fold in. The bound on what the fold may touch once a push does run is still unrefused — nothing checks that it reads only what the push already read, writes only that field's checkpoint, and cannot run outside an application-called mutation. Reaching that needs the component push, which no gate lane can drive.",
  },
  {
    id: "fold-single-removal",
    class: "unchecked",
    checks: [],
    reason:
      "Vague as written, and the code and the prose disagree. `checkpointRemove` refuses outright when a retained revision references the checkpoint, but when only the blob is shared it still deletes the checkpoint row and merely spares the blob — so `skip that removal` means two different things on the two branches. Sharpen the prose before writing a check. Still unchecked after the `keep.ts` pass: the removal is a step of the hosted push fold, and a device that never pushes never reaches it, so no gate lane can observe either branch.",
  },
  {
    id: "checkpoint-identity",
    class: "prod",
    checks: [
      "crdt_checkpoint_fold_advances",
      "crdt_checkpoint_content_matches",
      "CRDT checkpoint epoch is immutable unless its fold advances",
    ],
  },
  {
    id: "kind-immutability",
    class: "prod",
    checks: [
      "candidate_crdt_kind_assert",
      "CRDT checkpoint kind is immutable within one epoch",
      "CRDT effect repository kind does not match its manifest",
    ],
  },
  {
    id: "seeded-conversion",
    class: "unchecked",
    checks: [],
    reason:
      "`SEED_PEER` seeding exists in `crates/storage/src/crdt/field.rs` and the server refuses a non-seed peer at a first touch. Both halves the device can reach are now checked and hold in `tests/runtime/keep.ts`. `migration carries the row's stored plain value through the conversion` promotes `v.string()` to `e.text()` and reads the value back through the upgraded schema; it was a `test.fails` while the candidate migration dropped every row of a replicated table whose CRDT field set changed, and it passes since that was fixed. `two devices seed the same value byte-identically` has two devices write the same plain value into a declared `e.text()` field and compares the seed effect the store keeps, which agrees across devices. Not covered: the byte-identity claim is exercised only on the declared-field path, so nothing checks that the value carried through a conversion is itself seeded under `SEED_PEER` rather than under a device peer; and the sentence about a row rebuilt from an after-image needs the hosted revision path, which no gate lane can drive.",
  },
  {
    id: "kind-change-refused",
    class: "prod",
    checks: [
      "candidate_crdt_kind_assert",
      "field's kind cannot change while the field holds causal history",
    ],
  },
  {
    id: "setup-device-only",
    class: "prod",
    checks: [
      "law:setup-device-only — a setup action cannot write a replicated row",
      "cannot call replicated function",
    ],
  },
  {
    id: "dropped-field-dormant",
    class: "unchecked",
    checks: [],
    reason:
      "Covered at the pull seam by `disclosedCrdtRow`, which refuses a follow-up checkpoint or causal read of a field the schema no longer declares, pinned by the surface lane's `reports a causal read of an undeclared CRDT field as stale without reading effects` and its checkpoint sibling; before that gate a dropped field stayed readable as raw effect bytes, so dormancy held on the device and not on the wire. The storage half now runs in a gate lane, in `tests/runtime/keep.ts`, and all four clauses hold there. The store opens under a schema that drops or demotes the field, the field's causal effects survive that generation byte for byte, and both dispositions the law names reclaim: a later release declaring the same field and kind again reads back the authored text, and so does one that declares it again after a demotion to a plain field. The two reclaim tests were `test.fails` pins while the candidate migration dropped every row of a replicated table whose CRDT field set changed, leaving the retained state no row to attach to; they pass since that was fixed. Not covered on that path: reclaim is exercised for `e.text()` only, and only across one intervening generation, so a field dormant through several releases or declared again at another kind is unchecked. The Rust-side test, `a_crdt_field_the_target_stops_declaring_migrates_and_keeps_its_state_dormant` in `crates/storage/tests/crdt_repository.rs`, asserts only the manifest and effects and so passes over exactly this; neither `vp run ready` nor CI runs it, because CI runs only the `migration` and `stress` Rust targets.",
  },
  {
    id: "copy-idempotence",
    class: "prod",
    checks: [
      "crdt_effect_copy_unlocked",
      "CRDT effect id was reused with different causal bytes",
      "crdt_checkpoint_content_matches",
    ],
  },
  {
    id: "envelope-expiry",
    class: "unchecked",
    checks: [],
    reason:
      "Nothing refuses an expiry path that reaches a canonical document, applied CRDT, revision, or file record, and nothing checks that a replay envelope holds a reference rather than a second copy of causal bytes. It is also unreachable from any TypeScript gate lane: the store's envelope surface (`remote_push_envelope_write` / `_read`) is not exposed on the napi binding, so a lane can only reach expiry through a live push, and the one Rust test file for it, `crates/storage/tests/envelope.rs`, is in neither of the `migration` and `stress` targets CI runs. A durability law with no runnable checker on either side.",
  },
  {
    id: "facade-arguments",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/surface/shape.ts` reads the published declarations and holds that every component function's argument list is one object. The discriminated-union carve-out is refused: `protocol.commit` and the `pull` / `push` endpoints each name their union `request`, and a fourth spelling would fail. One violation is pinned rather than refused: the five CRDT field writers on the public mutation ctx take positional `(table, id, field, ...)`. Nothing checks a facade of the `(ctx, args)` form, of which the published surface has none today, and the `input` / `opts` spellings are unrefused because no argument uses them.",
  },
  {
    id: "id-argument-names",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/surface/shape.ts` holds that `rev.get`, `rev.remove`, and `rev.restore` take the whole `{ table, rowId, revId }` tuple, that the component CRDT field operations take `{ table, rowId, field }`, and that `crdt.remove` declares `expectedEpoch`. One violation is pinned rather than refused: the `ctx.db` CRDT field writers name the row identity `id`. Nothing checks `id` / `ids` / `<entity>Id` on the client surface, and the storage and protocol namespaces `law:storage-nouns` keeps out of the entity vocabulary are deliberately outside the check.",
  },
  {
    id: "list-filters",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/surface/shape.ts` holds that every `list` in the public `crdt` and `rev` namespaces declares exactly `paginationOpts` and an optional `where`, and that no argument anywhere in the component surface spells an ordering `sort`, `sortBy`, `sortOrder`, `direction`, `ascending`, `descending`, `asc`, or `desc`. Nothing yet declares `orderBy`, so the positive half of the sorting rule is unexercised, and a `list` reached other than through the component surface is uninspected.",
  },
  {
    id: "pagination-shape",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/surface/shape.ts` compares every paginating component declaration against the law: the five reads that declare `paginationOpts` return exactly `{ page, isDone, continueCursor }`. Two violations are pinned rather than refused: `protocol.causalRead` and `protocol.checkpointRead` resume from a bare `cursor` and return `continueCursor` and `isDone` beside `effects`, `chunks`, and `checkpoint`. A batched removal returning `{ deleted, isDone }` is read as outside the law, because a delete has no page to return; that reading is unchecked.",
  },
  {
    id: "get-list-shape",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/surface/shape.ts` holds the two crisp halves: every `get` in the public `crdt` and `rev` namespaces returns the entity or `null`, and every `list` there paginates. `a naturally bounded list` still names no bound, so no check can decide whether a given `list` was entitled to return an array instead; none does today, so the clause is never reached. Sharpen the prose before a check can cover it.",
  },
  {
    id: "maintenance-composability",
    class: "unchecked",
    checks: [],
    reason:
      "Vague as written: `independently revalidate advisory reads` and `directly composable with crons/Workpool/CLI/retries` name no observable either a test or a static check could hold. Sharpen the prose before writing a check. The one clause that is sharp, that the commands are idempotent, is checkable — a second `rev.remove` or `crdt.remove` of the same target must settle rather than raise — but only against the component, which no gate lane can call without a deployment.",
  },
  {
    id: "no-automatic-maintenance",
    class: "unchecked",
    checks: [],
    reason:
      "The same prohibition as `no-removal-policy`, restated as an argument-shape rule. The `never schedules anything` half is covered on the device by `tests/runtime/keep.ts`: after a load of 65 authored operations and a reopen, the store's durable schedule holds no job, so the runtime queued nothing the application did not ask for. Unrefused: the same static ban on `ctx.scheduler` in the component's maintenance modules that `no-removal-policy` names, and threshold-triggered maintenance on the hosted side, which no gate lane can reach.",
  },
  {
    id: "no-parallel-status",
    class: "prose",
    checks: [],
    reason: "An architectural preference; a parallel status system has no mechanical signature.",
  },
  {
    id: "id-currency",
    class: "unchecked",
    checks: [],
    reason:
      "Covered in part by `tests/runtime/seam.ts`: a replicated read publishes no id in the hosted grammar across a spliced address, a projected `_id`, and a declared `v.id`, and a local id resolves at a `v.id` argument with no mapping present. Those positions are all `v.object` and `v.array`; one position over, the missing `record` branch named under `id-seams` makes the same statement false, so the covered cases are not the law. The symmetric half is unexercised — nothing checks that a `remote.*` function never hands the application a local id. The grammar also still has two definitions that can drift: `isLocalIdShape` is the production home, but `src/devtools/ui/json/editor.ts` re-inlines the `table|<32 hex>` regex instead of importing it.",
  },
  {
    id: "id-seams",
    class: "unchecked",
    checks: [],
    reason:
      "The totality claim is false today. `validatorIdReferences` (`src/schema/id.ts`) walks `id`, `object`, `array`, and `union` but not `record`, so a `v.id` under a `v.record` is invisible to all three seams at once. The demo's projection validator is `v.record(v.string(), v.any())`. `tests/runtime/seam.ts` now documents that rather than refusing it: `law:id-seams — a v.id under a v.record is a seam position exactly as one under a v.object` is a `test.fails` pin, and a pin records a violation the way an entry here does — it cannot prevent one. Nothing enumerates the validator combinators against the three seams either, so the next container added drifts exactly as `record` did.",
  },
  {
    id: "id-seam-reads",
    class: "unchecked",
    checks: [],
    reason:
      "Covered in part by `tests/runtime/seam.ts`: a spliced address, the `_id` of a projection the server could not match whole, a dirty-deleted row's retained base, and a `v.id` position a `returns` validator declares each publish the referenced row's local twin; a retained entry keeps its hosted ids after a read has translated them; and an address with no local twin leaves the local compute to answer. Three holes remain, two of them `test.fails` pins, which document a violation and refuse none. First, the `returns`-validator half of the seam runs through `validatorIdReferences`, which skips `record` — so a hosted id under a record is published to the application instead of being translated or refused. Second, a residue survives the projected-row fix: `localizeIds` (`src/runtime/cache.ts`) also collects `v.id` positions whose value came from an argument rather than from a row the query read. Those never pass through page commit, so no pull can mint their twin, yet a missing twin is reported as a storage-invariant fault — `src/runtime/runner.ts` emits a read-path `EMBEDDED_DESYNC` naming no table, on first evaluation — and the application is answered with an error and no value at a position `law:id-seam-arguments` says the argument seam may admit verbatim. Third, the `EMBEDDED_DESYNC` clause is asserted at no altitude: `reconstruct` throws a plain `Error` carrying no code and the classification happens above it, so what a test at the read can hold is that the local compute answers, not that this code named the fault.",
  },
  {
    id: "id-seam-arguments",
    class: "unchecked",
    checks: [],
    reason:
      "Admission substitutes the local twin through `validatorIdValues`, which inherits the missing `record` branch, so a hosted id under a record is neither substituted nor refused at a mutation; `tests/runtime/seam.ts` pins that as a `test.fails`, which documents the violation and refuses none. The `v.object` half is covered there: a disclosed hosted id at a `v.id` mutation argument is substituted before the handler runs. One test passes for a mechanism the law does not name — `an undisclosed hosted id under a v.record is refused at mutation admission` holds because plain `v.id` type validation rejects a hosted string, not because disclosure admission refused it. The law states an observable rather than a mechanism, so the test is legitimate, but the observable is being held by something other than the seam. Nothing covers an undisclosed hosted id at a `v.object`-position `v.id` mutation argument, and the query clause's `runs foreign` half is unheld: a query so admitted is answered with an error instead, the contradiction recorded under `id-seam-reads`.",
  },
  {
    id: "id-seam-results",
    class: "unchecked",
    checks: [],
    reason:
      "The replay's id positions come from the same `returns`-validator walk, so a result id under a record crosses as hosted and never comes back as local. `tests/runtime/seam.ts` pins that as a `test.fails` comparing the record walk against the `v.object` one, which documents the violation and refuses none. The law's own claim is exercised nowhere: no test drives a mutation result out as hosted and back as local through a replay, so the `v.object` path serves only as that comparison's base and is itself unchecked.",
  },
  {
    id: "id-no-widening",
    class: "unchecked",
    checks: [],
    reason:
      "One of the three prohibitions is covered in part by `tests/runtime/seam.ts`: an id a replicated read published can be written back at a `v.id` argument, and an unmapped id at a declared `v.id` reaches the application in no hosted form. Under a `v.record` it does, because the walk finds no id position there and so has nothing to translate or refuse — pinned as a `test.fails`, which documents the violation and refuses none. The other two are unrefused: nothing detects a widened `v.id()`, which is the one of the three a static audit could hold, and nothing detects a dropped row offered as a resolution.",
  },
  {
    id: "pull-acceptance",
    class: "unchecked",
    checks: [],
    reason:
      "Both halves now decide from durable state: the row path reads the store's projection for each changed row (`pull_change_is_settled`), and the CRDT path reads the local manifest in `prepare_crdt` before any round trip, replacing `accepted_crdt`'s read of `last_result` — which was empty on every fresh driver, so a warm converged store re-pulled the causal history of each field on every reload. Neither half is refused. The CRDT half is pinned by a Rust unit test, `a_converged_field_costs_no_round_trip_on_a_fresh_driver`, which counts the hosted queries a driver with no `last_result` spends on an already accepted field; the row half has no equivalent, and `cargo test` runs in neither `ready` nor CI, so that pin holds nothing in a lane. No gate lane can reach either decision either. Both are made upstream of `consumeRemoteTick`, which is where the `runtime` lane enters a tick — by the time a tick is consumable the accept/skip verdict has already been taken — and the enforcement site is Rust. That is now reachable: `ready` runs `vp run rust` (`cargo test --workspace --locked`) and the publish workflow runs `cargo test -p remote`, so `a_converged_field_costs_no_round_trip_on_a_fresh_driver` pins the CRDT half in a gate. The row half has no equivalent pin, and no lane reaches either decision through the client, since both are taken upstream of `consumeRemoteTick`.",
  },
  {
    id: "pull-commit",
    class: "prod",
    checks: ["remote_page_disclosure_verify_unlocked", "local_id_for_server_unlocked"],
  },
  {
    id: "pull-desync-recovery",
    class: "prod",
    checks: ["recover_remote_page_desync", "desync_reprocessing"],
  },
  {
    id: "connection-lifecycles",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/runtime/connect.ts` restates both member lists from the law and keys an exhaustive `Record` off each declared union, so a status added to or removed from either lifecycle fails to typecheck and a drifting restatement fails the lane; it also sweeps every `EmbeddedRemoteStatus` through the connection mapper and holds that none is published outside the replication union, and that a replication transition leaves `local` untouched. The membership half is enforced by the compiler rather than by the lane, so a status added to a union and to the restated list in one change still passes, and the `local` lifecycle is exercised only at `idle`, `failed`, and `closed`. A third closed code set can still drift the same way: `EmbeddedConnectionErrorCode` is restated by hand rather than derived from `EMBEDDED_ERROR_CODES`, so a member added to it is registered nowhere until a test happens to drive the path that reports it (see `law:error-code-closed`).",
  },
  {
    id: "blocked-vs-error",
    class: "unchecked",
    checks: [],
    reason:
      "Three instances are pinned — `a desync pull diagnostic surfaces its own code as a replication error, not blocked`; the deferred platform path in `tests/runtime/connect.ts`, where a store whose owner lease cannot be taken with a deployment configured reports `local: failed` and `replication: blocked` under one `EMBEDDED_STORAGE` code and is never reported as `error`, while a transport fault with a usable runtime reports `error`; and the prebuilt-runtime path a worker-backed adapter uses, where a rejected runner acquisition with a configured remote now reports `local: failed` and `replication: blocked` rather than leaving replication at `starting` for a runtime that will never open. Both start paths report a never-opened runtime through one `failLocalStart`, so they can no longer diverge. The law itself is still unrefused: nothing prevents another local fault from being reported as `error` or another replication fault as `blocked`, the prebuilt pin asserts only the disposition and not that the blocked `code` matches the local one, and the prose is unsettled for the case that matters most, a local runtime that dies after replication came online.",
  },
  {
    id: "devtools-tabs",
    class: "unchecked",
    checks: [],
    reason:
      "Covered in part by `tests/surface/tools.ts`. The published `EmbeddedDevtoolsView` union is exactly the seven documented identifiers and `EmbeddedDevtoolsSnapshot` carries a section named for each, so a tab added to or dropped from the published surface fails the lane. The round-trip half is exercised behaviourally against a client with no deployment configured: with `fetch` and `WebSocket` replaced by sentinels that throw, `refresh` and both `getSnapshot` calls complete, the `crdt` tab still reports the edited field's device-local state, and the `crdt` tab's `unavailable` names both `detached` and server-side `compaction` rather than fetching them. Not covered: the tab list the panel's own UI holds, which is still compared with nothing — the surface lane runs in Node and mounting the panel needs a DOM, so `src/devtools/core/types.ts` and `src/devtools/ui/tabs/index.ts` can still drift apart; and `replication` renders the `type: \"remote\"` diagnostic stream, which a deployment-free client never emits, so only the tab's ability to render without a network is shown, not what it renders.",
  },
  {
    id: "devtools-sink",
    class: "unchecked",
    checks: [],
    reason:
      "Covered in part by `tests/surface/tools.ts`, which starts the sink on a real client and drives ordinary mutations through it. A collector that rejects every batch is attempted exactly once and then dropped — measured against an answering collector that receives more than one batch over the same spacing, so a single attempt is a disabled sink rather than one batch's worth of events — and all five mutations still settle. A `test.fails` pin, `forwarding raises nothing into the application`, carries the rest, and a pin refuses nothing: the flush serializes the batch with `JSON.stringify` and neither guards it nor disarms itself when it throws, so a row holding a `v.int64()` value — an ordinary Convex type, carried verbatim inside a `data` event — makes the batch timer raise `TypeError: Do not know how to serialize a BigInt` into the host, once per batch, forever. No event is ever delivered and the sink is never disabled. The same unguarded flush turns any synchronous failure into the same uncaught error; a `fetch` that throws rather than rejecting was confirmed to do so. The client operation itself does settle in every case tested, so the law's literal `never fails a client operation` is unrefuted; what is refuted is that the forwarding is best-effort. Not covered: the browser path, where the uncaught error reaches `window.onerror` — the lane is Node, so that consequence is inferred rather than observed; the `sink` option on `mountEmbeddedDevtools`, including `sink: false`; and a collector that hangs instead of refusing.",
  },
  {
    id: "devtools-log-shape",
    class: "surface",
    checks: [
      "appends forwarded events to the log as one JSON object per line",
      "rotates the previous run aside so one file is never two servers",
    ],
  },
  {
    id: "error-code-closed",
    class: "unchecked",
    checks: [],
    reason:
      "The carries-a-cause half is refused for the settlement channel by `tests/runtime/connect.ts`: two hosted refusals differing only in the condition that produced them settle under one `EMBEDDED_REJECTED` and reach the application each carrying its own `cause`, so the shared code is no longer the whole of what the application receives. The closed half is now covered for the replication lifecycle in the same file: the code a transport fault reports on `connectionState()` must be a key of `EMBEDDED_ERROR_CODES`, and `tests/unit/error.ts` restates that registry whole, so a code added to or dropped from it fails the lane. Not covered: nothing ties a producer's code set back to a registry, so `EmbeddedConnectionErrorCode` (`src/runtime/client.ts`) and the settlement codes on `EmbeddedMutationSettlement` can each gain a member no registry names, and only the one path a test drives would notice; the local lifecycle's residual, `EMBEDDED_RUNTIME`, reaches no such assertion at all.",
  },
  {
    id: "cause-shape",
    class: "unchecked",
    checks: [],
    reason:
      "The bounded half is enforced in production by `CAUSE_MESSAGE_MAX` and `truncate_cause_message`, and the settlement wire shape stays closed to `code`. `tests/runtime/connect.ts` covers the one cause the public surface reports today, the Loro handle's `rebind`: the status carries exactly `state`, `cause`, and `discarded`, the cause carries nothing beyond an optional `code` and a `message`, the `code` is absent for a `ConvexError` that carried none, and a 2138-character refusal reaches a status listener at exactly 512. The `code`-present branch is untested, the naming half is only checked where a cause is actually reported rather than refused wherever one could be named `reason`, `detail`, `error`, or `info`, nothing checks that a `cause` is never persisted, and the settlement channel's cause is checked only for its message — that it is bounded there rests on the producer's `truncate_cause_message` rather than on a lane (see `law:error-code-closed`).",
  },
  {
    id: "lane-error",
    class: "unchecked",
    checks: [],
    reason:
      "Two halves are checked in `tests/unit/gate.ts`. The published `RemoteTick` declaration carries exactly two lane failure summaries, named `pullError` and `pushError` and both optional strings, so a third lane failure or a rename fails; and `RemoteTick::merge` (`crates/remote/src/tick.rs`) keeps the first value each lane saw rather than accumulating it the way every counter beside it does. The `code: message` rendering is unchecked: it is produced in Rust, and no lane can observe a tick failure without a live deployment. The two `pull_error` producers in `crates/remote/src/driver.rs` disagree — one renders the code ahead of the message, one a bare `RemoteError` display that has no code to render — which the law permits only under the reading that a cause carrying no code renders as its message alone, the reading `law:cause-shape` forces by making `code` optional.",
  },
  {
    id: "validation-message",
    class: "oracle",
    checks: [
      "documents.body is required but absent",
      "documents.body must be a string; received a number",
      "Candidate migration generation 7 rejected documents row",
    ],
  },
  {
    id: "desync-disposition",
    class: "oracle",
    checks: [
      "a desync pull diagnostic surfaces its own code as a replication error, not blocked",
      "StorageError::Desync",
    ],
  },
  {
    id: "file-naming",
    class: "lint",
    checks: ["authored file and folder names must be one lowercase word"],
  },
  {
    id: "lane-tiers",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/unit/gate.ts` holds the totality half: every lane `vite/tests.ts` defines is a gate lane `law:gate-lanes` names, a lane `law:quarantined-lanes` names as quarantined, or a `tests/bench/**` benchmark the tiers do not grade, so a lane in no tier at all is a failure rather than a pin. What is unchecked is the half the tiers exist for — nothing verifies that a gate lane is green, that a quarantined lane is runnable and red, or that a green result means what its tier says it is allowed to mean.",
  },
  {
    id: "gate-lanes",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/unit/gate.ts` reads the membership list out of this document and compares it against what actually runs, resolving `vp run ready` through the root `package.json`, the root `vite.config.ts` project list, and the `--project` flags in `scripts/browser.ts` and `scripts/demo.ts`. `ready` runs all eight. CI does not: a `test.fails` pin reports `webkit`, which no workflow names at all. `browser` escapes that pin only because the gated `Package` workflow runs three of its files under `-t` filters; the `CI` workflow itself has no browser job, so under the stricter reading that a filtered file run is not the lane, CI is missing both. A pin documents the violation and refuses none. Nothing checks the tier's own claim that a gate lane is green, and nothing requires a lane added to `ready` to be added here.",
  },
  {
    id: "durability-lanes",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/unit/gate.ts` refuses a `retry` on the demo lane: `vite/demo.ts` is imported and its project definition checked for the key, and `vite/tests.ts`, the root `vite.config.ts`, `scripts/demo.ts`, and the CI workflow are checked for a `retry` setting or a `--retry` flag that would reach it. It also holds that the durability lane is a gate lane. The scope is the five places a retry can reach `demo` today, so one configured elsewhere — a new workflow, a runner default, a second lane promoted to this tier — is unrefused, and nothing checks the tier's substantive claim that the lane asserts a user's characters survived.",
  },
  {
    id: "quarantined-lanes",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/unit/gate.ts` holds both clauses for each lane this document names: `remote` and `metal` are run by neither `ready` nor any workflow, and each carries an entry — `law:remote-quarantine`, `law:metal-quarantine` — saying what is wrong with it. It also refuses the residue: a lane `vite/tests.ts` defines that no tier claims now fails the check instead of being pinned, with the three `tests/bench/**` lanes excluded as benchmarks rather than tests. Nothing checks that a quarantined lane is in fact runnable and red, so an entry can outlive the failure it describes.",
  },
  {
    id: "lane-counts",
    class: "oracle",
    checks: [
      "demo lane sentinel",
      "fails a run whose tests were rewritten to test.todo",
      "fails a run that skipped, filtered, or deleted tests",
    ],
    reason:
      "The sentinel and its own verdict are both pinned. Folding `laneTestCounts` into this registry so the count and the law share one home is deferred; `tests/testkit/lanes.ts` is under concurrent edit.",
  },
  {
    id: "remote-fixture-safety",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/unit/gate.ts` now guards the guard. `tests/testkit/remote.ts` is run against a scripted loopback deployment and must refuse one that cannot answer `contract:read`, one that answers a different sentinel, and one that answers a different contract version, while admitting the exact fixture sentinel and asking for `contract:read` by name. Two structural halves come with it: the remote project's `globalSetup` still names that module, and with no process override the lane never resolves to the URL the repository root `.env.local` carries. Unrefused: an escape hatch the checker does not set, such as an env-var bypass or a swallowed rejection; and the drift between the guard's expected sentinel and the one `tests/fixture/convex/contract.ts` returns, which nothing compares.",
  },
  {
    id: "remote-lane-setup",
    class: "unchecked",
    checks: [],
    reason:
      "A runbook for a quarantined lane. `tests/unit/gate.ts` covers step 3 and the premise of step 1: `resolveDeploymentUrl` prefers a passed environment over the root `.env.local`, `fixtureRemoteUrl` honours a `VITE_CONVEX_URL` passed in the child environment, no module under `tests/` or `scripts/` writes an `.env.local` at all, and the fixture's `convex.config.ts` mounts the component through the package export that resolves into `dist/component`, which is why the build must precede the deploy. The ordering itself is a human step and stays untestable — nothing can observe that `build:ts` ran before the deploy. Step 2 is uncovered: checking that `fixtureAdminKey` reads the fixture directory's own `.env.local` would mean writing that file, which is the lane's safety.",
  },
  {
    id: "remote-quarantine",
    class: "prose",
    checks: [],
    reason: "The standing entry `quarantined-lanes` requires; a finding, not a rule.",
  },
  {
    id: "metal-quarantine",
    class: "prose",
    checks: [],
    reason: "The standing entry `quarantined-lanes` requires; a finding, not a rule.",
  },
  {
    id: "fake-parity",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/unit/gate.ts` demonstrates the divergence this law is written from and refuses a live instance of it. A real `WebSocket` opened against the scripted loopback server refuses `close(1009)` with `InvalidAccessError`, while a stand-in whose `close` takes no argument accepts it — the shape that certified a reserved close code as correct. The scan is no longer a pin: it walks every authored test module and reports one that installs a socket stand-in over the global scope without also opening the scripted loopback server. `tests/unit/recovery.ts` was that module and now runs its two transport connect-lifecycle bodies over both the stand-in and a real socket, so neither can be the more permissive of the two. The check is one interface wide: it knows about socket stand-ins installed into the global scope and nothing else, so a fake store, clock, or fetch is unrefused. It also cannot tell a stand-in that genuinely passes the same file from one that does not — it only asks whether the real thing is exercised in the same module, so a module could run the scripted server for one test and leave a stand-in unaccompanied in another. Two textual exemptions carry a false-negative each: restoring a socket the module saved out of the slot is not read as an installation, and neither is a class whose constructor throws, which is how the devtools trap in `tests/surface/tools.ts` — a socket that refuses every connection rather than admitting one — stays out of the finding; a genuinely permissive stand-in whose first 200 characters happen to contain `throw` would be skipped with it. `defineConformance` is the shape this law describes and has exactly one factory today, the real native store. A second interface is now covered, the compile-time one: `tests/surface/args.ts` reads every `makeFunctionReference` under `tests/` and compares the argument type the reference asserts against the `args` validator of the function it names, because that assertion is a stand-in for the real signature and a more permissive one certifies a call the validator refuses. It refuses both halves of `the assertion must admit no call the validator rejects` — an asserted argument the validator does not declare, which is the `documents:write`/`body` drift that accounted for 18 of the browser lane's 23 failures while the lane sat outside CI, and a required argument the assertion omits or marks optional. Its scope is honest and partial: 44 of the 84 references resolve, and the other 40 are pinned by name rather than skipped, so one it cannot place fails the pin instead of leaving the count. Seven are built from a generated `api` object and carry no target to read. Twenty-two name a module it cannot place: thirteen live on the hosted application deployment, a benchmark deployment, or the deployed remote fixture, none of which is a Convex module directory a Vite project mounts — and two of those, `measure:materializeCost` and `measure:cursorRead` in `tests/bench/harness/compaction.ts`, name a module that exists nowhere in the tree, which nothing refuses; three are synthetic names `tests/server/surface.ts` uses to probe refusal paths; and six are handed to a stand-in runner that never resolves them, the whole of `tests/unit`, so there is no validator to compare against. Eleven resolve to a real declaration but assert no argument type at all, leaving them `any` at the call site, which this rule cannot refuse and no other check covers. The comparison is one level deep — a nested argument object's own fields go unexamined — and it reads argument names and optionality, never validator types, so a `v.string()` asserted as `number` passes.",
  },
  {
    id: "fixture-ids",
    class: "unchecked",
    checks: [],
    reason:
      "`tests/testkit/id.ts` checks each id it mints against the production grammar, and `tests/unit/gate.ts` now pins the half that failed before: five authored modules write a local id out as a string literal instead of minting one — `tests/runtime/placement.ts`, `tests/runtime/runtime.ts`, `tests/server/surface.ts`, `tests/unit/carry.ts`, and `tests/unit/result.ts`. Each is well formed today, which is why nothing noticed. The matcher half is checked only as far as the import, that `tests/testkit/matchers.ts` reads its local-id discriminator from the product's own grammar module. Unrefused: a hand-written hosted id (the scan looks for the local grammar, and no test carries a hosted literal today), an id assembled from parts rather than written whole, and a fixture minted through `createId` imported straight from `src`.",
  },
  {
    id: "real-over-fake",
    class: "prose",
    checks: [],
    reason: "A preference between two admissible designs, not a rule with a violation.",
  },
  {
    id: "layout",
    class: "unchecked",
    checks: [],
    reason:
      "Covered in part by `tests/unit/layout.ts`, which reads the law's own prose for the paths it names and walks the tree against them: every directory named `dist`, `target`, or `.out` is git-ignored and holds no tracked file; every `*OutPath` the bench harness exports resolves under `tests/bench/.out/`; `.fallowrc.json` and `rust-toolchain.toml` each exist exactly once and at the root; every `globalSetup` and `setupFiles` entry in every lane definition is under `tests/testkit/`, as is the only `WebSocketServer`; every project a `projects:` array assembles is defined under `packages/embedded/vite/`, nothing outside declares one, and the root `vite.config.ts` holds imports plus one `defineConfig` and nothing else. The harness-placement half is now refused rather than pinned: `tests/bench/harness.ts` moved inside the directory as `tests/bench/harness/fixture.ts`, `auditFacePair` in `scripts/style.ts` walks `tests/` as well as `src/` so the module-beside-same-named-directory pairing is refused where it occurred, and `law:layout — harness code lives in a harness directory the law names` is an ordinary test. One `test.fails` pin still carries a violation, and a pin documents one the way an entry here does — it refuses none. `law:layout — a module that reads a benchmark option is harness code` names six: `config/bench.ts`, which calls itself the single source of every benchmark default and resolves 26 `EMBEDDED_*` knobs from the repository root; the lane definitions `vite/browser.ts` and `vite/metal.ts`, which read their own inline instead of taking them from `browserBench`/`metalBench`; and the bench entrypoints `tests/bench/{scale,compaction,causal}.ts`. Four holes remain. Only the option/env reader of the law's three kinds of harness code is identified mechanically, by the shape of an `EMBEDDED_*` read, so a Playwright page installer or a bench orchestrator moved out of `tests/browser/harness/` goes unnoticed. Bench artifacts are checked at the exported path constants only, so a module that computes an output path inline, or resolves an `EMBEDDED_*_OUT` override against the process working directory, can still land a file at the package root. Nothing checks that runner setup is *shared across lanes* rather than merely placed in `tests/testkit/`, and the id fixture half is covered only through `law:fixture-ids`' own pin. And `packages/embedded/vite.config.ts` and the demo application's `demos/browser/vite/vite.config.ts` are not held to the imports-plus-one-assembly shape; only the root config is read.",
  },
];
