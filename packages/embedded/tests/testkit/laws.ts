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
 * that covers only part of a law does not raise the class: the entry stays `unchecked`, names that
 * checker under `covers`, and states in `uncovered` what it leaves unrefused. So `unchecked` with
 * an empty `covers` is the work queue — a law nothing refuses at all — while `unchecked` beside a
 * `covers` list is a law whose whole remaining hole is its `uncovered` line and nothing more.
 * `prod` means production code raises on the violation. `oracle` means a gate-lane test asserts the
 * law against real behaviour. `surface` means the `surface` lane pins it. `lint` means a static
 * audit refuses it. `property` means a randomized test explores it. `prose` means the statement is
 * definitional, advisory, or a rule about editing this document, so there is nothing mechanical to
 * check; those entries exist so the completeness check can be total.
 *
 * `checks` and `covers` are literal tags that must each occur at least once under `src`, `tests`,
 * `scripts`, or `crates` — a production symbol, the text a refusal emits, a test title, or a
 * `law:<id>` marker comment placed at an enforcement site. This file is excluded from that search,
 * so an entry can never satisfy itself. A `test.fails` pin belongs in neither list: it documents a
 * violation and refuses none, so it is part of the residue `uncovered` names. An `unchecked` entry
 * with no `covers`, and every `prose` entry, carries no tags and must carry a `reason`.
 *
 * This module deliberately imports nothing, so the plain-Node style script and the Vite-resolved
 * test graph can both read it.
 *
 * @internal
 */

/**
 * `reference` names a law the manifest-hashed CRDT corpus executes in independent TypeScript and
 * Rust subjects. It is deliberately not `oracle`: no gate lane runs those subjects, and
 * `law:crdt-native-component-corpus` forbids reporting a green reference subject as satisfying a
 * deployment gate. It exists so such a law stops reading as `unchecked`, which understates it as
 * badly as `oracle` would overstate it.
 *
 * It has no members yet, and the reason is worth stating rather than leaving a reader to wonder
 * whether the slot was forgotten. A class is the strongest checker that refuses *every* violation,
 * and every CRDT law's residue today still includes that no production subject refuses it — the
 * corpus is a reference contract and the kernel it describes is unbuilt. The first law whose whole
 * remaining hole is "no gate lane runs this" earns the class; until then these entries are
 * correctly `unchecked` beside a `covers` list or a reason.
 */
type LawClass =
  | "prod"
  | "oracle"
  | "reference"
  | "property"
  | "lint"
  | "surface"
  | "unchecked"
  | "prose";

