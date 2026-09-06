/**
 * Codec-one ordered-viewport acceleration.
 *
 * Sequence, text, and tree containers need to answer "what is at index N" without walking every
 * placement, so their order is kept in a B-tree whose nodes carry a measure: how many historical
 * anchors, visible items, scalars, UTF-8 bytes, and UTF-16 units lie beneath. A viewport read
 * descends by subtracting measures instead of scanning.
 *
 * This is acceleration, not authority. `stateRoot` and `pageDirectoryRoot` remain the merge-state
 * truth; two feed histories that converge on the same CRDT state may retain different order roots
 * (`law:crdt-order-root-determinism`).
 */

import { concat, hex } from "./identity.js";
import { encodeNodeRef, nodeRef, type NodeFamily, type NodeRef } from "./node.js";
import { encoder, raw, u8, u32, u64be, vu32 } from "./page.js";

export type OrderKind = "sequence" | "text" | "treeChildren";

/**
 * Every component is an unsigned 64-bit count, and every addition is checked.
 *
 * A transition whose result would exceed the range settles `limitExceeded` before any page is
 * written; wrapping would silently corrupt every index derived from the measure.
 */
export type OrderMeasure = {
  readonly historicalAnchors: bigint;
  readonly visibleItems: bigint;
  readonly unicodeScalars: bigint;
  readonly utf8Bytes: bigint;
  readonly utf16Units: bigint;
};

const U64_MAX = 0xffff_ffff_ffff_ffffn;

export const encodeOrderMeasure = (measure: OrderMeasure): Uint8Array =>
  concat(
    u64be(measure.historicalAnchors),
    u64be(measure.visibleItems),
    u64be(measure.unicodeScalars),
    u64be(measure.utf8Bytes),
    u64be(measure.utf16Units),
  );

export const addMeasure = (left: OrderMeasure, right: OrderMeasure): OrderMeasure => {
  const add = (a: bigint, b: bigint): bigint => {
    const sum = a + b;
    if (sum > U64_MAX) throw new RangeError("limitExceeded: order measure exceeds u64");
    return sum;
  };
  return {
    historicalAnchors: add(left.historicalAnchors, right.historicalAnchors),
    visibleItems: add(left.visibleItems, right.visibleItems),
    unicodeScalars: add(left.unicodeScalars, right.unicodeScalars),
    utf8Bytes: add(left.utf8Bytes, right.utf8Bytes),
    utf16Units: add(left.utf16Units, right.utf16Units),
  };
};

export const ZERO_MEASURE: OrderMeasure = {
  historicalAnchors: 0n,
  visibleItems: 0n,
  unicodeScalars: 0n,
  utf8Bytes: 0n,
  utf16Units: 0n,
};

/** V1 admits at most 32,768 scalars in one authored insertion. */
const MAX_SCALARS = 32_768;

/**
 * Item tags. Open and close come in pairs so a placement's span is bounded on both sides, which is
 * what lets a subtree's measure be summed without visiting the items inside it.
 */
export const ITEM_TAGS = {
  sequenceOpen: 0,
  sequenceClose: 1,
  textSlice: 2,
  textClose: 3,
  treeOpen: 4,
  treeClose: 5,
} as const;

export type ItemTag = (typeof ITEM_TAGS)[keyof typeof ITEM_TAGS];

export type OrderItem =
  | { readonly tag: 0 | 4; readonly positionId: Uint8Array; readonly visible: boolean }
  | { readonly tag: 1 | 5; readonly positionId: Uint8Array }
  | {
      readonly tag: 2;
      readonly scalarId: Uint8Array;
      readonly scalarCount: number;
      readonly visible: boolean;
      readonly text: string;
    }
  | { readonly tag: 3; readonly operationId: Uint8Array };

/**
 * One item's frame, length-prefixed so a page can be walked without a per-item index.
 *
 * A text slice carries its scalar count explicitly rather than deriving it from the text, because
 * the count is what the measure is built from and a decoder must not have to re-segment UTF-8 to
 * agree about it.
 */
