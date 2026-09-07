/**
 * Bounded materialized reads: the order a container's items come back in, the page they are cut
 * into, and the cursor that resumes one.
 *
 * Three rules do the work. An unordered container has one physical order and it is derived, never
 * observed: `set` and `map` walk ascending `(SemanticRoute, semanticKey)` so a page boundary falls
 * in the same place on every replica, while `text.mark` walks raw UTF-8 key bytes because a mark
 * page is scalar-local and its keys are already the thing being ordered
 * (`law:crdt-binding-list-order`). A page is bounded by encoded bytes as well as by item count, and
 * the bytes are measured before an item is added rather than after (`law:crdt-binding-cursors`). A
 * cursor seals what it was cut from, so resuming it anywhere else refuses instead of silently
 * paging through a different sequence.
 */

import { sha256 } from "./hash.js";
import { concat, fromHex, hex } from "./identity.js";
import { type NodeFamily } from "./node.js";
import { semanticRoute } from "./page.js";

const encoder = new TextEncoder();

/** A page's item ceiling. Text counts this in Unicode scalars rather than in items. */
export const PAGE_MAX_ITEMS = 64;

/**
 * The canonical encoded-result ceiling per page, and the separate ceiling one legal value sits
 * under. The second is what makes the first reachable: an item can always be placed on some page,
 * so a page is never empty for want of room and paging always advances.
 */
export const PAGE_MAX_BYTES = 262_144;
export const VALUE_MAX_BYTES = 196_608;

export type ReadRejection =
  | "numItemsInvalid"
  | "cursorMalformed"
  | "cursorOversized"
  | "cursorSelectorMismatch"
  | "cursorStale"
  | "itemUnpageable";

export class ReadError extends Error {
  constructor(
    readonly rejection: ReadRejection,
    detail?: string,
  ) {
    super(detail === undefined ? rejection : `${rejection}: ${detail}`);
    this.name = "ReadError";
  }
}

function refuse(rejection: ReadRejection, detail?: string): never {
  throw new ReadError(rejection, detail);
}

const compareBytes = (left: Uint8Array, right: Uint8Array): number => {
  const shared = Math.min(left.length, right.length);
  for (let index = 0; index < shared; index += 1) {
    const difference = left[index]! - right[index]!;
    if (difference !== 0) return difference;
  }
  return left.length - right.length;
};

const u32be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(4);
  new DataView(bytes.buffer).setUint32(0, value, false);
  return bytes;
};

/**
 * A set entry's key is its container followed by the scoped digest of the value it holds; a map
 * entry's is its container followed by the length-framed key. The container prefix is what keeps
 * two containers' entries from interleaving in one route space, and the corpus witnesses it: drop
 * it and both the set and map vectors reorder.
 *
 * The map framing's `u32_be` length is not witnessed by the corpus — its three keys order the same
 * with and without it — so it follows `BINDING.md` rather than a vector.
 */
export const setSemanticKey = (container: Uint8Array, valueDigest: Uint8Array): Uint8Array =>
  concat(container, valueDigest);

export const mapSemanticKey = (container: Uint8Array, key: string): Uint8Array => {
  const utf8 = encoder.encode(key);
  return concat(container, u32be(utf8.length), utf8);
};

/**
 * Ascending `(SemanticRoute, semanticKey)`. The route is a hash, so this order is deliberately not
 * the order an application would guess — which is the point: it is the same on every replica, and
 * it is not the insertion order or the UTF-16 order either of which a JavaScript implementation
 * falls into by accident.
 */
export const routeOrder = async <Item>(
  family: NodeFamily,
  items: readonly Item[],
  semanticKey: (item: Item) => Uint8Array,
): Promise<readonly Item[]> => {
  const keyed = await Promise.all(
    items.map(async (item) => {
      const key = semanticKey(item);
      return { item, key, route: await semanticRoute(family, hex(key)) };
    }),
  );
  keyed.sort((left, right) => {
    const byRoute = compareBytes(left.route, right.route);
    return byRoute === 0 ? compareBytes(left.key, right.key) : byRoute;
  });
  return keyed.map((entry) => entry.item);
};

/**
 * Mark keys sort by their raw UTF-8 bytes. `MarkKey` frames storage as `vu32(length) || UTF8(key)`,
 * but the length is not part of the ordering: framing by length first would sort every short key
 * ahead of every long one, which is a different sequence than the byte order the law names.
 *
 * This is also where a JavaScript default sort diverges. `String.prototype.sort` compares UTF-16
 * code units, so an astral key sorts by its leading surrogate (`0xd800`) and lands ahead of the
 * private-use block; in UTF-8 it sorts after. The corpus's three mark keys separate the two.
 */
export const markKeyOrder = (keys: readonly string[]): readonly string[] =>
  keys
    .map((key) => ({ key, utf8: encoder.encode(key) }))
    .sort((left, right) => compareBytes(left.utf8, right.utf8))
    .map((entry) => entry.key);

export type Page<Item> = {
  readonly page: readonly Item[];
  readonly isDone: boolean;
  readonly continueCursor: string;
};

export const requireNumItems = (numItems: number): number => {
  if (!Number.isSafeInteger(numItems) || numItems < 1 || numItems > PAGE_MAX_ITEMS) {
    refuse("numItemsInvalid", `${numItems} is not 1..${PAGE_MAX_ITEMS}`);
  }
  return numItems;
};