interface Law {
  /** The `law:<id>` anchor this entry answers to, as written in `AGENTS.md`. */
  readonly id: string;
  readonly class: LawClass;
  readonly checks: readonly string[];
  /** Checkers that refuse part of an `unchecked` law; each tag resolves exactly as a `checks` tag does. */
  readonly covers?: readonly string[];
  /** Required beside `covers`: the part of the law those checkers leave unrefused. */
  readonly uncovered?: string;
  /** Required when nothing refuses any part of the law: what is missing, and why nothing holds it. */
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
    covers: [
      "law:entity-verbs — each public entity namespace reads one entity as get and many as list",
      "law:entity-verbs — no public entity operation names a create with a retired synonym",
    ],
    uncovered:
      "The approved-verb rule itself is pinned, not refused. The style audit bans only a subset of the retired spellings on exported symbols, no check knows which exports are public entity operations, and no public `update` exists to exercise the `patch` payload rule.",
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
    covers: [
      "law:storage-verbs — no storage method uses a spelling the table absorbs",
      "law:storage-verbs — the remote wire transfer is spelled push and pull",
    ],
    uncovered:
      "Only the TypeScript half of the boundary is read: the Rust stores and the napi/wasm bindings are compared with neither the table nor their TS twins. Seven approved-verb violations are pinned rather than refused, and the style audit bans only a subset of the absorbed spellings.",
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
    covers: [
      "law:ffi-flattening — every binding method is spelled in the flattened form",
      "law:ffi-flattening — the Rust source declares the snake_case twin of every binding method",
      "law:ffi-flattening — every storage method flattens to its binding spelling",
    ],
    uncovered:
      "The second sentence is undecidable from the published surface: no artifact records which primitive a public operation calls, so mechanical inheritance cannot be detected. The wasm binding and the Rust items outside `crates/node/src/lib.rs` are enumerated nowhere.",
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
    covers: [
      "law:noun-rev — no public namespace is named history, branch, or ref",
      "law:noun-rev — a public revision identity field is spelled revId",
    ],
    uncovered:
      "The check takes the narrow reading, so the full word on a public type name or data field — `EmbeddedRetainedRevision`, `SettlementBase.revisions`, `revisionCheckpoints` — is refused by nothing. Namespaces outside the component surface and `ctx.db` go unscanned.",
  },
  { id: "noun-doc", class: "prose", checks: [], reason: "A noun definition and its rationale." },
  {
    id: "doc-field",
    class: "unchecked",
    checks: [],
    covers: ["law:doc-field — the four named spellings are published together"],
    uncovered:
      "The surface pin reads names and shapes, not meanings: a `docField` that minted no capability, a `ctx.db.doc.apply` that imported nothing durably, and a `client.doc` returning a handle bound to nothing would each satisfy it.",
  },
  {
    id: "doc-handle-nouns",
    class: "unchecked",
    checks: [],
    covers: [
      "law:doc-handle-nouns — the handle's nouns are doc and value and its statuses name the three",
    ],
    uncovered:
      "Both halves are read with `arrayContaining`, so the list is pinned as a floor rather than as the set and a fifth handle noun or a fourth status is refused by nothing. That `doc` is the caller's own document and `value` the materialized projection is unread.",
  },
  {
    id: "doc-engine-exposure",
    class: "unchecked",
    checks: [],
    reason:
      "The published surface no longer names any engine package: `src` depends only on `CollaborativeDocument`, the six members the runtime actually calls. What stays unread is the behavioural forcing clause — that Embedded never constructs the document, and that the handle and an editor binding are one runtime instance — which no lane observes.",
  },
  {
    id: "doc-engine-token",
    class: "unchecked",
    checks: [],
    covers: ["keeps replication cursors out of public CRDT metadata"],
    uncovered:
      "One read is pinned, the component's CRDT metadata translating a durable `loro` to `doc`. The four component columns, the local SQLite value, and the push-wire discriminator are compared with nothing, and no check refuses migrating the token where the law requires translating it.",
  },
  {
    id: "doc-crdt-naming",
    class: "unchecked",
    checks: [],
    covers: ["law:doc-crdt-naming — nothing the handle publishes is named crdt"],
    uncovered:
      "Only the members of four handle types and `DocFieldCapability` are read. The spellings the prohibition is mostly about — `e.doc`, `docField`, `ctx.db.doc.apply`, `client.doc` — are never checked for a `crdt` prefix, and no other public type is scanned.",
  },
  {
    id: "doc-empty-value",
    class: "unchecked",
    checks: [],
    covers: [
      "law:doc-empty-value — a new required CRDT field opens and every existing row reads the empty document",
      "reads a required CRDT field with no causal state as empty and takes its first edit",
    ],
    uncovered:
      "Two of the four kinds reach a real read path: `text` as an empty string and `loro` as an empty object. Nothing exercises a required `count` or `set` field holding no causal state. A third cover named the wasm compactor agreeing on the same empty field; it went with that artifact, and component and client now read through one kernel.",
  },
  {
    id: "doc-optional-absent",
    class: "unchecked",
    checks: [],
    covers: ["initializes a new optional CRDT field through an ordinary migration mutation"],
    uncovered:
      "Absence is load-bearing in that test's handler rather than asserted, and only for an optional `e.text()` read through a replicated query. No check reads an optional `e.doc` field, and nothing refuses an optional field filled with the empty value on another read path.",
  },
  {
    id: "doc-empty-projection",
    class: "prod",
    checks: [
      "declares a projection an empty document does not satisfy",
      "law:doc-empty-projection — the empty-document guard agrees with the reader that would reject the row",
    ],
    reason:
      "`assertEmptyDocument` raises where the field is declared, so no schema carrying such a projection can be analyzed. The guard reimplements the runtime validator's question because the schema zone cannot import it; `tests/unit/placement.ts` pins the two readings against each other so they cannot drift.",
  },
  {
    id: "doc-no-storage-id",
    class: "prod",
    checks: ["refuses a storage id inside a collaborative field, where nothing would count it"],
    reason:
      "`assertNoStorageId` raises where the field is declared, so no schema can carry a reference the counter cannot see. The check refuses the `doc` projection and the `set` member — the only two kinds whose value can hold an id — and pins the plain field beside them against `storageIdPaths`, so the guard cannot drift into refusing the one shape that works.",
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
    covers: [
      "law:namespace-grammar — every public namespace segment is one singular lowercase noun",
      "law:namespace-grammar — no public operation nests past noun.noun.verb",
    ],
    uncovered:
      "The one-verb-leaf and no-namespace-for-one-method clauses are pinned rather than refused. Unread: the `replicated`/`remote` builder namespaces, `LocalMutationCtx.db`, and whether a nested namespace is a true sub-resource. The singular rule runs as a spelling proxy.",
  },
  {
    id: "maintenance-vocabulary",
    class: "unchecked",
    checks: [],
    covers: ["law:maintenance-vocabulary — every canonical maintenance operation is published"],
    uncovered:
      "That the maintenance namespaces publish nothing else is pinned rather than refused: `rev.createReplay` and `rev.retain` are registered nowhere, and this document names no namespace for the driver plane they belong to. Nothing detects a maintenance operation placed elsewhere.",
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
      "Nothing refuses a `blocker` namespace or a public read of a checkpoint or payload; the prohibition is honoured only by review. `protocol.checkpointRead` is exactly such a read and no pin names it. Enumerating a blocking revision through `rev.list` needs the hosted component, which no gate lane can drive without a deployment.",
  },
  {
    id: "no-removal-policy",
    class: "unchecked",
    checks: [],
    covers: [
      "law:no-removal-policy — no write count or byte threshold removes a stored causal effect",
      "law:no-removal-policy — the authored text is whole after the same load",
    ],
    uncovered:
      "The device check is write- and open-driven, so a sweep on a long clock passes it, and the hosted half is untouched: no gate lane can call `crdt.remove`, `rev.remove`, or `rev.restore`. The `retain` and `restore` halves of the clause are exercised by nothing at all.",
  },
  {
    id: "removal-explicit-call",
    class: "unchecked",
    checks: [],
    reason:
      "No gate lane can call `crdt.remove`, `rev.restore`, or `rev.remove`, so nothing observes what starts one. A start with no application call behind it would be caught by review alone.",
  },
  {
    id: "maintenance-no-scheduler",
    class: "unchecked",
    checks: [],
    covers: [
      "law:no-removal-policy — a runtime the application never scheduled against schedules nothing",
    ],
    uncovered:
      "Nothing bans `ctx.scheduler` in the component's maintenance modules, the one clause a static check could hold. The covering check watches a device runtime, which is not where the hosted maintenance functions run.",
  },
  {
    id: "threshold-maintenance",
    class: "unchecked",
    checks: [],
    reason:
      "A rule about what may be added. Nothing enumerates the triggers that can start maintenance, so a new threshold-driven path is invisible to a checker until someone names it.",
  },
  {
    id: "causal-gc-private",
    class: "unchecked",
    checks: [],
    covers: ["exports its exact declaration surface"],
    uncovered:
      "The pin holds the package's own export lists, so a collector reachable through a mounted component function or a `ctx` namespace the pin does not enumerate never reaches it. Nothing recognizes causal collection by shape, only by the name it is exported under.",
  },
  {
    id: "compaction-internal",
    class: "unchecked",
    checks: [],
    covers: [
      "law:compaction-internal — a runtime that never pushes writes no checkpoint",
      "exposes no compaction entry point to applications",
    ],
    uncovered:
      "The bound on what the fold may touch once a push does run — reads only what the push read, writes only that field's checkpoint, never outside an application-called mutation — needs the component push, which no gate lane can drive.",
  },
  {
    id: "fold-single-removal",
    class: "unchecked",
    checks: [],
    reason:
      "Vague as written, and the code and the prose disagree. `checkpointRemove` refuses outright when a retained revision references the checkpoint, but when only the blob is shared it still deletes the checkpoint row and merely spares the blob — so `skip that removal` means two different things on the two branches. Sharpen the prose before writing a check. The removal is a step of the hosted push fold, and a device that never pushes never reaches it, so no gate lane can observe either branch.",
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
    id: "schema-transition-outcomes",
    class: "unchecked",
    checks: [],
    reason:
      "A totality claim over the three transitions the bullets below register. Nothing enumerates the transitions a schema change can make, so a fourth one arriving with no registered outcome is invisible; the `setup` bullet sitting in the same list is not one of the three and blurs the count further.",
  },
  {
    id: "seeded-conversion",
    class: "unchecked",
    checks: [],
    covers: [
      "law:seeded-conversion — migration carries the row's stored plain value through the conversion",
      "law:seeded-conversion — two devices seed the same value byte-identically",
    ],
    uncovered:
      "Byte-identity is exercised on the declared-field path only, so nothing checks that a value carried through a conversion is seeded under `SEED_PEER` rather than under a device peer. The sentence about a row rebuilt from an after-image needs the hosted revision path.",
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
    id: "kind-change-message",
    class: "unchecked",
    checks: [],
    covers: ["a_crdt_kind_change_refuses_the_candidate_copy_and_preserves_the_active_store"],
    uncovered:
      "The assertion is a cargo test no gate lane runs, over one fixture: it reads the message for `issues.body`, `row-1`, `text`, `loro`, and its own generation, so a message hardcoding any of those would pass. Nothing reads the message against this law's own list.",
  },
  {
    id: "kind-change-migration",
    class: "unchecked",
    checks: [],
    reason:
      "Nothing runs the route end to end, and nothing holds the refusal's own text to it: `candidate_crdt_kind_assert` still tells the reader to carry the value across in `setup`, which this law and `law:setup-device-only` both forbid. The two laws the route composes are enforced separately; their composition into a migration an application can complete is not.",
  },
  {
    id: "kind-change-free",
    class: "unchecked",
    checks: [],
    reason:
      "No check declares a CRDT field, leaves it without causal state, and changes its kind. `candidate_crdt_kind_assert` reaches no manifest for such a field, so the freedom is a consequence of where the assert is called rather than a decision anything reports. The nearest test, a plain field becoming a CRDT field, belongs to `law:seeded-conversion`.",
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
    covers: [
      "law:dropped-field-dormant — a schema that stops declaring the field opens the store rather than refusing",
      "law:dropped-field-dormant — the field's causal state stays durable through the generation that dropped it",
      "law:dropped-field-dormant — a later release that declares the same field and kind again reclaims it",
      "law:dropped-field-dormant — a field demoted to a plain field is reclaimed when it is declared again",
      "reports a causal read of an undeclared CRDT field as stale without reading effects",
    ],
    uncovered:
      "Reclaim is exercised for `e.text()` only and across one intervening generation, so a field dormant through several releases or declared again at another kind is unchecked. The Rust twin asserts only the manifest and effects, and CI runs neither it nor its target.",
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
    covers: [
      "law:facade-arguments — every component function's argument list is one object",
      "law:facade-arguments — a discriminated-union argument is named request and nothing else",
    ],
    uncovered:
      "The five positional CRDT field writers on the public mutation ctx are pinned rather than refused. Nothing checks a facade of the `(ctx, args)` form, of which the published surface has none, and the `input` / `opts` spellings are unrefused because no argument uses them.",
  },
  {
    id: "id-argument-names",
    class: "unchecked",
    checks: [],
    covers: [
      "law:id-argument-names — a revision operation naming one revision takes the whole tuple",
      "law:id-argument-names — a component CRDT field operation takes { table, rowId, field }",
      "law:id-argument-names — a destructive CRDT transition compares an expected epoch",
    ],
    uncovered:
      "That every CRDT field operation names the row identity `rowId` is pinned rather than refused: the `ctx.db` writers name it `id`. Nothing checks `id` / `ids` / `<entity>Id` on the client surface.",
  },
  {
    id: "list-filters",
    class: "unchecked",
    checks: [],
    covers: [
      "law:list-filters — a public list takes its filters under one optional where",
      "law:list-filters — no argument spells an ordering anything but orderBy or order",
    ],
    uncovered:
      "Nothing declares `orderBy` yet, so the positive half of the sorting rule is unexercised, and a `list` reached other than through the component surface is uninspected.",
  },
  {
    id: "pagination-shape",
    class: "unchecked",
    checks: [],
    covers: [
      "law:pagination-shape — a list declaring paginationOpts returns exactly the page triple",
    ],
    uncovered:
      "Both totality halves are pinned rather than refused: `protocol.causalRead` and `protocol.checkpointRead` resume from a bare `cursor` and return more than the page triple. A batched removal returning `{ deleted, isDone }` is read as outside the law, and that reading is unchecked.",
  },
  {
    id: "get-list-shape",
    class: "unchecked",
    checks: [],
    covers: [
      "law:get-list-shape — a single get returns the entity or null",
      "law:get-list-shape — a list that returns no array paginates",
    ],
    uncovered:
      "`a naturally bounded list` names no bound, so nothing can decide whether a given `list` was entitled to return an array instead; the clause is reached by no check. Sharpen the prose before one can cover it.",
  },
  {
    id: "maintenance-composability",
    class: "unchecked",
    checks: [],
    reason:
      "Vague as written: `independently revalidate advisory reads` and `directly composable with crons/Workpool/CLI/retries` name no observable either a test or a static check could hold. Sharpen the prose before writing a check. The one clause that is sharp, that the commands are idempotent, is checkable — a second `rev.remove` or `crdt.remove` of the same target must settle rather than raise — but only against the component, which no gate lane can call without a deployment.",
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
    covers: [
      "law:id-currency — a replicated read publishes no id in the hosted grammar",
      "law:id-currency — a local id resolves at a v.id argument with no id mapping present",
      "law:id-no-widening — a generated tree's ids are translated at the read seam or refused, never published hosted",
    ],
    uncovered:
      "The symmetric half is unexercised: nothing checks that a `remote.*` function never hands the application a local id. And a value under `v.any()` may carry ids no validator describes, so no validator-driven walk holds the statement there.",
  },
  {
    id: "id-seams",
    class: "unchecked",
    checks: [],
    covers: [
      "law:id-seams — the walk classifies every validator kind convex/values can produce",
      "law:id-seams — a kind the walk does not classify is a fault, not an empty result",
      "law:id-seams — the walk names every id position a generated tree declares and no other",
    ],
    uncovered:
      "`v.any()` is terminal by construction and a value under it may hold ids no validator describes, so the seams are total for the values a validator *describes*, which is narrower than the law. The demo's projection validator is `v.record(v.string(), v.any())`, so the limit is live.",
  },
  {
    id: "id-seam-reads",
    class: "unchecked",
    checks: [],
    covers: [
      "law:id-seam-reads — a spliced address publishes the referenced row's local id",
      "law:id-seam-reads — a projection the server could not match whole publishes a local _id",
      "law:id-seam-reads — a v.id position the returns validator declares is published local",
      "law:id-seam-reads — an address with no local twin leaves the local compute to answer",
      "law:id-seam-reads — a row-shaped inline id with no local twin leaves the local compute to answer",
      "law:id-seam-reads — an id the seam cannot attribute to a row refuses the entry without claiming a desync",
      "law:id-seam-reads — a `v.id` naming a non-replicated table publishes verbatim",
      "law:id-seam-reads — a `v.id` naming a non-replicated table is served, not reported as a desync",
      "law:id-seam-reads — a declared `v.id` the page never shipped is refused without a desync claim",
      "law:id-seam-reads — an inline id the page shipped with no local twin is reported as a desync",
    ],
    uncovered:
      "The law reads a missing twin as one fault; the seam splits it on page membership, and nothing holds that reading against the prose. An id the page never shipped refuses silently, so such a query is a permanent cache miss nothing reports. `v.any()` hides id positions from every clause.",
  },
  {
    id: "id-seam-arguments",
    class: "unchecked",
    checks: [],
    covers: [
      "law:id-seam-arguments — a disclosed hosted id at a v.id argument is substituted before a mutation runs",
      "law:id-seam-arguments — a disclosed hosted id under a v.record is substituted before a mutation runs",
      "law:id-seam-arguments — a disclosed hosted id nested under a v.record is substituted before a mutation runs",
    ],
    uncovered:
      "An undisclosed hosted id at a `v.object`-position `v.id` argument is covered by nothing; the `v.record` case passes on plain `v.id` type validation rather than on disclosure admission. The query clause's `runs foreign` half is unheld: such a query is answered with an error.",
  },
  {
    id: "id-seam-results",
    class: "unchecked",
    checks: [],
    reason:
      "The law's own claim is exercised nowhere: no test drives a mutation result out as hosted and back as local through a replay. `tests/runtime/seam.ts` holds only that a result id under a `v.record` normalizes exactly as its `v.object` twin does, which compares two spellings of one walk rather than the law, so the `v.object` path serves as that comparison's base and is itself unchecked.",
  },
  {
    id: "id-no-widening",
    class: "unchecked",
    checks: [],
    covers: [
      "law:id-no-widening — an id a replicated read published can be written back at a v.id argument",
      "law:id-no-widening — an unmapped id at a declared v.id is not published hosted",
      "law:id-no-widening — a generated tree's ids are translated at the read seam or refused, never published hosted",
      "law:id-no-widening — a cache-served docField capability publishes the row's local id",
      "an id the seam cannot attribute to a row is refused rather than published",
      "law:id-seam-reads — a `v.id` naming a non-replicated table publishes verbatim",
    ],
    uncovered:
      "One of the three prohibitions, and only where something declares an id: a validator, a capability's own table, or `_id` itself. A hosted id at any other key crosses verbatim under `v.any()`, and one at a `v.id` naming a non-replicated table crosses by design. Nothing detects a widened `v.id()` or a dropped row.",
  },
  {
    id: "pull-acceptance",
    class: "unchecked",
    checks: [],
    covers: ["a_converged_field_costs_no_round_trip_on_a_fresh_driver"],
    uncovered:
      "Only the CRDT half; the row path's read of the store's projection for each changed row has no equivalent pin. No gate lane reaches either decision through the client, because both are taken upstream of `consumeRemoteTick` and the enforcement site is Rust.",
  },
  {
    id: "pull-commit",
    class: "prod",
    checks: ["remote_page_disclosure_verify_unlocked", "local_id_for_server_unlocked"],
  },
  {
    id: "pull-desync-recovery",
    class: "unchecked",
    checks: [],
    covers: ["recover_remote_page_desync", "desync_reprocessing"],
    uncovered:
      "Only the driver's page path. The read path reaches the same `EMBEDDED_DESYNC` through `gateDesyncReport`, which withholds a first failure but never drops pull acceptance, re-stages the result, or triggers the page write a missing twin needs. Nothing refuses a failure recovered by nothing presenting as this law's first-violation recovery.",
  },
  {
    id: "connection-lifecycles",
    class: "unchecked",
    checks: [],
    covers: [
      "law:connection-lifecycles — each lifecycle declares exactly the statuses the law names",
      "law:connection-lifecycles — no remote actor status is published outside the replication lifecycle",
      "law:connection-lifecycles — a replication transition leaves the local lifecycle alone",
    ],
    uncovered:
      "Membership is enforced by the compiler, so a status added to a union and to the restated list in one change still passes. The `local` lifecycle is exercised only at `idle`, `failed`, and `closed`.",
  },
  {
    id: "blocked-vs-error",
    class: "unchecked",
    checks: [],
    covers: [
      "law:blocked-vs-error — a store that cannot open fails the local lifecycle",
      "law:blocked-vs-error — replication that never ran behind a local fault is blocked",
      "law:blocked-vs-error — a replication fault while the runtime is usable is error, never blocked",
      "law:blocked-vs-error — a configured remote whose prebuilt runtime never opened is blocked",
    ],
    uncovered:
      "Three instances rather than the rule: nothing prevents another local fault from being reported as `error` or another replication fault as `blocked`. The prose is unsettled for the case that matters most, a local runtime that dies after replication came online.",
  },
  {
    id: "devtools-tabs",
    class: "unchecked",
    checks: [],
    covers: [
      "law:devtools-tabs — the published view union is exactly the seven documented tabs",
      "law:devtools-tabs — the snapshot carries a section named for every documented tab",
      "law:devtools-tabs — neither the crdt nor the replication tab issues a network round trip",
      "law:devtools-tabs — the crdt tab names detached and compaction unavailable",
    ],
    uncovered:
      "The tab list the panel's own UI holds is compared with nothing — the lane is Node and mounting the panel needs a DOM — so `src/devtools/core/types.ts` and `src/devtools/ui/tabs/index.ts` can drift apart. What `replication` renders is unshown: a deployment-free client emits no remote stream.",
  },
  {
    id: "devtools-sink",
    class: "unchecked",
    checks: [],
    covers: [
      "law:devtools-sink — a collector that refuses every batch is dropped after one attempt",
      "law:devtools-sink — a client operation the sink cannot forward still settles",
    ],
    uncovered:
      "That forwarding raises nothing into the application is pinned, not refused: the unguarded flush turns a `v.int64()` value or a throwing `fetch` into an uncaught error, once per batch, forever. Uncovered too: the browser path, the `sink` option, and a collector that hangs.",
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
    covers: [
      "law:error-code-closed — distinct rejections reach the application under one closed code, each carrying its own cause",
      "law:error-code-closed — a replication failure's code is a registered closed disposition",
      "registers every stable contract code with a meaning",
      "derives every connection code from the registry",
    ],
    uncovered:
      "The connection codes are tied back to the registry, but the settlement codes on `EmbeddedMutationSettlement` are not: they can gain a member no registry names and only a path a test drives would notice. Nothing holds that a Rust-side producer's code is one the registry knows.",
  },
  {
    id: "cause-shape",
    class: "unchecked",
    checks: [],
    covers: [
      "law:cause-shape — a refusal reaches the handle under the registered name and no other",
      "law:cause-shape — a cause carries nothing beyond an optional code and a message",
      "law:cause-shape — a reported cause's message is truncated to 512 characters",
    ],
    uncovered:
      "The `code`-present branch is untested; the naming half is checked where a cause is reported, not wherever one could be named `reason`, `detail`, `error`, or `info`; nothing checks that a cause is never persisted; and the settlement channel's cause is checked only for its message.",
  },
  {
    id: "lane-error",
    class: "unchecked",
    checks: [],
    covers: [
      "law:lane-error — the tick reports one failure summary per lane, named `<lane>Error`",
      "law:lane-error — merging ticks keeps the first failure each lane saw",
      "a_repeat_page_commit_violation_becomes_the_embedded_desync_failure_state",
      "a_permanent_storage_pull_failure_reports_the_stores_own_code",
      "a_permanent_pull_function_failure_settles_under_the_replication_residual",
      "a_narrower_storage_code_wins_over_the_replication_residual",
    ],
    uncovered:
      "Both `pull_error` producers now render through `RemoteError::describe`, so the narrower storage code reaches the device and the residual is only used where no narrower code exists. What stays unpinned: no TypeScript lane can observe either producer without a live deployment, and nothing refuses a third producer that formats `pull_error` by hand.",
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
    id: "error-code-registry",
    class: "unchecked",
    checks: [],
    covers: [
      "registers every stable contract code with a meaning",
      "constructs every thrown code, including the Rust-originated storage path",
      "derives every connection code from the registry",
      "closes both connection lifecycles on their two residual dispositions",
      "a desync pull diagnostic surfaces its own code as a replication error, not blocked",
    ],
    uncovered:
      "The registry is still compared against a code list the same test file writes down, so a code the product can raise but neither names is missed by both. Narrower-wins is pinned only for `EMBEDDED_DESYNC` on the pull lane, and nothing refuses a producer that reports a residual where a narrower code exists.",
  },
  {
    id: "desync-disposition",
    class: "unchecked",
    checks: [],
    covers: [
      "a desync pull diagnostic surfaces its own code as a replication error, not blocked",
      "StorageError::Desync",
      "law:id-seam-reads — a declared `v.id` the page never shipped is refused without a desync claim",
      "law:id-seam-reads — a `v.id` naming a non-replicated table is served, not reported as a desync",
    ],
    uncovered:
      'That the code arrives as `pullError` on the tick, rather than only as `replication: "error"` however it got there, is unpinned. Nothing refuses a future connection status spelled `desync`, which is the collapse the law names.',
  },
  {
    id: "desync-message",
    class: "unchecked",
    checks: [],
    covers: [
      "a projected page names the table, the id, and the position it could not resolve",
      "law:desync-disposition — a declared projected id with no local twin names its table",
      "law:desync-message — a bare `_id` the page shipped names its table from membership",
      "a projected id under no `returns` takes its table from the page membership",
    ],
    uncovered:
      "The read path now names a table for every id it reports, because only a shipped id is reported and membership names it — but by example, not by refusal: nothing rejects a future report that omits the table, and no check compares the read path's wording against the Rust page-commit rejection the law names.",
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
    covers: ["law:quarantined-lanes — a lane `ready` and CI do not run is a named quarantine"],
    uncovered:
      "Only the totality half, that every lane some config defines is claimed by a tier. Nothing verifies that a gate lane is green, that a quarantined lane is runnable and red, or that a green result means what its tier says it is allowed to mean.",
  },
  {
    id: "gate-lanes",
    class: "unchecked",
    checks: [],
    covers: [
      "law:gate-lanes — `vp run ready` runs every gate lane",
      "law:gate-lanes — CI runs every gate lane",
    ],
    uncovered:
      "Membership only, and in the weakest reading: a lane counts as run by CI when any workflow names it, however narrowly. Nothing checks the tier's claim that a gate lane is green — `browser` and `webkit` are both red today, and their job is `continue-on-error` — or requires a lane added to `ready` to be added to the law.",
  },
  {
    id: "gate-lane-browsers",
    class: "unchecked",
    checks: [],
    covers: ["law:gate-lane-browsers — every browser a gate lane drives is installed"],
    uncovered:
      "Only that each browser is installed somewhere in CI and by `scripts/setup.ts`, not by the workflow that runs the lane: the audit reads install commands, never which job holds the lane beside them. Nothing checks the law's other half, that a lane whose browser is missing reports nothing rather than red.",
  },
  {
    id: "durability-lanes",
    class: "unchecked",
    checks: [],
    covers: [
      "law:durability-lanes — a durability lane is a gate lane",
      "law:durability-lanes — nothing gives the demo lane a retry",
    ],
    uncovered:
      "The retry scan covers the five places a retry can reach `demo` today, so one configured in a new workflow, a runner default, or a second lane promoted to this tier is unrefused. Nothing checks the tier's claim that the lane asserts a user's characters survived.",
  },
  {
    id: "quarantined-lanes",
    class: "unchecked",
    checks: [],
    covers: [
      "law:quarantined-lanes — a quarantined lane is in neither `ready` nor CI",
      "law:quarantined-lanes — a quarantined lane carries an entry naming what is wrong",
      "law:quarantined-lanes — a lane `ready` and CI do not run is a named quarantine",
    ],
    uncovered:
      "Nothing checks that a quarantined lane is in fact runnable and red, so an entry can outlive the failure it describes.",
  },
  {
    id: "lane-counts",
    class: "unchecked",
    checks: [],
    covers: [
      "demo lane sentinel",
      "fails a run whose tests were rewritten to test.todo",
      "fails a run that skipped, filtered, or deleted tests",
      "counts a lane that wrote no report as a lane that ran nothing",
    ],
    uncovered:
      "Nothing refuses a lane script that stops at its first failing lane: `scripts/browser.ts` runs both of the lanes it names, but no check would notice a third added after an early exit. Nothing compares a count against the tests a lane holds either, so a number lowered to match a shrunken lane passes.",
  },
  {
    id: "remote-fixture-safety",
    class: "unchecked",
    checks: [],
    covers: [
      "law:remote-fixture-safety — the guard is what the remote lane runs before its tests",
      "law:remote-fixture-safety — a deployment with no fixture contract is refused",
      "law:remote-fixture-safety — the fixture sentinel, asked for by name, is admitted",
      "law:remote-fixture-safety — with no override the lane never resolves the application deployment",
    ],
    uncovered:
      "An escape hatch the checker does not set — an env-var bypass, a swallowed rejection — is unrefused, and nothing compares the guard's expected sentinel against the one `tests/fixture/convex/contract.ts` returns.",
  },
  {
    id: "remote-fixture-build",
    class: "unchecked",
    checks: [],
    covers: ["law:remote-lane-setup — the fixture mounts the component from `dist/component`"],
    uncovered:
      "Only the mount path the step protects is held; the ordering is a human step nothing can observe, so a stale `dist` still deploys. The covering tag is titled under the law this one was split from, and lives in a file this change does not own.",
  },
  {
    id: "remote-fixture-key",
    class: "unchecked",
    checks: [],
    reason:
      "Checking that `fixtureAdminKey` reads the fixture directory's own `.env.local` would mean writing that file, which is the lane's safety, so nothing holds either half of the step.",
  },
  {
    id: "remote-lane-setup",
    class: "unchecked",
    checks: [],
    covers: [
      "law:remote-lane-setup — a passed deployment URL wins over the root `.env.local`",
      "law:remote-lane-setup — nothing under tests or scripts writes an `.env.local`",
    ],
    uncovered:
      "That the child environment is where the URL is passed from is unheld: the precedence check reads the resolver directly, so a lane that never sets the variable at all fails nothing.",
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
    covers: [
      "law:fake-parity — a permissive stand-in admits what the real socket refuses",
      "law:fake-parity — a module that installs a socket stand-in also runs the real socket",
      "law:fake-parity — no reference asserts an argument the validator does not declare",
      "law:fake-parity — every argument a validator requires is asserted as required",
    ],
    uncovered:
      "Two interfaces wide — socket stand-ins installed over the global scope, and the argument type a `makeFunctionReference` asserts — so a fake store, clock, or fetch is unrefused. Within each it asks only whether the real thing runs in the same module, and compares argument names one level deep, never validator types.",
  },
  {
    id: "fixture-ids",
    class: "unchecked",
    checks: [],
    covers: ["law:fixture-ids — the matchers read the product's own id grammar"],
    uncovered:
      "That `tests/testkit/id.ts` is the only place tests mint ids is pinned rather than refused: five modules write a local id out as a literal. Unrefused: a hand-written hosted id, an id assembled from parts, and a fixture minted through `createId` imported straight from `src`.",
  },
  {
    id: "real-over-fake",
    class: "prose",
    checks: [],
    reason: "A preference between two admissible designs, not a rule with a violation.",
  },
  {
    id: "scratch-paths",
    class: "unchecked",
    checks: [],
    covers: [
      "law:scratch-paths — every generated and scratch path is outside source control",
      "law:scratch-paths — no generated or scratch path holds a tracked file",
      "law:scratch-paths — every bench artifact lands under `tests/bench/.out/`",
    ],
    uncovered:
      "Bench artifacts are held at the exported `*OutPath` constants only, so a path assembled anywhere else is unrefused. That build output lands in `dist/` and `target/` is checked nowhere: the walk concludes from the name a directory carries, never from what wrote into it.",
  },
  {
    id: "root-config",
    class: "oracle",
    checks: ["law:root-config — each root tool config is one file, and it is at the root"],
  },
  {
    id: "harness-placement",
    class: "unchecked",
    checks: [],
    covers: ["law:harness-placement — harness code lives in a harness directory the law names"],
    uncovered:
      "Harness code is recognized by the name a path carries, not by what the module does, so only a second directory named `harness` is refused. Playwright page installers and bench orchestrators are enumerated nowhere, and the one kind that is — an option/env reader — is pinned rather than refused.",
  },
  {
    id: "testkit-placement",
    class: "unchecked",
    checks: [],
    covers: [
      "law:testkit-placement — every lane's globalSetup and setupFiles module lives in `tests/testkit/`",
      "law:testkit-placement — the scripted socket server lives in `tests/testkit/`",
    ],
    uncovered:
      "Id fixtures are identified nowhere, so one placed outside `tests/testkit/` is unrefused. Nothing holds that what sits there is shared across lanes rather than merely placed there, which is the clause separating runner-facing setup from a single lane's own module.",
  },
  {
    id: "project-definitions",
    class: "unchecked",
    checks: [],
    covers: [
      "law:project-definitions — every project a config assembles is defined under `packages/embedded/vite/`",
      "law:project-definitions — nothing outside `packages/embedded/vite/` declares a project",
      "law:project-definitions — `vite.config.ts` is imports and one `defineConfig` assembly",
    ],
    uncovered:
      "The assembly clause is read at the root `vite.config.ts` alone; `packages/embedded/vite.config.ts` carries the same name and goes unread. A project is recognized by an `export const *Project` declaration, so one declared under any other spelling is invisible to both directions.",
  },
  {
    id: "crdt-binding-verbs",
    class: "unchecked",
    checks: [],
    reason:
      "The custom binding is still a candidate and has no production surface. Its fixture describes capture, locate, and subscribe, but no gate-lane subject refuses another verb, UTF-16 indexing, authored traffic, or a hidden-anchor result.",
  },
  {
    id: "crdt-binding-listener-isolation",
    class: "unchecked",
    checks: [],
    reason:
      "No implemented custom binding can yet be driven through a throwing listener, coalesced channels, promise resolution, and committed reads. Candidate notification cases are not a gate-lane oracle and do not refuse the complete ordering law.",
  },
  {
    id: "crdt-binding-candidate",
    class: "unchecked",
    checks: [],
    reason:
      "Nothing compares production exports with the candidate binding gate or proves every named fixture lane passed before publication. The candidate is presently absent from production, but absence is not an enduring refusal.",
  },
  {
    id: "crdt-binding-lifecycle",
    class: "unchecked",
    checks: [],
    reason:
      "The custom handle is unimplemented. Existing DocHandle lifecycle tests do not exercise this candidate's durability fence, detach-on-failure rule, retained recovery state, closed-operation set, or status-after-close contract.",
  },
  {
    id: "crdt-field-scope",
    class: "unchecked",
    checks: [],
    reason:
      "No gate lane has the schema-typed custom root or runtime-branded GroupAuthor. The readable candidate corpus covers merge scopes, not the complete public-capability, dynamic-only get, and cross-field atomicity boundary.",
  },
  {
    id: "crdt-container-ref",
    class: "unchecked",
    checks: [],
    reason:
      "Ownership and publication cases exist only in the unmanifested candidate corpus. No gate-lane implementation refuses every zero, duplicate, reused, wrong-kind, cross-field, and sixty-fifth-level publication while preserving the returned binding shape.",
  },
  {
    id: "crdt-text-mark-affinity",
    class: "unchecked",
    checks: [],
    reason:
      "The candidate semantics are not implemented and the hosted quarantine explicitly leaves text-mark anchor and affinity encoding open. No gate lane refuses a noncontiguous range or proves fixed, expanding, transitive, assignment, retraction, and packing behavior together.",
  },
  {
    id: "crdt-binding-identities",
    class: "unchecked",
    checks: [],
    reason:
      "Static identity fixtures exercise byte shapes outside the gate, but no binding subject enforces brands and runtime provenance across containers, fields, epochs, position kinds, and structural ScalarId offsets.",
  },
  {
    id: "crdt-binding-positions",
    class: "unchecked",
    checks: [],
    covers: [
      "position belongs to another field, epoch, container, or kind",
      "carries capture indexes and locate results across the whole u64 order-measure range",
      "anchor belongs to a different tree parentNodeId",
    ],
    uncovered:
      "The reference corpus refuses cross-scope tokens and wrong-parent anchors and drives capture and locate across the whole u64 range as exact bigint. It is not a gate lane, and nothing parses the sealed 160-byte grammar: the subjects hold a position as a structured value, so unknown-tag, over-length, and trailing-byte rejection stay unrefused.",
  },
  {
    id: "crdt-binding-values",
    class: "unchecked",
    checks: [],
    reason:
      "The candidate body codec has test vectors but remains behind production-decoder and decoded-byte admission gates. No published runtime currently refuses values outside the union while preserving every numeric and copied-byte distinction in this law.",
  },
  {
    id: "crdt-binding-reads",
    class: "unchecked",
    checks: [],
    reason:
      "The custom read handles do not exist in production. Candidate surface prose and fixtures cannot refuse an unbounded read, wrong pagination shape, UTF-16 text page, combined marks page, recursive tree list, or exposed causal payload.",
  },
  {
    id: "crdt-binding-cursors",
    class: "unchecked",
    checks: [],
    reason:
      "No gate-lane cursor implementation binds all named scope fields, invalidates snapshots, enforces both byte and item ceilings, and shortens pages at the encoded-result limit. The candidate cases are not production behavior.",
  },
  {
    id: "crdt-binding-changes",
    class: "unchecked",
    checks: [],
    reason:
      "The manifest-hashed v4 fixture proves the candidate reference contract, but no production change stream implements its baseline continuity, retention, reset, owner, or origin rules.",
  },
  {
    id: "crdt-binding-change-baseline",
    class: "unchecked",
    checks: [],
    reason:
      "The v4 reference subjects model bounded shared MVCC key versions, but no production local store yet preserves live and tombstone floor after-images across pruning.",
  },
  {
    id: "crdt-binding-recovery",
    class: "unchecked",
    checks: [],
    reason:
      "Existing Loro reoffer tests do not implement the custom binding's orthogonal status facts, exact-group reoffer, refusal-dependent authoring block, bounded recovery reads, or ban on deriving terminal verdicts from unclassified errors.",
  },
  {
    id: "crdt-binding-refusal",
    class: "unchecked",
    checks: [],
    reason:
      "No custom refusal store or surface exists. The candidate fixture is not a gate oracle for disposition/cause separation, ordinary bounded recovery reads, dependency-checked local removal, and the prohibition on authored traffic or hosted deletion.",
  },
  {
    id: "crdt-binding-refusal-order",
    class: "unchecked",
    checks: [],
    reason:
      "A reference fixture specifies refusal ordering, but no gate-lane binding executes the descendant-first and descending-id traversal or atomically revalidates removal after the advisory list changes.",
  },
  {
    id: "crdt-identity-v1",
    class: "unchecked",
    checks: [],
    reason:
      "Candidate TS and Rust vectors pin portions of the byte layout outside the embedded gate. No production decoder and merge subject together refuse every width, zero actor, epoch inclusion, nominal-type substitution, supplied priority, and ineligible-winner violation.",
  },
  {
    id: "crdt-actor-session",
    class: "unchecked",
    checks: [],
    reason:
      "Actor minting, durable counter reservation, exclusive recovery, exhaustion, rotation, and concurrent-writer behavior have no implemented custom client. Reference merge tests cannot observe the writer lifecycle this law governs.",
  },
  {
    id: "crdt-v1-no-session-retirement",
    class: "unchecked",
    checks: [],
    reason:
      "The v1 design now closes retirement by forbidding it, but no production fold or removal implementation exists to prove that time, lease expiry, acknowledgements, checkpoints, and replica eviction cannot delete causal membership or stable anchors.",
  },
  {
    id: "crdt-sparse-causal-context",
    class: "unchecked",
    checks: [],
    reason:
      "Sparse-context candidate vectors cover selected roots, not a hosted incremental store or the full known-root admission boundary. No gate lane proves lineage/epoch binding, absent-zero distinction, no pending state, and more-than-64-head operation together.",
  },
  {
    id: "crdt-frontier-heads",
    class: "unchecked",
    checks: [],
    reason:
      "Reference cases encode selected dependency outcomes, but no gate-lane host and durable outbox enforce root-before-component classification, sealed gaps, terminal behind forks, nonterminal ahead roots, and receipt-gated same-actor dispatch as one law.",
  },
  {
    id: "crdt-settlement-fingerprint",
    class: "unchecked",
    checks: [],
    reason:
      "The candidate corpus has canonical hashes, but no production settlement ledger refuses conflicting length, digest, or owner and reproduces exact old-epoch outcomes. The collision-equivalence rule across all four domains is normative rather than mechanically held.",
  },
  {
    id: "crdt-authenticated-identity",
    class: "unchecked",
    checks: [],
    reason:
      "No production custom-CRDT write path derives IdentityKey from current Convex auth. Static vectors cannot refuse unauthenticated writes, claimed keys, oversized identifiers, or incorrect principal equivalence at the hosted boundary.",
  },
  {
    id: "crdt-component-boundary",
    class: "unchecked",
    checks: [],
    reason:
      "The native component is still a design. Nothing enumerates its eventual exported functions, proves wrapper-side authorization and identity derivation, or refuses client access to component ids and raw merge, page, node, hash, and layout internals.",
  },
  {
    id: "convex-commit-ts-total-order-v1",
    class: "unchecked",
    checks: [],
    reason:
      "This is a versioned external platform assumption. Convex documentation supports it, but the required real-deployment baton witness remains pending; local mocks and unexecuted fixtures cannot refuse equality, reversal, or per-transaction disagreement.",
  },
  {
    id: "crdt-feed-order",
    class: "unchecked",
    checks: [],
    reason:
      "The hosted feed is not implemented and the commitTs witness is pending. No gate lane refuses creation-time ordering, duplicate rows per field/outer mutation, timestamp collisions, noncanonical index spellings, overlarge entries, or post-terminal visibility gaps.",
  },
  {
    id: "crdt-feed-prefix",
    class: "unchecked",
    checks: [],
    reason:
      "Candidate vectors reproduce selected digest bytes, but the native hosted fixture remains quarantined and incomplete. No gate-lane component derives the full genesis/step/root state, bounded contiguous fold, receipt start, and catch-up refusal from stored rows.",
  },
  {
    id: "crdt-normalized-root-split",
    class: "unchecked",
    checks: [],
    reason:
      "Consolidated TypeScript and Rust reference subjects in the separate convex-crdt package prove the split for symbolic normalized facts, but this registry cannot link checks outside packages/embedded. The native fixture remains quarantined until its other gates close, and production binary pages do not yet implement every normalized family.",
  },
  {
    id: "crdt-full-fold-base-shape",
    class: "unchecked",
    checks: [],
    reason:
      "Consolidated TypeScript and Rust reference subjects in the separate convex-crdt package prove source-free continuation, restore ownership, mutable-owner exclusion, and equal-cut refusal, but this registry cannot link those external checks. The native fixture remains quarantined and no durable hosted adapter yet proves the exact binary structure.",
  },
  {
    id: "crdt-full-fold-base-codec",
    class: "unchecked",
    checks: [],
    reason:
      "The retention and semantic hash domains are registered, but independent TypeScript and Rust vectors do not yet encode every root catalog, restore-origin, nullable-cut, and maximum-height boundary.",
  },
  {
    id: "crdt-full-fold-base",
    class: "unchecked",
    checks: [],
    reason:
      "Consolidated TypeScript and Rust reference subjects in the separate convex-crdt package refuse the registered crash, retry, restore, settlement-scope, mutable-owner, and stale-epoch mutants, but this registry cannot link those external checks. The native fixture remains quarantined and production transactions remain unimplemented.",
  },
  {
    id: "crdt-feed-base-selection",
    class: "unchecked",
    checks: [],
    reason:
      "The unmanifested storeCases fixture exercises the source-free selection algorithm, but it is not a gate lane and lacks a real Convex store. Nothing presently refuses extra scans, invalid bases, unresolved refs, wrong cuts, or unsafe packed-prefix removal in production.",
  },
  {
    id: "crdt-normalized-capsule-codec",
    class: "unchecked",
    checks: [],
    reason:
      "The closed normalized record grammar is specified, but exact TS/Rust byte vectors, strict-decoder precedence, mark-affinity production bytes, owner-path amplification bounds, and a proven one-row capsule ceiling remain unimplemented.",
  },
  {
    id: "crdt-no-hosted-source-bodies",
    class: "unchecked",
    checks: [],
    reason:
      "The design eliminates durable hosted source bodies, but no production component and crash-complete local acknowledgement adapter yet prove atomic normalization and last-copy retention across ambiguous failures.",
  },
  {
    id: "crdt-durability-reference",
    class: "unchecked",
    checks: [],
    reason:
      "The manifest-listed independent TS/Rust state machines prove the language-neutral scheduling and acknowledgement contract, but this registry grants no production credit until local database and real Convex transaction fault tests pass.",
  },
  {
    id: "crdt-receipt-claim",
    class: "unchecked",
    checks: [],
    reason:
      "Actual receipt cases have not been promoted to an acceptance gate. No hosted subject re-queries its own confirmed prefix and refuses every missing, extra, skipped, reordered, changed, and over-bound claimed entry without writes.",
  },
  {
    id: "crdt-hosted-access-meter",
    class: "unchecked",
    checks: [],
    reason:
      "Instrumented candidate subjects derive some access traces, but no gate-lane native store proves the complete eleven-meter surface from actual Convex accesses or refuses all-history, replica, checkpoint, actor, page, and caller-metric shortcuts.",
  },
  {
    id: "crdt-node-identity",
    class: "unchecked",
    checks: [],
    reason:
      "TS and Rust candidate vectors pin NodeRef bytes and mutant commitments, but the fixture is unmanifested and no production store enforces non-unique complete-reference lookup, hint fallback, selected-row verification, unsigned widths, and no write-path dedup read.",
  },
  {
    id: "crdt-page-codec-v1",
    class: "unchecked",
    checks: [],
    reason:
      "The quarantined native fixture pins independent TS/Rust codec-one bytes, bounded decoding, boundary matrices, and selector mutants, but every family payload, live Convex transaction measurements, and the production store remain incomplete.",
  },
  {
    id: "crdt-native-projection",
    class: "unchecked",
    checks: [],
    reason:
      "The component-authoritative projection and transaction-local overlay are unimplemented. Existing Loro row-overlay behavior cannot prove bounded native reads, no implicit app-row write, mixed-write atomicity, explicit projections, or abort isolation.",
  },
  {
    id: "crdt-outer-owner",
    class: "unchecked",
    checks: [],
    reason:
      "Static candidate derivations do not implement authenticated hosted ownership or settlement conflict classification. No gate lane refuses supplied owners and substitutes, distinguishes outer-attempt claims, and reproduces versus conflicts after a terminal row.",
  },
  {
    id: "crdt-provisional-lineage",
    class: "unchecked",
    checks: [],
    reason:
      "The provisional alias codec is specified but no hosted insert/reoffer/removal lane exercises immutable mapping, rollback absence, frozen authoring inputs, restore survival, tombstones, retirement refusal, and non-reassignment as one behavior.",
  },
  {
    id: "replay-settlement-acknowledgement",
    class: "unchecked",
    checks: [],
    reason:
      "The durable acknowledgement-intent protocol is not implemented. Current replay tests do not prove the atomic envelope transition, authenticated compare-delete outcomes, owner-sensitive absence, retained conflicts, or both crash-state alternatives.",
  },
  {
    id: "replay-settlement-horizon",
    class: "unchecked",
    checks: [],
    reason:
      "Existing replay tests cover settlements before this new removal protocol, not behavior after irreversible removal. No gate lane proves fresh application execution, persistent member replay, unseen-member admission, or pre-handler fingerprint conflict together.",
  },
  {
    id: "replay-member-phases",
    class: "unchecked",
    checks: [],
    reason:
      "The mixed custom-CRDT replay bundle is unimplemented. Nothing gate-proves reached/authorized/identity-admitted row creation, sibling settlement phases, exact existing outcomes, application rollback, and private-abort rollback across all named rows.",
  },
  {
    id: "crdt-hosted-lineage",
    class: "unchecked",
    checks: [],
    reason:
      "No hosted ledger uses the final/provisional lineage sum. Candidate identity vectors cannot enforce immutable alias keys, insert-only first mapping, semantic-invalid coexistence, refusal absence, or transaction rollback on mapping collision.",
  },
  {
    id: "crdt-hosted-actor-binding",
    class: "unchecked",
    checks: [],
    reason:
      "The hosted actor ledger is not implemented. No gate lane enforces the exact lineage/actor-to-identity relation or proves the absence of sessions, leases, and setters while leaving exclusive recovery and reservation solely local.",
  },
  {
    id: "crdt-actor-copy-convergence",
    class: "unchecked",
    checks: [],
    reason:
      "No generated or adversarial history copies one actor under the same identity across independent writers and then proves convergence or terminal refusal. The current reference corpus does not refuse divergent acceptance for this case.",
  },
  {
    id: "replay-private-abort",
    class: "unchecked",
    checks: [],
    reason:
      "The authenticated private abort channel is design-only. No gate lane drives catch-and-continue, poisoned scheduling, wrapper rethrow, nonce and fingerprint authentication, sanitization, and non-disclosure across arguments, logs, settlements, and causes.",
  },
  {
    id: "crdt-remove-hosted-lineage",
    class: "unchecked",
    checks: [],
    reason:
      "Existing maintenance tests target the Loro-era component. No custom hosted removal subject proves first-page tombstoning, cached-settlement priority, allocation-free retries, bounded canonical deletion order, crash idempotence, and self-contained restore-source protection.",
  },
  {
    id: "crdt-group-rejections",
    class: "unchecked",
    checks: [],
    reason:
      "Reference cases use the closed codes, but no production admission boundary decides when a row may be written. Missing dependencies, lineage mismatches, actor/group conflicts, application schedule errors, bounded causes, and outer-only claims are not gate-proved together.",
  },
  {
    id: "anchor-coverage",
    class: "unchecked",
    checks: [],
    covers: [
      "is not closed by a law anchor; a passage with none is read as part of the next law down",
      "stands after no anchored passage; a table or fenced block is the exhibit of the passage above it",
    ],
    uncovered:
      "Only block boundaries are read, so two directives inside one paragraph — the shape `law:no-removal-policy` had — stay one unit, and a rule stated in a heading, a table cell, or a code block is invisible. `law:metal-quarantine` holds two unanchored passages the audit still grants by name.",
  },
  {
    id: "crdt-binding-observation-verbs",
    class: "unchecked",
    checks: [],
    reason:
      "The custom binding is still a candidate with no production exports, so no surface pin can refuse a public read namespace or a compatibility alias on the handles. The candidate get/list/has and nested mark surface is executed only by the separate convex-crdt package's binding subjects, which this registry cannot link.",
  },
  {
    id: "crdt-binding-list-order",
    class: "unchecked",
    checks: [],
    reason:
      "No gate-lane list implementation exists to refuse JavaScript insertion order or UTF-16 sorting as ordering authority. The separate convex-crdt package derives deterministic set, map, and text-mark pages and selector-bound continuation cursors, but this registry cannot link those external checks.",
  },
  {
    id: "crdt-identity-token",
    class: "unchecked",
    checks: [],
    reason:
      "Token bytes, key spellings, and wrapper reparse, scope, kind, and membership checks are executed only by the separate convex-crdt package's encode/decode subjects, which this registry cannot link. No production binding exists to refuse an exported raw decoder, a key accepted as identity authority, or a stale pre-restore wrapper.",
  },
  {
    id: "crdt-group-token",
    class: "unchecked",
    checks: [],
    reason:
      "GroupToken bytes, argument revalidation, and post-restore rewrapping are executed only by the separate convex-crdt package's binding subjects, which this registry cannot link. No production binding refuses an exported constructor, decoder, or history-listing escape hatch, a cross-scope argument, or an old-epoch wrapper.",
  },
  {
    id: "crdt-causal-height",
    class: "unchecked",
    checks: [],
    reason:
      "The named sparse-context fixture runs only as the separate convex-crdt package's TypeScript and Rust checkpoint-candidate subjects, which this registry cannot link. No production admission derives height on a hosted store or refuses a supplied, wrapped, saturated, or number-narrowed height at the boundary this law binds.",
  },
  {
    id: "crdt-bundle-frame",
    class: "unchecked",
    checks: [],
    reason:
      "production-codec/bundle.json executes only in the separate convex-crdt package's bundle subjects, which this registry cannot link, and the law itself leaves outer replay and Convex admission production-gated. No gate-lane decoder refuses a caller meter, an over-limit frame, or a duplicate or conflicting member.",
  },
  {
    id: "replay-causal-pipeline",
    class: "unchecked",
    checks: [],
    reason:
      "The durable outbox this law governs is unimplemented. The hosted durability.json reference state machine drives topological dispatch, private aborts, and parking in the separate convex-crdt package, which this registry cannot link; nothing production-side refuses premature dispatch, a spinning retry, or a hosted waiting row.",
  },
  {
    id: "crdt-native-component-corpus",
    class: "unchecked",
    checks: [],
    reason:
      "Manifest strictness is enforced by corpus-integrity.test.ts in the separate convex-crdt package, which this registry cannot link, and the reporting half — that a green reference subject earns no external-gate credit — is addressed to reviewers, so no checker in the tree can refuse a mis-report.",
  },
  {
    id: "crdt-order-directory-codec",
    class: "unchecked",
    checks: [],
    reason:
      "The manifest-listed orderTopology subjects in the separate convex-crdt package and crate build and refuse the Patricia directory grammar — duplicate keys, the 64-entry leaf cap, non-binary splits, 256-bit prefix bounds, and the flatOrderDirectory mutant — but this registry cannot link checks outside packages/embedded, and no production store implements the directory or its root-pin removal bound.",
  },
  {
    id: "crdt-order-page-codec",
    class: "unchecked",
    checks: [],
    reason:
      "Independent TypeScript and Rust orderTopology subjects in the separate convex-crdt package derive the leaf and branch page bytes, item tags, 2..64-child bound, and decoded reference/measure agreement from the manifest-hashed fixture, but this registry cannot link those external checks and no production encoder or decoder for order pages exists in the audited tree.",
  },
  {
    id: "crdt-order-metadata-codec",
    class: "unchecked",
    checks: [],
    reason:
      "The external orderTopology subjects encode all four keyed B+ maps under the registered domains and kill the flatMetadataFallback and wholeMetadataMapRebuild mutants, but this registry cannot link checks outside packages/embedded, and no production subject proves strict ordering, the 65-entry 32/33 split, one-path COW, or that an identical replace writes nothing.",
  },
  {
    id: "crdt-order-measure-u64",
    class: "unchecked",
    checks: [],
    reason:
      "The external order subjects encode every measure component as u64_be and settle the fixture's overflow bound as limitExceeded with zero writes, but this registry cannot link checks outside packages/embedded, and no production arithmetic path refuses wrapping before order page, version, locator, parent, or directory rows are written.",
  },
  {
    id: "crdt-value-codec-v1",
    class: "unchecked",
    checks: [],
    reason:
      "The valueAndFamilyCodec subjects in the separate convex-crdt package and crate derive scoped value digests, inline slots, and bounded manifests from the manifest-listed fixture, but this registry cannot link those external checks, and no production store verifies whole-digest installs, intersecting-chunk range reads, restore byte reuse, or cross-lineage refusal.",
  },
  {
    id: "crdt-family-payloads-v1",
    class: "unchecked",
    checks: [],
    reason:
      "The external valueAndFamilyCodec subjects derive every registered merge family, the 57-byte ExactCount boundary, coverage chunking, scalar-boundary text fragments, summary fallback, and retraction aggregates, but this registry cannot link checks outside packages/embedded, and no production page builder enforces the closed registry against live state.",
  },
  {
    id: "crdt-text-mark-index-v1",
    class: "unchecked",
    checks: [],
    reason:
      "The law's own named evidence — the textMarkIndex section of the manifest-listed native fixture, executed by independent TypeScript and Rust subjects in the separate convex-crdt package — derives the roots, interval pages, meters, and mutants, but this registry cannot link those external checks and no production index implements the grammar or its incremental rewrites.",
  },
  {
    id: "crdt-text-mark-overlay-v1",
    class: "unchecked",
    checks: [],
    reason:
      "The million-scalar overlay vector runs source-free and bounded in both external subjects, including the adversarial 30-node cover and the scalar-span-rewrite, full-scan, stale-summary, and restore-rebuild mutants, but this registry cannot link checks outside packages/embedded, and no production accelerator serves text.mark.list or point reads.",
  },
  {
    id: "crdt-native-schema-v1",
    class: "unchecked",
    checks: [],
    reason:
      "The manifest-listed native-component fixture executes the 15-table, 26-index projection through actual Convex validators with schema mutants and the cross-epoch restore-survival case in independent TypeScript and Rust subjects, but this registry cannot link checks outside packages/embedded, and the law's own gate stands: real schema execution, Convex metrics, and contention remain external.",
  },
  {
    id: "crdt-scope-currencies",
    class: "unchecked",
    checks: [],
    reason:
      "TypeScript and Rust reference subjects in the separate convex-crdt package derive both scope currencies and separate causal epoch scope from reusable lineage state roots, but this registry cannot link those external checks, and no production store or hosted component yet consumes either currency or refuses a delimiter lineage spelling or a u64 narrowed into Convex's signed int64.",
  },
  {
    id: "crdt-receipt-clock-transition",
    class: "unchecked",
    checks: [],
    reason:
      "The durability fixture's clock case reproduces the full sparse root from compressed physical nodes — the 4,096-actor, 8,191-node, exact-136-node bounds — with fake-summary and corrupt-node mutants in independent TypeScript and Rust subjects, but this registry cannot link those external checks; they are reference-store traces, and no production receipt fold or real Convex meter runs them.",
  },
  {
    id: "crdt-physical-node-lifetimes",
    class: "unchecked",
    checks: [],
    reason:
      "The durability fixture's representation-GC case executes the alternating COW transitions, pin release, enduring active-origin pin, pin-insertion OCC, rollback/retry, and the ignored-pin, no-reclamation, placeholder-comparison, partial-commit, and shared-refcount mutants in independent TypeScript and Rust subjects, but this registry cannot link those external checks, and the law's own gate stands: real Convex access counts remain an integration gate.",
  },
  {
    id: "crdt-logical-node-key",
    class: "unchecked",
    checks: [],
    reason:
      "The convex-crdt reference subjects derive root and child logical-node keys from the registered domains and route interval lookup, pin safety, replacement, and removal through by_logical_version, but this registry cannot link those external checks, and no production store exists to refuse removal by non-unique content-ref lookup, cross-lineage retention evidence, or a collapsed hot-key interval.",
  },
  {
    id: "crdt-removal-cursor",
    class: "unchecked",
    checks: [],
    reason:
      "The durability fixture's representation-GC case executes the postorder cursor — the 528-frame chain, rejected 529th frame, crash/reopen, and the malformed-cursor, preorder-delete, and depth-overflow mutants — with its instrumented 193-read/34-write removal trace in independent TypeScript and Rust subjects, but this registry cannot link those external checks; they are reference-store traces, and real Convex meters remain required.",
  },
  {
    id: "crdt-occ-clock-transition",
    class: "unchecked",
    checks: [],
    reason:
      "The native-component fixture's OCC cases derive the conflict matrix and coalesced feed writes from semantic calls, keep logical resources separate from verified content-hash node writes, and refuse the numbered write formula, in independent TypeScript and Rust subjects, but this registry cannot link those external checks, and the law's own gate stands: real Convex retry and meter behavior remains deployment evidence.",
  },
  {
    id: "physical-node-reclamation-not-fold",
    class: "unchecked",
    checks: [],
    reason:
      "The durability subjects keep the fold's removal choices mutually exclusive and drive reclamation only through the affected keys of a bounded COW transition, but this registry cannot link those external checks, and the production push fold has no native logical-version reclamation whose global-sweep or fourth-choice violation a gate lane could refuse.",
  },
  {
    id: "crdt-restore-origin-bytes",
    class: "unchecked",
    checks: [],
    reason:
      "Consolidated TypeScript and Rust reference subjects in the separate convex-crdt package encode restore-tag and epoch-retention bytes, but this registry cannot link checks outside packages/embedded, and no production encoder yet emits or refuses the exact RestoreOriginBytes field order, nullable-timestamp tag, or reserved-root retention input.",
  },
  {
    id: "crdt-order-root-determinism",
    class: "unchecked",
    checks: [],
    reason:
      "The order-transition and order-page-id domains, page-birth bound, and forbidden-input determinism run in the separate convex-crdt package's TypeScript and Rust order-topology subjects, but this registry cannot link checks outside packages/embedded and no production fold derives an order root at all.",
  },
  {
    id: "crdt-order-production-replay",
    class: "unchecked",
    checks: [],
    reason:
      "Nothing in the linkable corpus derives an order root: the external convex-crdt topology subjects replay the official CGRP sequence, but this registry cannot link checks outside packages/embedded, and no checker refuses a bulk sorted-fact builder publishing a root or claiming production byte-equivalence credit.",
  },
  {
    id: "crdt-logical-node-key-derivation",
    class: "unchecked",
    checks: [],
    reason:
      "The logical-node-root and logical-node-child domains and the closed edge-kind selectors run in the separate convex-crdt package's TypeScript and Rust durability subjects, but this registry cannot link checks outside packages/embedded and no production store derives a logical key.",
  },
];