export const orderItemFrame = (item: OrderItem): Uint8Array => {
  const body = ((): Uint8Array => {
    switch (item.tag) {
      case 2: {
        if (item.scalarCount === 0 || item.scalarCount > MAX_SCALARS) {
          throw new RangeError("order text slice exceeds the authored scalar limit");
        }
        const text = encoder.encode(item.text);
        return concat(
          u8(item.tag),
          item.scalarId,
          Uint8Array.of((item.scalarCount >>> 8) & 0xff, item.scalarCount & 0xff),
          u8(item.visible ? 1 : 0),
          u32(text.length),
          text,
        );
      }
      case 3:
        return concat(u8(item.tag), item.operationId);
      case 1:
      case 5:
        // A close marks where a span ends, and a span that has ended is not separately shown or
        // hidden, so it carries no visibility byte.
        return concat(u8(item.tag), item.positionId);
      default:
        return concat(u8(item.tag), item.positionId, u8(item.visible ? 1 : 0));
    }
  })();
  return concat(vu32(body.length), body);
};

const orderFamily = (kind: OrderKind): NodeFamily =>
  kind === "sequence" ? "sequence" : kind === "text" ? "text" : "tree";

/** A leaf holds its items in order; the page id is part of the bytes, so identity is self-evident. */
export const orderLeafBytes = (
  scope: Uint8Array,
  indexKey: Uint8Array,
  pageId: Uint8Array,
  items: readonly OrderItem[],
): Uint8Array =>
  concat(
    encoder.encode("convex-crdt/order-page/v1\0"),
    scope,
    indexKey,
    pageId,
    u8(0),
    vu32(items.length),
    ...items.map(orderItemFrame),
  );

export type OrderChild = {
  readonly pageId: Uint8Array;
  readonly ref: NodeRef;
  readonly measure: OrderMeasure;
};

/**
 * A branch carries each child's id, reference, and measure.
 *
 * Two to sixty-four children: fewer than two would be a second spelling of the only child, and the
 * upper bound is what keeps one node inside a document.
 */
export const orderBranchBytes = (
  scope: Uint8Array,
  indexKey: Uint8Array,
  pageId: Uint8Array,
  children: readonly OrderChild[],
): Uint8Array => {
  if (children.length < 2 || children.length > 64) {
    throw new RangeError("order branch child count must be 2..64");
  }
  return concat(
    encoder.encode("convex-crdt/order-page/v1\0"),
    scope,
    indexKey,
    pageId,
    u8(1),
    vu32(children.length),
    ...children.flatMap((child) => [
      child.pageId,
      encodeNodeRef(child.ref),
      encodeOrderMeasure(child.measure),
    ]),
  );
};

export const orderPageRef = async (kind: OrderKind, canonical: Uint8Array): Promise<NodeRef> =>
  nodeRef(orderFamily(kind), 1, canonical);

const sha256 = async (bytes: Uint8Array): Promise<Uint8Array> => {
  const subtle = (globalThis.crypto as Crypto | undefined)?.subtle;
  if (subtle === undefined) {
    throw new Error("the CRDT kernel requires crypto.subtle.digest for SHA-256");
  }
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await subtle.digest("SHA-256", copy as ArrayBuffer));
};

const u16 = (value: number): Uint8Array => Uint8Array.of((value >>> 8) & 0xff, value & 0xff);

/**
 * Which ordered index a container's placements belong to.
 *
 * A tree binds its parent as well as its container, because a tree keeps one ordered index per
 * parent — its children are ordered among their siblings, not across the whole tree. Sequence and
 * text have one index per container and so bind no parent.
 */
export const orderIndexKey = async (
  scope: Uint8Array,
  kind: OrderKind,
  containerId: Uint8Array,
  parentId: Uint8Array | null,
): Promise<Uint8Array> => {
  if (kind !== "treeChildren" && parentId !== null) {
    throw new Error("only a tree order index binds a parent");
  }
  return sha256(
    concat(
      encoder.encode("convex-crdt/order-index-key/v1\0"),
      scope,
      u8({ sequence: 0, text: 1, treeChildren: 2 }[kind]),
      containerId,
      u8(parentId === null ? 0 : 1),
      ...(parentId === null ? [] : [parentId]),
    ),
  );
};

/**
 * A page's identity is derived from the transition that created it, not assigned.
 *
 * Every page born of one admitted group shares that group's transition digest and one split-ordinal
 * stream, so replaying the same official sequence from the same base derives the same ids — which
 * is what makes the order root reproducible rather than dependent on when pages happened to split.
 */
export const orderPageId = async (
  scope: Uint8Array,
  indexKey: Uint8Array,
  leftPageId: Uint8Array,
  transitionDigest: Uint8Array,
  splitOrdinal: number,
): Promise<Uint8Array> =>
  sha256(
    concat(
      encoder.encode("convex-crdt/order-page-id/v1\0"),
      scope,
      indexKey,
      leftPageId,
      transitionDigest,
      u16(splitOrdinal),
    ),
  );

export { orderFamily, raw, hex };
