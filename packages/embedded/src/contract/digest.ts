/**
 * Every hash domain: the one declaration of them. `tool contract` evaluates this module, folds it
 * into the wire and storage contract IDs, and generates `Domain` and `Keyed` in both languages
 * (`src/lib/domain.ts`, `crates/value/src/domain.rs`) and `Local` in Rust, with each domain's
 * fixture (`crates/value/src/digests.txt`) that both languages must reproduce.
 *
 * A domain is spelled `convex-embedded/<path>\0` and written first into every hash under it, so no
 * two derivations share an input. Its `hash` is the algorithm:
 *
 * - `sha256`: SHA-256 over the domain and the framed parts.
 * - `content`: SHA-256 of raw bytes alone, a content address an outside party computes too (Convex
 *   names a file by it); the domain is a name and is never written.
 * - `hmac`: HMAC-SHA256 under a secret, over the domain and the framed parts.
 * - `xxh3`: XXH3-64 seeded by the domain, for a device-only draw no other party computes or checks
 *   and no collision can corrupt. Never a wire, protocol or content-address domain.
 */
export const DIGEST_DECLARATION = {
  file: { path: "content/file", hash: "content", about: "A file's bytes, as Convex names them." },
  payload: { path: "content/payload", hash: "content", about: "A merge effect's payload bytes." },
  image: {
    path: "content/image",
    hash: "content",
    about: "A checkpoint image's bytes, whole or one chunk.",
  },

  fieldLineageKey: {
    path: "merge/field-lineage-key",
    hash: "sha256",
    about: "A field's lineage key, which is also its causal scope.",
  },
  provisionalFieldLineage: {
    path: "merge/provisional-field-lineage",
    hash: "sha256",
    about: "The lineage of a field whose row was inserted offline.",
  },
  context: { path: "merge/context", hash: "sha256", about: "A scope-bound causal context." },
  clock: {
    path: "merge/clock",
    hash: "sha256",
    about: "A clock trie node: a leaf, a branch, or the empty clock.",
  },
  authenticatedIdentity: {
    path: "merge/authenticated-identity",
    hash: "sha256",
    about: "An authenticated identity's key.",
  },
  unauthenticatedIdentity: {
    path: "merge/unauthenticated-identity",
    hash: "sha256",
    about: "The one identity key of every signed-out write.",
  },
  hostedWriter: { path: "merge/hosted-writer", hash: "sha256", about: "A field's hosted writer." },
  hostedEffect: {
    path: "merge/hosted-effect",
    hash: "sha256",
    about: "The effect a hosted writer's group lands as.",
  },
  frameIdentity: {
    path: "merge/frame-identity",
    hash: "sha256",
    about: "A history frame's identity bytes.",
  },
  markWeight: {
    path: "merge/mark-weight",
    hash: "sha256",
    about: "A text mark's heap weight under its tree's secret seed.",
  },

  effect: {
    path: "store/effect",
    hash: "sha256",
    about: "A device merge effect's id: its commit, place, field and group.",
  },
  origin: { path: "store/origin", hash: "sha256", about: "An origin record's content." },
  projectionLocalId: {
    path: "store/projection-local-id",
    hash: "sha256",
    about: "The local id a hosted row lands under.",
  },
  writer: { path: "store/writer", hash: "sha256", about: "The key of a field's writer state." },
  actorBindings: {
    path: "store/actor-bindings",
    hash: "sha256",
    about: "The prefix of an identity partition's actor bindings.",
  },
  lineage: { path: "store/lineage", hash: "sha256", about: "A field's lineage record key." },
  revisionRow: {
    path: "store/revision-row",
    hash: "sha256",
    about: "The revisions row a revision id names.",
  },
  archive: {
    path: "store/archive",
    hash: "sha256",
    about: "The id of an archived copy of a row's state.",
  },
  refused: {
    path: "store/refused",
    hash: "sha256",
    about: "The id of the version a refused write kept of a row.",
  },
  snapshot: { path: "store/snapshot", hash: "sha256", about: "A row snapshot's frontier." },
  layout: { path: "store/layout", hash: "sha256", about: "A layout manifest's entries." },
  result: { path: "store/result", hash: "sha256", about: "One stored part of a query result." },
  resultParts: {
    path: "store/result-parts",
    hash: "sha256",
    about: "A query result, by its parts' positions and digests.",
  },
  textPage: {
    path: "text/page",
    hash: "sha256",
    about: "A text projection page's content address.",
  },
  textNode: {
    path: "text/node",
    hash: "xxh3",
    about: "Whether a text projection node ends after an item.",
  },
  textLeaf: {
    path: "text/leaf",
    hash: "xxh3",
    about: "Whether a text projection leaf ends after a scalar.",
  },

  functionResult: {
    path: "remote/function-result",
    hash: "sha256",
    about: "A query's result, to tell an unchanged answer from a new one.",
  },
  skeleton: {
    path: "remote/skeleton",
    hash: "sha256",
    about: "A result page's skeleton and the rows it splices in.",
  },
  skeletonJoin: {
    path: "remote/skeleton-join",
    hash: "sha256",
    about: "The pages of a result joined, by their skeletons' digests.",
  },
  projection: {
    path: "remote/projection",
    hash: "sha256",
    about: "A hosted row as the device projects it.",
  },
  pageId: { path: "remote/page-id", hash: "sha256", about: "A device-minted page id." },
  fingerprint: {
    path: "remote/fingerprint",
    hash: "sha256",
    about: "A queued mutation's logical fingerprint.",
  },

  value: {
    path: "value",
    hash: "sha256",
    about: "A Convex value's encoding, as a replay or page names it.",
  },
  identity: {
    path: "identity",
    hash: "sha256",
    about: "An identity's token identifier, as the ledger keys it.",
  },
  plain: {
    path: "plain",
    hash: "sha256",
    about: "A row's plain fields, without its system fields.",
  },
  revision: {
    path: "revision",
    hash: "sha256",
    about: "A revision's content address: its table, row and values.",
  },
  cursorScope: {
    path: "cursor/scope",
    hash: "sha256",
    about: "The scope every cursor of one read carries: its kind and its read.",
  },
  queryKey: {
    path: "runtime/query-key",
    hash: "sha256",
    about: "The name a paginated read's end is pinned under.",
  },
  schema: { path: "schema", hash: "sha256", about: "A schema's fingerprint." },
  arenaPage: { path: "arena/page", hash: "sha256", about: "An arena page's content." },
  arenaPosition: {
    path: "arena/position",
    hash: "sha256",
    about: "An arena key's position bits.",
  },
  order: { path: "arena/order", hash: "sha256", about: "The level an order item starts." },
  indexTopic: {
    path: "index/topic",
    hash: "sha256",
    about: "The topic an index key fans out under.",
  },
  holder: { path: "component/holder", hash: "sha256", about: "A page holder." },
  holders: {
    path: "component/holders",
    hash: "sha256",
    about: "The set of reads a page's holders make.",
  },
  grant: { path: "component/grant", hash: "hmac", about: "A component grant's signature." },
  asset: { path: "build/asset", hash: "sha256", about: "A built file's content name." },
  shell: { path: "build/shell", hash: "sha256", about: "The offline shell's build version." },

  visibleValue: {
    path: "visible/value",
    hash: "sha256",
    about: "The visible digest of a value (protocol 2.5).",
  },
  visibleLeaf: { path: "visible/leaf", hash: "sha256", about: "A visible digest leaf." },
  visiblePage: { path: "visible/page", hash: "sha256", about: "A visible digest page." },
  visibleTree: { path: "visible/tree", hash: "sha256", about: "A visible digest tree." },
  visibleRoot: { path: "visible/root", hash: "sha256", about: "A visible digest root." },
  visibleView: {
    path: "visible/view",
    hash: "sha256",
    about: "A text's view as a record was authored on it (protocol 4.4).",
  },
  visibleLevel: {
    path: "visible/level",
    hash: "sha256",
    about: "The level a key draws in a visible digest tree.",
  },
  storePage: {
    path: "page-store/page",
    hash: "sha256",
    about: "A page store page's content id (P3).",
  },
  storeChunk: {
    path: "page-store/chunk",
    hash: "sha256",
    about: "A page store chunk's content id.",
  },
  storeRope: { path: "page-store/rope", hash: "sha256", about: "A page store rope's content id." },
  storeBlob: { path: "page-store/blob", hash: "sha256", about: "A page store blob's content id." },
  storeNodePayload: {
    path: "page-store/node-payload",
    hash: "sha256",
    about: "A page store node payload's content id.",
  },
  recordClaim: {
    path: "ledger/record-claim",
    hash: "sha256",
    about: "A ledger record's claim (P6).",
  },
  baseToken: {
    path: "ledger/base-token",
    hash: "hmac",
    about: "The sealed base a replay's prepare hands its commit (protocol 4.2).",
  },
  author: { path: "identity/author", hash: "sha256", about: "An author's id (D25)." },
  capability: { path: "identity/capability", hash: "hmac", about: "A capability's seal." },
  handle: { path: "identity/handle", hash: "hmac", about: "A handle's seal." },
} as const;
