/**
 * Every hash domain: the one declaration of them. `tools/generate.ts` evaluates this module,
 * folds it into the wire and storage contract IDs, and generates `Domain` and `Keyed` in both
 * languages (`src/lib/domain.ts`, `crates/value/src/domain.rs`), with each domain's fixture
 * (`crates/value/src/digests.txt`) that both languages must reproduce.
 *
 * A domain is spelled `convex-embedded/<path>\0` and written first into every hash under it, so no
 * two derivations share an input. Its `hash` is the algorithm:
 *
 * - `sha256`: SHA-256 over the domain and the framed parts.
 * - `content`: SHA-256 of raw bytes alone, a content address an outside party computes too (Convex
 *   names a file by it); the domain is a name and is never written.
 * - `hmac`: HMAC-SHA256 under a secret, over the domain and the framed parts.
 */
export const DIGEST_DECLARATION = {
  deviceEntropy: {
    path: "device/entropy",
    hash: "hmac",
    about: "A private random stream derived from the host's open seed.",
  },
  file: { path: "content/file", hash: "content", about: "A file's bytes, as Convex names them." },

  fieldLineageKey: {
    path: "merge/field-lineage-key",
    hash: "sha256",
    about: "A field's lineage key, which is also its causal scope.",
  },
  authenticatedIdentity: {
    path: "merge/authenticated-identity",
    hash: "sha256",
    about: "An authenticated identity's key.",
  },

  projectionLocalId: {
    path: "store/projection-local-id",
    hash: "sha256",
    about: "The local id a hosted row lands under.",
  },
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
  subscriptionKey: {
    path: "remote/subscription-key",
    hash: "sha256",
    about: "A hosted query subscription's function, arguments and cursor.",
  },
  pageId: { path: "remote/page-id", hash: "sha256", about: "A device-minted page id." },
  member: {
    path: "remote/member",
    hash: "sha256",
    about: "A page row's fingerprint: its table, id, body, manifests and files.",
  },
  printKey: {
    path: "remote/record-print-key",
    hash: "sha256",
    about: "The key a record's row prints are keyed by, from its seed.",
  },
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
  recordClaim: {
    path: "ledger/record-claim",
    hash: "sha256",
    about: "A ledger record's claim.",
  },
  basePage: {
    path: "ledger/base-page",
    hash: "sha256",
    about: "A page a sealed base's frame carries, which its token names by this digest.",
  },
  baseToken: {
    path: "ledger/base-token",
    hash: "hmac",
    about: "The sealed base a replay's prepare hands its commit (protocol 4.2).",
  },
  author: { path: "identity/author", hash: "sha256", about: "An author's id." },
  capability: { path: "identity/capability", hash: "hmac", about: "A capability's seal." },
  span: {
    path: "sync/span",
    hash: "hmac",
    about: "A page's sealed span bounds: their keys and nonces.",
  },
  directory: {
    path: "sync/directory",
    hash: "sha256",
    about:
      "What a device key signs for its directory row: its principal's partition key and the key.",
  },
  sessionChain: {
    path: "sync/session-chain",
    hash: "sha256",
    about: "An author's running digest through its session frames: the last one's, then the frame.",
  },
  sessionFrame: {
    path: "sync/session-frame",
    hash: "sha256",
    about: "What a device key signs for each session frame it authors: the frame's bytes.",
  },
  roomRing: {
    path: "sync/room-ring",
    hash: "sha256",
    about:
      "An account's place on its room's ring: the room, the account's root, its admitting entry.",
  },
  roomWeight: {
    path: "sync/room-weight",
    hash: "sha256",
    about:
      "A room link's weight in its spanning forest: the room and the link's two keys, least first.",
  },
  roomWitness: {
    path: "sync/room-witness",
    hash: "sha256",
    about:
      "An account's place in a device's witness order: the device's secret and the account's root.",
  },
  roomFrame: {
    path: "sync/room-frame",
    hash: "sha256",
    about:
      "What a device key signs for each room frame it authors: the room and the frame's header.",
  },
  roomChain: {
    path: "sync/room-chain",
    hash: "sha256",
    about: "A room author's chain through its frames: the chain before a frame, then its digest.",
  },
  roomBody: {
    path: "sync/room-body",
    hash: "sha256",
    about: "A room frame's body: the room and the frame's writes.",
  },
  roomSource: {
    path: "sync/room-source",
    hash: "sha256",
    about: "A synthesized room source: the committing record's writer and counter.",
  },
  roomRank: {
    path: "sync/room-rank",
    hash: "sha256",
    about: "The principal a room row's held writes rank under: the room.",
  },
  roomLease: {
    path: "sync/room-lease",
    hash: "hmac",
    about: "The key a deployment signs its answers' leases under, from the capability key.",
  },

  sealKey: {
    path: "seal/key",
    hash: "sha256",
    about: "A sealing key's id, which commits to its secret.",
  },
  sealEntry: {
    path: "seal/entry",
    hash: "sha256",
    about: "A keyring's log entry, which the next entry's `prev` names.",
  },
  sealMembers: {
    path: "seal/members",
    hash: "sha256",
    about: "The members and recipients a keyring's key is wrapped to.",
  },
  sealWrap: {
    path: "seal/wrap",
    hash: "sha256",
    about: "A sender key's wrap, as its sender record signs it.",
  },
  sealBound: {
    path: "seal/bound",
    hash: "sha256",
    about: "What a sealed value is bound to: its keyring, table and field.",
  },
  sealFrontier: {
    path: "seal/frontier",
    hash: "sha256",
    about: "The frontier a sealed log row's writer authored it at, which its envelope binds.",
  },
  sealDraw: {
    path: "seal/draw",
    hash: "hmac",
    about: "A draw of the sealing stream.",
  },
  sealRatchet: {
    path: "seal/ratchet",
    hash: "hmac",
    about: "The sealing stream's next secret, which replaces the one it is keyed by.",
  },
  sealSlot: {
    path: "seal/slot",
    hash: "sha256",
    about: "The name of the host's secret slot a partition's device key lives in.",
  },
} as const;