/**
 * Cut one page, metering the encoded bytes as items are added.
 *
 * The measure runs before the item joins the page, and only for items the page might still hold: a
 * read bounded by its item count never encodes the remainder of the collection. That is the half of
 * the rule a caller can observe, and it is what the test pins.
 *
 * The other half — that an overfull page never exists even transiently — cannot be observed through
 * this signature, because appending and then popping returns the same page as never appending. It is
 * kept as written rather than tested: the rule exists so a binding does not build a value it has
 * promised not to build, and once the encoded bytes of a rejected item have been produced the cost
 * the ceiling was protecting has already been paid.
 *
 * An item that cannot fit an empty page is an invariant failure, not a short page. Returning an
 * empty page for it would make the cursor stand still and the caller loop forever, so it is
 * refused where it can still be attributed.
 */
export const cutPage = <Item>(
  items: readonly Item[],
  numItems: number,
  measure: (item: Item) => number,
): { readonly page: readonly Item[]; readonly isDone: boolean; readonly bytes: number } => {
  const limit = requireNumItems(numItems);
  const page: Item[] = [];
  let bytes = 0;
  for (const item of items) {
    if (page.length === limit) break;
    const size = measure(item);
    if (size > PAGE_MAX_BYTES) {
      refuse("itemUnpageable", `an item of ${size} bytes exceeds the ${PAGE_MAX_BYTES}-byte page`);
    }
    if (bytes + size > PAGE_MAX_BYTES) break;
    page.push(item);
    bytes += size;
  }
  return { page, isDone: page.length === items.length, bytes };
};

/**
 * Cut a text run to a scalar budget.
 *
 * The budget is Unicode scalars, and a run splits only at a scalar boundary. Counting JavaScript
 * string length instead would count UTF-16 code units, which is the same number only for text that
 * happens to be entirely in the basic plane: a page of astral characters would come back half
 * length, and a split could land between a surrogate pair and hand the caller half a character.
 *
 * The scalar bound applies before the byte ceiling, so a run is cut to scalars first and the
 * resulting bytes are then metered with everything else on the page.
 */
export const cutTextRun = (
  text: string,
  scalarBudget: number,
): {
  readonly text: string;
  readonly scalars: number;
  readonly utf8Bytes: number;
  readonly isDone: boolean;
} => {
  const budget = requireNumItems(scalarBudget);
  const scalars = [...text];
  const taken = scalars.slice(0, budget).join("");
  return {
    text: taken,
    scalars: Math.min(budget, scalars.length),
    utf8Bytes: encoder.encode(taken).length,
    isDone: scalars.length <= budget,
  };
};

/**
 * What a cursor is bound to. Every component is compared on continuation, so a cursor cut from one
 * read cannot resume another that merely looks alike.
 *
 * `snapshot` is the materialized cut the page was taken from. The binding keeps no hidden MVCC
 * snapshot to go with it, so a local invalidation moves the cut and the cursor goes stale — the
 * caller restarts from `null` rather than the binding retaining an unbounded view of a state
 * nothing else still holds.
 */
export type ReadSelector = {
  readonly lineageKey: Uint8Array;
  readonly epoch: bigint;
  readonly container: Uint8Array;
  readonly kind: string;
  /** The list's own selector — a scalar for a mark page, a parent for a tree page, else empty. */
  readonly selector: Uint8Array;
  readonly snapshot: Uint8Array;
};

const CURSOR_MAX_BYTES = 256;

const selectorSeal = (selector: ReadSelector): string =>
  [
    hex(selector.lineageKey),
    selector.epoch.toString(16).padStart(16, "0"),
    hex(selector.container),
    hex(encoder.encode(selector.kind)),
    hex(selector.selector),
    hex(selector.snapshot),
  ].join(".");

/**
 * A cursor is opaque to the application and self-describing to the binding: the seal is a digest of
 * the selector rather than the selector itself, which is what keeps it under the 256-byte ceiling
 * however long a mark key or a tree path is.
 */
export const listCursor = async (selector: ReadSelector, offset: number): Promise<string> => {
  const seal = await sha256(
    concat(encoder.encode("convex-crdt/list-cursor/v1\0"), encoder.encode(selectorSeal(selector))),
  );
  const cursor = `cl1_${hex(seal)}.${offset.toString(16)}`;
  if (encoder.encode(cursor).length > CURSOR_MAX_BYTES) {
    refuse("cursorOversized", `${cursor.length} characters`);
  }
  return cursor;
};

/**
 * Resume a cursor, or refuse it.
 *
 * The order matters. A malformed cursor is refused before its seal is compared, because comparing a
 * digest against bytes that were never a cursor reports a selector mismatch for what is really a
 * corrupt argument — and an application told its selector is wrong will go looking for the wrong
 * bug.
 */
export const resumeCursor = async (cursor: string, selector: ReadSelector): Promise<number> => {
  if (encoder.encode(cursor).length > CURSOR_MAX_BYTES) refuse("cursorOversized");
  const match = /^cl1_([0-9a-f]{64})\.([0-9a-f]+)$/.exec(cursor);
  if (match === null) refuse("cursorMalformed", cursor.slice(0, 32));
  const offset = Number.parseInt(match[2]!, 16);
  if (!Number.isSafeInteger(offset) || offset < 0) refuse("cursorMalformed", "offset");
  const expected = await listCursor(selector, offset);
  if (expected !== cursor) refuse("cursorSelectorMismatch");
  return offset;
};

export { compareBytes, fromHex };
