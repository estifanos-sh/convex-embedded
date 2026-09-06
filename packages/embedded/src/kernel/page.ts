/**
 * Codec-one normalized state: immutable radix-partitioned family pages.
 *
 * A field's merge state is a set of facts keyed by `(SemanticRoute, semanticKey, PriorityKey)`.
 * Pages partition them by the route's bits, splitting only when a page outgrows its target, so
 * membership and roots depend on canonical keys and bytes alone — never on arrival order or on any
 * physical id (`law:crdt-page-codec-v1`).
 *
 * History pages retain every candidate; projection pages retain only the eligible winner per key.
 * Keeping both is what lets a selector answer a read without scanning history to skip a false
 * winner, while history stays complete enough for a later merge to change who wins.
 */

import { concat, hex } from "./identity.js";
import { encodeNodeRef, nodeRef, type NodeFamily, type NodeRef } from "./node.js";

const encoder = new TextEncoder();

export type PageKind = "history" | "projection";

export type FamilyFact = {
  readonly semanticKeyHex: string;
  readonly priorityKeyHex: string;
  /** `bit0` hidden, `bit1` retracted, `bit3` cycle-suppressed; a projection keeps only flags zero. */
  readonly flags: number;
  readonly payloadHex: string;
};

export type PageConfig = {
  /**
   * The scope a page's bytes carry.
   *
   * Merge-state families use `StateScope` — the lineage alone — because an immutable merge fact is
   * reusable across epochs and a restore reuses those nodes byte for byte. Settlement uses
   * `CausalScope`, lineage and epoch together, because a settlement belongs to the generation it
   * settled in and must never be readable as another's.
   */
  readonly scope: Uint8Array;
  readonly family: NodeFamily;
  readonly targetBytes: number;
  readonly maximumBytes: number;
};

export type Leaf = {
  readonly kind: PageKind;
  readonly prefixBits: number;
  readonly prefixHex: string;
  readonly recordCount: number;
  readonly bytesHex: string;
  readonly nodeRef: NodeRef;
};

const u8 = (value: number): Uint8Array => Uint8Array.of(value & 0xff);
const u16 = (value: number): Uint8Array => Uint8Array.of((value >>> 8) & 0xff, value & 0xff);
const u32 = (value: number): Uint8Array =>
  Uint8Array.of((value >>> 24) & 0xff, (value >>> 16) & 0xff, (value >>> 8) & 0xff, value & 0xff);

const vu32 = (value: number): Uint8Array => {
  const out: number[] = [];
  let rest = value;
  do {
    const byte = rest & 0x7f;
    rest >>>= 7;
    out.push(rest > 0 ? byte | 0x80 : byte);
  } while (rest > 0);
  return Uint8Array.from(out);
};

const raw = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));

const sha256 = async (bytes: Uint8Array): Promise<Uint8Array> => {
  const subtle = (globalThis.crypto as Crypto | undefined)?.subtle;
  if (subtle === undefined) {
    throw new Error("the CRDT kernel requires crypto.subtle.digest for SHA-256");
  }
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await subtle.digest("SHA-256", copy as ArrayBuffer));
};

const compareBytes = (left: Uint8Array, right: Uint8Array): number => {
  const shared = Math.min(left.length, right.length);
  for (let index = 0; index < shared; index += 1) {
    if (left[index] !== right[index]) return left[index]! - right[index]!;
  }
  return left.length - right.length;
};

const familyTagOf = (family: NodeFamily): number =>
  ["clock", "state", "directory", "settlement", "visibility", "capsule", "container", "register",
    "count", "set", "map", "sequence", "text", "tree", "value"].indexOf(family);

/**
 * A fact's partition key: the hash of its family and semantic key.
 *
 * Hashing rather than using the key directly is what keeps the partition balanced whatever the
 * application names its fields, so one popular prefix cannot make one page carry everything.
 */
