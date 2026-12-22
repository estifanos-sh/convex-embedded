import type { Domains } from "../../../../docs/spec/sync/contracts.yaml";
/** {@link Domains} */
export const DIGEST_DECLARATION = {
  deviceEntropy: {
    path: "device/entropy",
    hash: "hmac",
    link: false,
    about: "A private random stream derived from the host's open seed.",
  },
  file: {
    path: "content/file",
    hash: "content",
    link: true,
    about: "A file's bytes, as Convex names them.",
  },

  fieldLineageKey: {
    path: "merge/field-lineage-key",
    hash: "sha256",
    link: true,
    about: "A field's lineage key, which is also its causal scope.",
  },
  authenticatedIdentity: {
    path: "merge/authenticated-identity",
    hash: "sha256",
    link: false,
    about: "An authenticated identity's key.",
  },

  projectionLocalId: {
    path: "store/projection-local-id",
    hash: "sha256",
    link: false,
    about: "The local id a hosted row lands under.",
  },
  revisionRow: {
    path: "store/revision-row",
    hash: "sha256",
    link: false,
    about: "The revisions row a revision id names.",
  },
  archive: {
    path: "store/archive",
    hash: "sha256",
    link: false,
    about: "The id of an archived copy of a row's state.",
  },
  refused: {
    path: "store/refused",
    hash: "sha256",
    link: false,
    about: "The id of the version a refused write kept of a row.",
  },
  snapshot: {
    path: "store/snapshot",
    hash: "sha256",
    link: false,
    about: "A row snapshot's frontier.",
  },
  layout: {
    path: "store/layout",
    hash: "sha256",
    link: false,
    about: "A layout manifest's entries.",
  },
  result: {
    path: "store/result",
    hash: "sha256",
    link: false,
    about: "One stored part of a query result.",
  },
  resultParts: {
    path: "store/result-parts",
    hash: "sha256",
    link: false,
    about: "A query result, by its parts' positions and digests.",
  },

  functionResult: {
    path: "remote/function-result",
    hash: "sha256",
    link: false,
    about: "A query's result, to tell an unchanged answer from a new one.",
  },
  skeleton: {
    path: "remote/skeleton",
    hash: "sha256",
    link: false,
    about: "A result page's skeleton and the rows it splices in, whole, projected or beside it.",
  },
  chunk: {
    path: "remote/chunk",
    hash: "sha256",
    link: false,
    about: "A read's answer text, whole, which each of its chunks names.",
  },
  unreturned: {
    path: "remote/unreturned",
    hash: "sha256",
    link: false,
    about:
      "The rows a query's run read and did not return, as the sorted set of their table and id.",
  },
  skeletonJoin: {
    path: "remote/skeleton-join",
    hash: "sha256",
    link: false,
    about: "The pages of a result joined, by their skeletons' digests.",
  },
  subscriptionKey: {
    path: "remote/subscription-key",
    hash: "sha256",
    link: false,
    about: "A hosted query subscription's function, arguments and cursor.",
  },
  pageId: {
    path: "remote/page-id",
    hash: "sha256",
    link: false,
    about: "A device-minted page id.",
  },
  member: {
    path: "remote/member",
    hash: "sha256",
    link: false,
    about: "A page row's fingerprint: its table, id, body, manifests and files.",
  },
  printKey: {
    path: "remote/record-print-key",
    hash: "sha256",
    link: false,
    about: "The key a record's row prints are keyed by, from its seed.",
  },
  fingerprint: {
    path: "remote/fingerprint",
    hash: "sha256",
    link: false,
    about: "A queued mutation's logical fingerprint.",
  },

  value: {
    path: "value",
    hash: "sha256",
    link: false,
    about: "A Convex value's encoding, as a replay or page names it.",
  },
  plain: {
    path: "plain",
    hash: "sha256",
    link: false,
    about: "A row's plain fields, without its system fields.",
  },
  revision: {
    path: "revision",
    hash: "sha256",
    link: false,
    about: "A revision's content address: its table, row and values.",
  },
  cursorScope: {
    path: "cursor/scope",
    hash: "sha256",
    link: false,
    about: "The scope every cursor of one read carries: its kind and its read.",
  },
  queryKey: {
    path: "runtime/query-key",
    hash: "sha256",
    link: false,
    about: "The name a paginated read's end is pinned under.",
  },
  schema: { path: "schema", hash: "sha256", link: false, about: "A schema's fingerprint." },
  asset: {
    path: "build/asset",
    hash: "sha256",
    link: false,
    about: "A built file's content name.",
  },
  shell: {
    path: "build/shell",
    hash: "sha256",
    link: false,
    about: "The offline shell's build version.",
  },

  visibleValue: {
    path: "visible/value",
    hash: "sha256",
    link: true,
    about: "The visible digest of a value (protocol 2.5).",
  },
  visibleLeaf: {
    path: "visible/leaf",
    hash: "sha256",
    link: true,
    about: "A visible digest leaf.",
  },
  visiblePage: {
    path: "visible/page",
    hash: "sha256",
    link: true,
    about: "A visible digest page.",
  },
  visibleTree: {
    path: "visible/tree",
    hash: "sha256",
    link: true,
    about: "A visible digest tree.",
  },
  visibleRoot: {
    path: "visible/root",
    hash: "sha256",
    link: true,
    about: "A visible digest root.",
  },
  visibleView: {
    path: "visible/view",
    hash: "sha256",
    link: true,
    about: "A text's view as a record was authored on it (protocol 4.4).",
  },
  visibleLevel: {
    path: "visible/level",
    hash: "sha256",
    link: true,
    about: "The level a key draws in a visible digest tree.",
  },
  recordClaim: {
    path: "ledger/record-claim",
    hash: "sha256",
    link: false,
    about: "A ledger record's claim.",
  },
  basePage: {
    path: "ledger/base-page",
    hash: "sha256",
    link: false,
    about: "A page a sealed base's frame carries, which its token names by this digest.",
  },
  baseToken: {
    path: "ledger/base-token",
    hash: "hmac",
    link: false,
    about: "The sealed base a replay's prepare hands its commit (protocol 4.2).",
  },
  author: { path: "identity/author", hash: "sha256", link: true, about: "An author's id." },
  idPrefix: {
    path: "identity/id-prefix",
    hash: "sha256",
    link: true,
    about: "The prefix a writer mints its row ids under.",
  },
  capability: {
    path: "identity/capability",
    hash: "hmac",
    link: false,
    about: "A capability's seal.",
  },
  drawn: {
    path: "remote/drawn",
    hash: "hmac",
    link: false,
    about: "The seal binding a read's seed and clock to the open that minted them.",
  },
  directory: {
    path: "sync/directory",
    hash: "sha256",
    link: true,
    about:
      "What a device key signs for its directory row: its principal's partition key and the key.",
  },
  statement: {
    path: "sync/statement",
    hash: "sha256",
    link: true,
    about: "What a device key signs for a verdict it states of a frame: the statement's bytes.",
  },
  roomRing: {
    path: "sync/room-ring",
    hash: "sha256",
    link: true,
    about:
      "An account's place on its room's ring: the room, the account's root, its admitting entry.",
  },
  roomWeight: {
    path: "sync/room-weight",
    hash: "sha256",
    link: true,
    about:
      "A room link's weight in its spanning forest: the room and the link's two keys, least first.",
  },
  roomWitness: {
    path: "sync/room-witness",
    hash: "sha256",
    link: true,
    about:
      "An account's place in a device's witness order: the device's secret and the account's root.",
  },
  roomFrame: {
    path: "sync/room-frame",
    hash: "sha256",
    link: true,
    about:
      "What a device key signs for each room frame it authors: the room and the frame's header.",
  },
  roomChain: {
    path: "sync/room-chain",
    hash: "sha256",
    link: true,
    about: "A room author's chain through its frames: the chain before a frame, then its digest.",
  },
  roomBody: {
    path: "sync/room-lineage-body",
    hash: "sha256",
    link: true,
    about: "A room frame's body: the room and the frame's writes, each row named by its lineage.",
  },
  roomSource: {
    path: "sync/room-source",
    hash: "sha256",
    link: false,
    about: "A synthesized room source: the committing record's writer and counter.",
  },
  roomRank: {
    path: "sync/room-rank",
    hash: "sha256",
    link: true,
    about: "The principal a room row's held writes rank under: the room.",
  },

  sealKey: {
    path: "seal/key",
    hash: "sha256",
    link: true,
    about: "A sealing key's id, which commits to its secret.",
  },
  sealEntry: {
    path: "seal/entry",
    hash: "sha256",
    link: true,
    about: "A keyring's log entry, which the next entry's `prev` names.",
  },
  sealMembers: {
    path: "seal/members",
    hash: "sha256",
    link: true,
    about: "The members and recipients a keyring's key is wrapped to.",
  },
  sealWrap: {
    path: "seal/wrap",
    hash: "sha256",
    link: true,
    about: "A sender key's wrap, as its sender record signs it.",
  },
  sealBound: {
    path: "seal/bound",
    hash: "sha256",
    link: true,
    about: "What a sealed value is bound to: its keyring, table and field.",
  },
  sealRecipient: {
    path: "seal/recipient",
    hash: "sha256",
    link: true,
    about: "A published public key's name: its suite and its bytes.",
  },
  sealFrontier: {
    path: "seal/frontier",
    hash: "sha256",
    link: true,
    about: "The frontier a sealed log row's writer authored it at, which its envelope binds.",
  },
  sealDraw: {
    path: "seal/draw",
    hash: "hmac",
    link: false,
    about: "A draw of the sealing stream.",
  },
  sealRatchet: {
    path: "seal/ratchet",
    hash: "hmac",
    link: false,
    about: "The sealing stream's next secret, which replaces the one it is keyed by.",
  },
  sealSlot: {
    path: "seal/slot",
    hash: "sha256",
    link: false,
    about: "The name of the host's secret slot a partition's device key lives in.",
  },
} as const;
