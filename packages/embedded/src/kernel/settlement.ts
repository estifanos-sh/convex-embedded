/**
 * Settlement: the durable, per-group record of what the host decided.
 *
 * It reuses the family-page machinery rather than inventing a second tree, with one fact per group
 * keyed by its `GroupId`. There is no priority ordering here and no eligibility to weigh — a group
 * settles once and its verdict does not compete with another's — so the priority key is zero and
 * the flags are zero, and what varies is only the packed verdict itself.
 *
 * These pages carry `CausalScope`, not `StateScope`: a settlement belongs to the generation that
 * produced it, and must never be readable as another epoch's (`law:crdt-scope-currencies`).
 */

import { concat, hex } from "./identity.js";
import { encodeNodeRef, nodeRef, type NodeRef } from "./node.js";
import {
  buildPageTree,
  compareBytes,
  encoder,
  raw,
  sha256,
  u8,
  u32,
  u64be,
  vu32,
  type Leaf,
  type PageConfig,
  type PageTreeNode,
} from "./page.js";

export type SettlementFact = {
  readonly groupIdHex: string;
  readonly outerOwnerHex: string;
  readonly causalHeight: string;
  readonly authorContextRootHex: string;
  readonly canonicalGroupLength: number;
  readonly groupFingerprintHex: string;
  /** `0 = applied`, then the six durable rejections in tag order. */
  readonly disposition: number;
  readonly appliedKind: "ordinary" | "visibility" | null;
};

/**
 * The verdict, packed.
 *
 * An applied group carries which kind it was and a rejected one carries nothing extra, so the two
 * are checked against each other: a disposition and an applied-kind that disagree describe a
 * settlement that never happened.
 */
export const settlementFactBytes = (fact: SettlementFact): Uint8Array => {
  if (fact.disposition < 0 || fact.disposition > 6) {
    throw new Error("settlement disposition is not durably reachable");
  }
  if ((fact.disposition === 0) !== (fact.appliedKind !== null)) {
    throw new Error("settlement applied-kind disagrees with its disposition");
  }
  const appliedKind =
    fact.appliedKind === null ? new Uint8Array() : u8(fact.appliedKind === "ordinary" ? 0 : 1);
  return concat(
    raw(fact.outerOwnerHex),
    u64be(BigInt(fact.causalHeight)),
    raw(fact.authorContextRootHex),
    u32(fact.canonicalGroupLength),
    raw(fact.groupFingerprintHex),
    u8(fact.disposition),
    appliedKind,
  );
};

/** `SettlementRoot` binds the tree to its scope and to how many facts it holds. */
export const settlementRootBytes = (
  scope: Uint8Array,
  factCount: number,
  treeRoot: NodeRef,
): Uint8Array =>
  concat(
    encoder.encode("convex-crdt/settlement-root/v1\0"),
    scope,
    u64be(BigInt(factCount)),
    encodeNodeRef(treeRoot),
  );

const settlementRoute = async (groupIdHex: string): Promise<Uint8Array> =>
  sha256(concat(encoder.encode("convex-crdt/page-route/v1\0"), u8(3), raw(groupIdHex)));

/** Builds a scope's settlement pages, their routing tree, and the root over both. */
export const buildSettlement = async (
  scope: Uint8Array,
  targetBytes: number,
  maximumBytes: number,
  facts: readonly SettlementFact[],
): Promise<{
  pages: Leaf[];
  treeNodes: PageTreeNode[];
  treeRoot: NodeRef;
  rootBytesHex: string;
  root: NodeRef;
}> => {
  const ordered = [...facts].sort((left, right) =>
    compareBytes(raw(left.groupIdHex), raw(right.groupIdHex)),
  );
  if (new Set(ordered.map(({ groupIdHex }) => groupIdHex)).size !== ordered.length) {
    // One group settles once. Two facts for one identity would make the verdict ambiguous, which
    // is the one thing a settlement exists to prevent.
    throw new Error("duplicate settlement group identity");
  }

  const config: PageConfig = { scope, family: "settlement", targetBytes, maximumBytes };
  const records = await Promise.all(
    ordered.map(async (fact) => {
      const payload = settlementFactBytes(fact);
      const route = await settlementRoute(fact.groupIdHex);
      // A zero priority key and zero flags: the shape is the family page's, but nothing here
      // competes, so those fields carry no decision.
      const body = concat(
        route,
        vu32(24),
        raw(fact.groupIdHex),
        new Uint8Array(33),
        u8(0),
        vu32(payload.length),
        payload,
      );
      return { route, frame: concat(vu32(body.length), body), groupIdHex: fact.groupIdHex };
    }),
  );
  records.sort(
    (left, right) =>
      compareBytes(left.route, right.route) ||
      compareBytes(raw(left.groupIdHex), raw(right.groupIdHex)),
  );

  const pages = await partitionSettlement(config, records);
  const tree = await buildPageTree(config, pages);
  const rootBytes = settlementRootBytes(scope, ordered.length, tree.root);
  return {
    pages,
    treeNodes: tree.nodes,
    treeRoot: tree.root,
    rootBytesHex: hex(rootBytes),
    root: await nodeRef("settlement", 1, rootBytes),
  };
};

type Record = { route: Uint8Array; frame: Uint8Array; groupIdHex: string };

const routeBitOf = (route: Uint8Array, depth: number): number =>
  (route[depth >> 3]! >> (7 - (depth & 7))) & 1;

const prefixOf = (route: Uint8Array, bits: number): Uint8Array => {
  const prefix = route.slice(0, Math.ceil(bits / 8));
  if (bits % 8 !== 0 && prefix.length !== 0) prefix[prefix.length - 1]! &= 0xff << (8 - (bits % 8));
  return prefix;
};

const pageBytes = (config: PageConfig, bits: number, records: readonly Record[]): Uint8Array => {
  let offset = 0;
  const offsets = records.map(({ frame }) => {
    const current = offset;
    offset += frame.length;
    return current;
  });
  return concat(
    encoder.encode("convex-crdt/family-page/v1\0"),
    config.scope,
    u8(3),
    u8(0),
    Uint8Array.of((bits >>> 8) & 0xff, bits & 0xff),
    prefixOf(records[0]!.route, bits),
    vu32(records.length),
    ...offsets.map(u32),
    ...records.map(({ frame }) => frame),
  );
};

const partitionSettlement = async (
  config: PageConfig,
  records: readonly Record[],
  depth = 0,
): Promise<Leaf[]> => {
  if (records.length === 0) return [];
  const encoded = pageBytes(config, depth, records);
  if (encoded.length <= config.targetBytes || records.length === 1 || depth === 256) {
    if (encoded.length > config.maximumBytes) {
      throw new Error("one settlement fact exceeds the page maximum");
    }
    return [
      {
        kind: "history",
        prefixBits: depth,
        prefixHex: hex(prefixOf(records[0]!.route, depth)),
        recordCount: records.length,
        bytesHex: hex(encoded),
        nodeRef: await nodeRef("settlement", 1, encoded),
      },
    ];
  }
  return [
    ...(await partitionSettlement(
      config,
      records.filter((r) => routeBitOf(r.route, depth) === 0),
      depth + 1,
    )),
    ...(await partitionSettlement(
      config,
      records.filter((r) => routeBitOf(r.route, depth) === 1),
      depth + 1,
    )),
  ];
};