export const semanticRoute = async (
  family: NodeFamily,
  semanticKeyHex: string,
): Promise<Uint8Array> =>
  sha256(
    concat(
      encoder.encode("convex-crdt/page-route/v1\0"),
      u8(familyTagOf(family)),
      raw(semanticKeyHex),
    ),
  );

const routeBit = (route: Uint8Array, depth: number): number =>
  (route[depth >> 3]! >> (7 - (depth & 7))) & 1;

/**
 * Unused low bits are zeroed, so one prefix has one spelling.
 *
 * The page corpus cannot witness this — its four records fit one page, so no split ever produces a
 * prefix that is not byte-aligned. The settlement corpus does: ninety-seven facts split at one bit,
 * and dropping the mask fails it.
 */
const prefixBytes = (route: Uint8Array, bits: number): Uint8Array => {
  const result = route.slice(0, Math.ceil(bits / 8));
  if (bits % 8 !== 0 && result.length !== 0) {
    result[result.length - 1]! &= 0xff << (8 - (bits % 8));
  }
  return result;
};

type Routed = FamilyFact & { readonly route: Uint8Array };

const frame = (fact: Routed): Uint8Array => {
  const key = raw(fact.semanticKeyHex);
  const payload = raw(fact.payloadHex);
  const body = concat(
    fact.route,
    vu32(key.length),
    key,
    raw(fact.priorityKeyHex),
    u8(fact.flags),
    vu32(payload.length),
    payload,
  );
  return concat(vu32(body.length), body);
};

/**
 * Records sort by route, then key, then priority descending.
 *
 * Priority descends so the eligible winner for a key is the first record under it, which is what
 * lets a projection lookup stop at the first match instead of scanning the key's candidates.
 */
const canonical = (records: readonly Routed[]): Routed[] =>
  [...records].sort((left, right) => {
    const byRoute = compareBytes(left.route, right.route);
    if (byRoute !== 0) return byRoute;
    const byKey = compareBytes(raw(left.semanticKeyHex), raw(right.semanticKeyHex));
    if (byKey !== 0) return byKey;
    return -compareBytes(raw(left.priorityKeyHex), raw(right.priorityKeyHex));
  });

const leafBytes = (
  config: PageConfig,
  kind: PageKind,
  bits: number,
  records: readonly Routed[],
): Uint8Array => {
  const frames = records.map(frame);
  let offset = 0;
  const offsets = frames.map((encoded) => {
    const current = offset;
    offset += encoded.length;
    return current;
  });
  return concat(
    encoder.encode("convex-crdt/family-page/v1\0"),
    config.scope,
    u8(familyTagOf(config.family)),
    u8(kind === "history" ? 0 : 1),
    u16(bits),
    prefixBytes(records[0]!.route, bits),
    vu32(records.length),
    ...offsets.map(u32),
    ...frames,
  );
};

/**
 * Splits on the next route bit until a page fits its target.
 *
 * A single record may exceed the target and still be kept — there is nothing left to split — but
 * never the hard maximum, which is what bounds one document.
 */
const partition = async (
  config: PageConfig,
  kind: PageKind,
  records: readonly Routed[],
  depth = 0,
): Promise<Leaf[]> => {
  if (records.length === 0) return [];
  const encoded = leafBytes(config, kind, depth, records);
  if (encoded.length <= config.targetBytes || records.length === 1 || depth === 256) {
    if (encoded.length > config.maximumBytes) {
      throw new Error("one canonical record exceeds the page maximum");
    }
    return [
      {
        kind,
        prefixBits: depth,
        prefixHex: hex(prefixBytes(records[0]!.route, depth)),
        recordCount: records.length,
        bytesHex: hex(encoded),
        nodeRef: await nodeRef(config.family, 1, encoded),
      },
    ];
  }
  return [
    ...(await partition(config, kind, records.filter((r) => routeBit(r.route, depth) === 0), depth + 1)),
    ...(await partition(config, kind, records.filter((r) => routeBit(r.route, depth) === 1), depth + 1)),
  ];
};

/** Only flags-zero candidates are eligible, and only the greatest priority among them wins. */
const winners = (records: readonly Routed[]): Routed[] => {
  const byKey = new Map<string, Routed[]>();
  for (const record of records) {
    const bucket = byKey.get(record.semanticKeyHex) ?? [];
    bucket.push(record);
    byKey.set(record.semanticKeyHex, bucket);
  }
  return [...byKey.values()].flatMap((bucket) =>
    canonical(bucket.filter(({ flags }) => flags === 0)).slice(0, 1),
  );
};

const u64be = (value: bigint): Uint8Array => {
  const out = new Uint8Array(8);
  let rest = value;
  for (let index = 7; index >= 0; index -= 1) {
    out[index] = Number(rest & 0xffn);
    rest >>= 8n;
  }
  return out;
};

export { canonical, partition, winners, leafBytes, prefixBytes, routeBit, compareBytes, raw, u8, u16, u32, u64be, vu32, encoder, sha256, familyTagOf };
export type { Routed };
export { encodeNodeRef };

export type PageTreeNode = {
  readonly kind: "leaf" | "branch";
  readonly pageKind: PageKind;
  readonly prefixBits: number;
  readonly prefixHex: string;
  readonly recordCount: number;
  readonly bytesHex: string;
  readonly nodeRef: NodeRef;
};

const paddedPrefix = (node: { prefixHex: string }): Uint8Array => {
  const output = new Uint8Array(32);
  output.set(raw(node.prefixHex));
  return output;
};

/** The deepest bit position at which every leaf still agrees; where they diverge is the split. */
const commonPrefixBits = (leaves: readonly Leaf[]): number => {
  if (leaves.length === 1) return leaves[0]!.prefixBits;
  const first = paddedPrefix(leaves[0]!);
  let bits = 0;
  for (; bits < 256; bits += 1) {
    const expected = routeBit(first, bits);
    if (leaves.some((leaf) => routeBit(paddedPrefix(leaf), bits) !== expected)) break;
  }
  return bits;
};

const treeLeafBytes = (config: PageConfig, leaf: Leaf): Uint8Array =>
  concat(
    encoder.encode("convex-crdt/page-tree-node/v1\0"),
    config.scope,
    u8(familyTagOf(config.family)),
    u8(leaf.kind === "history" ? 0 : 1),
    u8(0),
    u16(leaf.prefixBits),
    raw(leaf.prefixHex),
    vu32(leaf.recordCount),
    encodeNodeRef(leaf.nodeRef),
  );

const treeBranchBytes = (
  config: PageConfig,
  kind: PageKind,
  prefixBits: number,
  prefix: Uint8Array,
  recordCount: number,
  left: NodeRef,
  right: NodeRef,
): Uint8Array =>
  concat(
    encoder.encode("convex-crdt/page-tree-node/v1\0"),
    config.scope,
    u8(familyTagOf(config.family)),
    u8(kind === "history" ? 0 : 1),
    u8(1),
    u16(prefixBits),
    prefix,
    vu32(recordCount),
    encodeNodeRef(left),
    encodeNodeRef(right),
  );

/**
 * The routing tree over a family's leaves.
 *
 * Every branch has exactly two nonempty children — a one-child branch would be a second spelling
 * of its only child, and two spellings of one tree are two roots for one state.
 */
export const buildPageTree = async (
  config: PageConfig,
  leaves: readonly Leaf[],
): Promise<{ root: NodeRef; nodes: PageTreeNode[] }> => {
  if (leaves.length === 1) {
    const leaf = leaves[0]!;
    const bytes = treeLeafBytes(config, leaf);
    const node: PageTreeNode = {
      kind: "leaf",
      pageKind: leaf.kind,
      prefixBits: leaf.prefixBits,
      prefixHex: leaf.prefixHex,
      recordCount: leaf.recordCount,
      bytesHex: hex(bytes),
      nodeRef: await nodeRef("directory", 1, bytes),
    };
    return { root: node.nodeRef, nodes: [node] };
  }
  const prefixBits = commonPrefixBits(leaves);
  const leftLeaves = leaves.filter((leaf) => routeBit(paddedPrefix(leaf), prefixBits) === 0);
  const rightLeaves = leaves.filter((leaf) => routeBit(paddedPrefix(leaf), prefixBits) === 1);
  if (leftLeaves.length === 0 || rightLeaves.length === 0) {
    throw new Error("page tree branch is not radix-canonical");
  }
  const left = await buildPageTree(config, leftLeaves);
  const right = await buildPageTree(config, rightLeaves);
  const recordCount = leaves.reduce((sum, leaf) => sum + leaf.recordCount, 0);
  const prefix = prefixBytes(paddedPrefix(leaves[0]!), prefixBits);
  const bytes = treeBranchBytes(
    config,
    leaves[0]!.kind,
    prefixBits,
    prefix,
    recordCount,
    left.root,
    right.root,
  );
  const node: PageTreeNode = {
    kind: "branch",
    pageKind: leaves[0]!.kind,
    prefixBits,
    prefixHex: hex(prefix),
    recordCount,
    bytesHex: hex(bytes),
    nodeRef: await nodeRef("directory", 1, bytes),
  };
  return { root: node.nodeRef, nodes: [...left.nodes, ...right.nodes, node] };
};

/** The merge-state root commits to the ordered history references and nothing else. */
export const stateRootBytes = (config: PageConfig, historyTreeRoot: NodeRef): Uint8Array =>
  concat(
    encoder.encode("convex-crdt/state-root/v1\0"),
    config.scope,
    vu32(1),
    u8(familyTagOf(config.family)),
    encodeNodeRef(historyTreeRoot),
  );

/**
 * The directory routes both trees and embeds the state root it is paired with.
 *
 * Embedding it is what makes a stale pair detectable before any output is produced, rather than
 * after a reader has already trusted a directory describing state that has moved on.
 */
export const directoryBytes = (
  config: PageConfig,
  state: NodeRef,
  historyTreeRoot: NodeRef,
  projectionTreeRoot: NodeRef,
): Uint8Array =>
  concat(
    encoder.encode("convex-crdt/page-directory/v1\0"),
    config.scope,
    encodeNodeRef(state),
    vu32(2),
    u8(familyTagOf(config.family)),
    u8(0),
    encodeNodeRef(historyTreeRoot),
    u8(familyTagOf(config.family)),
    u8(1),
    encodeNodeRef(projectionTreeRoot),
  );

/** Builds a family's whole normalized state from its facts. */
export const buildFamilyState = async (
  config: PageConfig,
  facts: readonly FamilyFact[],
): Promise<{
  history: Leaf[];
  projection: Leaf[];
  directoryNodes: PageTreeNode[];
  historyTreeRoot: NodeRef;
  projectionTreeRoot: NodeRef;
  stateRoot: NodeRef;
  stateBytesHex: string;
  directoryRoot: NodeRef;
  directoryBytesHex: string;
}> => {
  const routed = await Promise.all(
    facts.map(async (fact) => ({
      ...fact,
      route: await semanticRoute(config.family, fact.semanticKeyHex),
    })),
  );
  const history = await partition(config, "history", canonical(routed));
  const projection = await partition(config, "projection", canonical(winners(routed)));
  const historyTree = await buildPageTree(config, history);
  const projectionTree = await buildPageTree(config, projection);
  const stateEncoded = stateRootBytes(config, historyTree.root);
  const stateRoot = await nodeRef("state", 1, stateEncoded);
  const directoryEncoded = directoryBytes(config, stateRoot, historyTree.root, projectionTree.root);
  return {
    history,
    projection,
    directoryNodes: [...historyTree.nodes, ...projectionTree.nodes],
    historyTreeRoot: historyTree.root,
    projectionTreeRoot: projectionTree.root,
    stateRoot,
    stateBytesHex: hex(stateEncoded),
    directoryRoot: await nodeRef("directory", 1, directoryEncoded),
    directoryBytesHex: hex(directoryEncoded),
  };
};
